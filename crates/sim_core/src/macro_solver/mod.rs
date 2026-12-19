//! Deterministic 5-step `Global Credits` macroeconomic tick loop:
//! Step 1 (Local Prices & CPI + Base Rate) -> Step 2 (Production, Option C Monopoly Rent,
//! Two-Tier Taxes & Profit Settlement) -> Step 3 (Trade Settlement) -> Step 4 (Household
//! Consumption & Transfers) -> Step 5 (Endogenous Credit & 3 Stability Guardrails).
//!
//! Conservation asymmetry invariant: physical stockpiles (`StockpileCell.current_kt` and
//! `incoming_in_transit_kt`) are NEVER mutated by `macro_solver`. Monetary `Global Credits`
//! are created/destroyed endogenously via collateralized credit lines.

mod credit;
mod households;
mod production_ledger;
mod scratch;
mod trade_settlement;

use std::collections::HashMap;

use bevy_ecs::prelude::{Resource, World};
use smallvec::SmallVec;

use crate::assets::{AssetOutput, ClassAArchetype};
use crate::economy_solver::EconomyRecipeInput;
use crate::logistics::SurfaceLogisticsGraph;
use crate::logistics_solver::LogisticsSolverConfig;
use crate::resources::{
    COMMODITY_TIER_COUNT, CommodityId, CommodityTier, RESOURCE_CATEGORY_COUNT, ResourceCategory,
};
use crate::types::{AssetPresetId, OrganisationId, SimError, TrialStage};

use credit::run_credit_and_guardrails_step;
use households::run_household_step;
use production_ledger::run_production_ledger_step;
use scratch::{cell_flat_idx, extract_macro_world, writeback_macro_world};
use trade_settlement::run_trade_settlement_step;

pub use scratch::MacroSolverScratch;

const CPI_BASKET: [ResourceCategory; 4] = [
    ResourceCategory::Food,
    ResourceCategory::Goods,
    ResourceCategory::Aid,
    ResourceCategory::Fuel,
];

/// Pure `sim_core` preset projection required by the daily macroeconomic solver.
#[derive(Debug, Clone, PartialEq)]
pub struct MacroPresetSpec {
    pub preset_id: AssetPresetId,
    pub archetype: ClassAArchetype,
    pub output: AssetOutput,
    pub output_rate: f64,
    pub inputs: SmallVec<[EconomyRecipeInput; 6]>,
    pub daily_wage_bill_per_unit: f64,
    pub daily_maintenance_per_unit: f64,
    pub book_value_per_unit: f64,
}

/// Zero-I/O ECS configuration resource driving `step_daily_macro`.
#[derive(Resource, Debug, Clone)]
pub struct MacroSolverConfig {
    pub stage: TrialStage,
    pub current_day: u64,
    pub p_base: [[f64; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT],
    pub presets: HashMap<AssetPresetId, MacroPresetSpec>,
    pub base_tariff_rate: f64,
    pub host_corp_tax_rate: f64,
    pub domicile_repatriation_tax_rate: f64,
    pub income_tax_rates: [f64; 5],
    pub neutral_base_rate: f64,
    pub cpi_rate_slope: f64,
    pub monthly_damping_rate: f64,
    pub monopoly_rent_coeff: f64,
}

impl Default for MacroSolverConfig {
    fn default() -> Self {
        Self {
            stage: TrialStage::Trial1a,
            current_day: 0,
            p_base: default_p_base_table(),
            presets: HashMap::new(),
            base_tariff_rate: 0.05,
            host_corp_tax_rate: 0.15,
            domicile_repatriation_tax_rate: 0.05,
            income_tax_rates: [0.02, 0.08, 0.15, 0.24, 0.32],
            neutral_base_rate: 0.03,
            cpi_rate_slope: 0.50,
            monthly_damping_rate: 0.035,
            monopoly_rent_coeff: 0.30,
        }
    }
}

impl MacroSolverConfig {
    /// Validates all numeric config scalars for finiteness and non-negativity.
    pub fn validate(&self) -> Result<(), SimError> {
        let scalars = [
            (self.base_tariff_rate, "macro.base_tariff_rate"),
            (self.host_corp_tax_rate, "macro.host_corp_tax_rate"),
            (self.domicile_repatriation_tax_rate, "macro.domicile_repatriation_tax_rate"),
            (self.neutral_base_rate, "macro.neutral_base_rate"),
            (self.cpi_rate_slope, "macro.cpi_rate_slope"),
            (self.monthly_damping_rate, "macro.monthly_damping_rate"),
            (self.monopoly_rent_coeff, "macro.monopoly_rent_coeff"),
        ];
        for (val, label) in scalars {
            if !val.is_finite() || val < 0.0 {
                return Err(SimError::NegativeOrNonFiniteValue(label));
            }
        }
        if self.income_tax_rates.iter().any(|r| !r.is_finite() || *r < 0.0) {
            return Err(SimError::NegativeOrNonFiniteValue("macro.income_tax_rates"));
        }
        Ok(())
    }
}

/// Per-organisation daily macroeconomic accounting telemetry record.
#[derive(Debug, Clone, PartialEq)]
pub struct OrgMacroTelemetry {
    pub org_id: OrganisationId,
    pub revenue: f64,
    pub costs: f64,
    pub taxes_paid: f64,
    pub net_profit: f64,
    pub monopoly_rent_collected: f64,
    pub book_value: f64,
}

/// Daily macroeconomic telemetry summary emitted and stored as an ECS `Resource`.
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct MacroStepSummary {
    pub day: u64,
    pub cpi: f64,
    pub global_base_rate: f64,
    pub wage_index: f64,
    pub total_global_grp: f64,
    pub unemployment_rate: f64,
    pub total_org_cash: f64,
    pub total_org_debt: f64,
    pub total_trade_value: f64,
    pub total_tariffs_collected: f64,
    pub total_freight_paid: f64,
    pub total_monopoly_rent: f64,
    pub active_nodes: u32,
    pub org_telemetry: Vec<OrgMacroTelemetry>,
}

/// Advances the world through one deterministic daily 5-step macroeconomic tick.
pub fn step_daily_macro(world: &mut World) -> Result<MacroStepSummary, SimError> {
    let mut config = world.remove_resource::<MacroSolverConfig>().unwrap_or_default();
    let mut scratch = world.remove_resource::<MacroSolverScratch>().unwrap_or_default();
    let graph = world.remove_resource::<SurfaceLogisticsGraph>();
    let logistics_cfg = world.remove_resource::<LogisticsSolverConfig>();

    let result = run_daily_macro_step(
        world,
        &mut config,
        graph.as_ref(),
        logistics_cfg.as_ref(),
        &mut scratch,
    );

    if let Some(g) = graph {
        world.insert_resource(g);
    }
    if let Some(lc) = logistics_cfg {
        world.insert_resource(lc);
    }
    world.insert_resource(config);
    world.insert_resource(scratch);
    if let Ok(ref summary) = result {
        world.insert_resource(summary.clone());
    }
    result
}

fn run_daily_macro_step(
    world: &mut World,
    config: &mut MacroSolverConfig,
    graph: Option<&SurfaceLogisticsGraph>,
    logistics_cfg: Option<&LogisticsSolverConfig>,
    scratch: &mut MacroSolverScratch,
) -> Result<MacroStepSummary, SimError> {
    config.validate()?;
    let day = config.current_day;
    scratch.begin_step(config);
    extract_macro_world(world, config, graph, scratch);

    let (cpi, global_base_rate, unemployment_rate) = compute_step1_prices_and_rates(config, scratch);
    let mut summary = MacroStepSummary {
        day,
        cpi,
        global_base_rate,
        wage_index: scratch.wage_index,
        unemployment_rate,
        active_nodes: scratch.nodes.iter().filter(|n| n.has_pop_or_stacks).count() as u32,
        ..MacroStepSummary::default()
    };

    run_production_ledger_step(config, cpi, scratch, &mut summary);
    run_trade_settlement_step(day, config, logistics_cfg, graph, scratch, &mut summary);
    run_household_step(config, scratch)?;
    run_credit_and_guardrails_step(global_base_rate, scratch, &mut summary)?;
    writeback_macro_world(world, scratch);

    config.current_day = config.current_day.saturating_add(1);
    Ok(summary)
}

fn compute_step1_prices_and_rates(
    config: &MacroSolverConfig,
    scratch: &mut MacroSolverScratch,
) -> (f64, f64, f64) {
    let (mut cpi_sum, mut cpi_w, mut emp_sum, mut unemp_sum) = (0.0, 0.0, 0u64, 0u64);
    for node in &scratch.nodes {
        emp_sum = emp_sum.saturating_add(node.employed);
        unemp_sum = unemp_sum.saturating_add(node.unemployed);
        if node.population > 0
            && let Some(ratio) = compute_node_basket_ratio(node, config)
        {
            let w = node.population as f64;
            cpi_sum += w * ratio;
            cpi_w += w;
        }
    }
    let cpi = if cpi_w > 0.0 { (cpi_sum / cpi_w).clamp(0.25, 4.0) } else { 1.0 };
    let r_base =
        (config.neutral_base_rate + config.cpi_rate_slope * (cpi - 1.0)).clamp(0.005, 0.20);
    let daily_damp = (config.monthly_damping_rate / 30.0).clamp(0.0, 0.10);
    scratch.wage_index =
        (scratch.wage_index + daily_damp * (cpi - scratch.wage_index)).clamp(0.50, 2.50);

    let labor_force = emp_sum.saturating_add(unemp_sum);
    let unemployment_rate = if labor_force > 0 { unemp_sum as f64 / labor_force as f64 } else { 0.0 };
    (cpi, r_base, unemployment_rate)
}

fn compute_node_basket_ratio(node: &scratch::MacroNodeWork, config: &MacroSolverConfig) -> Option<f64> {
    let (mut cat_sum, mut cat_cnt) = (0.0, 0u32);
    for cat in CPI_BASKET {
        let (mut tier_sum, mut tier_cnt) = (0.0, 0u32);
        for tier in CommodityTier::ALL {
            let flat = cell_flat_idx(CommodityId::new(cat, tier));
            let p_base = config.p_base[cat.index()][tier.index()];
            if tier.is_enabled_in(config.stage) && (node.spot_live_mask & (1u64 << flat)) != 0 && p_base > 0.0 {
                tier_sum += node.spot_prices[flat] / p_base;
                tier_cnt += 1;
            }
        }
        if tier_cnt > 0 {
            cat_sum += tier_sum / f64::from(tier_cnt);
            cat_cnt += 1;
        }
    }
    (cat_cnt > 0).then(|| cat_sum / f64::from(cat_cnt))
}

const fn default_p_base_table() -> [[f64; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT] {
    [
        [12.0, 65.0, 110.0, 950.0], [15.0, 55.0, 260.0, 1_100.0], [45.0, 80.0, 140.0, 420.0],
        [95.0, 150.0, 260.0, 680.0], [110.0, 180.0, 480.0, 1_900.0], [130.0, 280.0, 850.0, 4_200.0],
        [35.0, 145.0, 210.0, 12_000.0], [85.0, 150.0, 290.0, 760.0], [210.0, 520.0, 1_450.0, 6_800.0],
        [320.0, 740.0, 2_100.0, 9_500.0], [160.0, 390.0, 920.0, 3_400.0], [440.0, 1_250.0, 3_800.0, 15_500.0],
        [260.0, 680.0, 1_750.0, 6_200.0],
    ]
}
