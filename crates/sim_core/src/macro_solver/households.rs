//! Step 4 of `step_daily_macro`: household wage distribution, progressive income tax,
//! sovereign `social_welfare_civic` transfers, and local basket consumption
//! (`Food`, `Goods`, `Aid`, `Power`) at node spot prices `P_i`.

use crate::resources::{CommodityId, CommodityTier, ResourceCategory};
use crate::types::SimError;

use super::MacroSolverConfig;
use super::scratch::{MacroNodeWork, MacroSolverScratch, cell_flat_idx};

const WAGE_BUCKET_WEIGHTS: [f64; 5] = [0.45, 0.75, 1.00, 1.45, 2.20];
const WELFARE_BUCKET_WEIGHTS: [f64; 5] = [2.20, 1.40, 0.80, 0.35, 0.10];
const CONSUMPTION_BUCKET_MULT: [f64; 5] = [0.65, 0.85, 1.00, 1.35, 1.90];

const FOOD_T1_IDX: usize = cell_flat_idx(CommodityId::new(ResourceCategory::Food, CommodityTier::T1));
const GOODS_T1_IDX: usize =
    cell_flat_idx(CommodityId::new(ResourceCategory::Goods, CommodityTier::T1));
const AID_T1_IDX: usize = cell_flat_idx(CommodityId::new(ResourceCategory::Aid, CommodityTier::T1));
const FUEL_T1_IDX: usize = cell_flat_idx(CommodityId::new(ResourceCategory::Fuel, CommodityTier::T1));

const PER_CAPITA_FOOD_KT: f64 = 1.0e-6;
const PER_CAPITA_GOODS_KT: f64 = 3.0e-7;
const PER_CAPITA_AID_KT: f64 = 1.0e-7;
const PER_CAPITA_POWER_BASE_CREDITS: f64 = 6.5e-5;

/// Executes Step 4 across all inhabited nodes in canonical sorted order.
pub(super) fn run_household_step(
    config: &MacroSolverConfig,
    scratch: &mut MacroSolverScratch,
) -> Result<(), SimError> {
    distribute_sovereign_welfare(scratch);
    let node_count = scratch.nodes.len();
    for node_slot in 0..node_count {
        if scratch.nodes[node_slot].population == 0 {
            continue;
        }
        let income_tax = update_node_households(&mut scratch.nodes[node_slot], config)?;
        if income_tax > 0.0
            && let Some(sov_id) = scratch.nodes[node_slot].sovereign_org_id
            && let Some(&org_slot) = scratch.org_index.get(&sov_id)
        {
            scratch.orgs[org_slot].ledger.cash_balance += income_tax;
            scratch.orgs[org_slot].taxes_collected += income_tax;
        }
    }
    Ok(())
}

fn distribute_sovereign_welfare(scratch: &mut MacroSolverScratch) {
    let org_count = scratch.orgs.len();
    for org_slot in 0..org_count {
        let sov_pop = scratch.orgs[org_slot].sovereign_pop;
        let welfare_w = f64::from(scratch.orgs[org_slot].social_welfare_priority).clamp(0.0, 1.0);
        let avail_cash = scratch.orgs[org_slot].ledger.cash_balance.max(0.0);
        if sov_pop == 0 || welfare_w <= 0.0 || avail_cash <= 0.0 {
            continue;
        }
        let raw_budget = (avail_cash * 0.002 + scratch.orgs[org_slot].taxes_collected * 0.50) * welfare_w;
        let budget = raw_budget.min(avail_cash * 0.05).max(0.0);
        if budget <= 0.0 {
            continue;
        }
        let org_id = scratch.orgs[org_slot].id;
        scratch.orgs[org_slot].ledger.cash_balance -= budget;
        scratch.orgs[org_slot].telemetry.costs += budget;

        let pop_denom = sov_pop as f64;
        for node in &mut scratch.nodes {
            if node.population > 0 && node.sovereign_org_id == Some(org_id) {
                node.welfare_received += budget * (node.population as f64 / pop_denom);
            }
        }
    }
}

fn update_node_households(
    node: &mut MacroNodeWork,
    config: &MacroSolverConfig,
) -> Result<f64, SimError> {
    let wage_shares = normalized_bucket_shares(node.wealth_pop, WAGE_BUCKET_WEIGHTS);
    let welfare_shares = normalized_bucket_shares(node.wealth_pop, WELFARE_BUCKET_WEIGHTS);
    let per_capita_basket = compute_per_capita_basket_cost(node, config);

    let mut total_income_tax = 0.0;
    for b in 0..5 {
        let gross_wage = node.wages_earned.max(0.0) * wage_shares[b];
        let tax_rate = config.income_tax_rates[b].clamp(0.0, 0.95);
        let tax = gross_wage * tax_rate;
        let after_tax_wage = gross_wage - tax;
        total_income_tax += tax;

        let transfer = node.welfare_received.max(0.0) * welfare_shares[b];
        let prev_cash = if node.household_cash[b].is_finite() {
            node.household_cash[b].max(0.0)
        } else {
            return Err(SimError::NegativeOrNonFiniteValue("household_cash"));
        };
        let avail = (prev_cash + after_tax_wage + transfer).max(0.0);
        let desired_spend =
            (node.wealth_pop[b] as f64) * per_capita_basket * CONSUMPTION_BUCKET_MULT[b];
        let actual_spend = desired_spend.max(0.0).min(avail);
        let next_cash = (avail - actual_spend).max(0.0);
        if !next_cash.is_finite() {
            return Err(SimError::NegativeOrNonFiniteValue("household_cash"));
        }
        node.household_cash[b] = next_cash;
    }
    Ok(total_income_tax)
}

fn compute_per_capita_basket_cost(node: &MacroNodeWork, config: &MacroSolverConfig) -> f64 {
    let p_food = node.spot_prices[FOOD_T1_IDX];
    let p_goods = node.spot_prices[GOODS_T1_IDX];
    let p_aid = node.spot_prices[AID_T1_IDX];
    let p_fuel = node.spot_prices[FUEL_T1_IDX];
    let p_fuel_base =
        config.p_base[ResourceCategory::Fuel.index()][CommodityTier::T1.index()].max(1.0e-6);
    let power_price_ratio = (p_fuel / p_fuel_base).clamp(0.25, 4.0);

    PER_CAPITA_FOOD_KT * p_food
        + PER_CAPITA_GOODS_KT * p_goods
        + PER_CAPITA_AID_KT * p_aid
        + PER_CAPITA_POWER_BASE_CREDITS * power_price_ratio
}

fn normalized_bucket_shares(wealth_pop: [u64; 5], weights: [f64; 5]) -> [f64; 5] {
    let mut raw = [0.0_f64; 5];
    let mut sum = 0.0;
    for b in 0..5 {
        raw[b] = (wealth_pop[b] as f64) * weights[b];
        sum += raw[b];
    }
    if sum <= 0.0 {
        return [0.2; 5];
    }
    for val in &mut raw {
        *val /= sum;
    }
    raw
}
