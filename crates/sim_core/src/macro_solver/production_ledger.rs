//! Step 2 of `step_daily_macro`: local output shares, Option C monopoly rent,
//! input/wage/maintenance accounting, two-tier host + domicile taxation,
//! pro-rata equity profit settlement, `local_grp` smoothing, and damped utilization.

use crate::assets::{AssetOutput, ClassAArchetype, DurableCapKind, ServiceKind};
use crate::types::{ActorId, OrganisationId};

use super::scratch::{MacroNodeWork, MacroSolverScratch, MacroStackWork, cell_flat_idx};
use super::{MacroSolverConfig, MacroStepSummary};

struct StackAccounting {
    revenue: f64,
    monopoly_rent: f64,
    input_cost: f64,
    wage_bill: f64,
    total_cost: f64,
    gross_profit: f64,
    book_value: f64,
}

/// Runs Step 2 across all active surface nodes in canonical sorted order.
pub(super) fn run_production_ledger_step(
    config: &MacroSolverConfig,
    cpi: f64,
    scratch: &mut MacroSolverScratch,
    summary: &mut MacroStepSummary,
) {
    let daily_damp = (config.monthly_damping_rate / 30.0).clamp(0.0, 0.005);
    let grp_alpha = (config.monthly_damping_rate / 30.0).clamp(0.001, 0.25);

    for node_slot in 0..scratch.nodes.len() {
        let (start, end) = (scratch.nodes[node_slot].stack_start, scratch.nodes[node_slot].stack_end);
        if start < end {
            tally_node_output_shares(start, end, scratch);
            settle_node_stacks(node_slot, start, end, config, cpi, daily_damp, scratch, summary);
        }
        update_node_grp(&mut scratch.nodes[node_slot], grp_alpha, summary);
    }
}

fn tally_node_output_shares(start: usize, end: usize, scratch: &mut MacroSolverScratch) {
    scratch.node_output_totals.clear();
    scratch.node_org_outputs.clear();
    for idx in start..end {
        let stack = &scratch.stacks[idx];
        let Some(p_idx) = stack.preset_idx else { continue; };
        let preset = &scratch.presets[p_idx];
        if !preset.enabled || stack.count == 0 { continue; }
        let qty = stack_active_units(stack) * preset.spec.output_rate.max(0.0);
        if qty > 0.0 {
            add_output_total(&mut scratch.node_output_totals, preset.spec.output, qty);
            add_org_output(&mut scratch.node_org_outputs, preset.spec.output, stack.owner_org_id, qty);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn settle_node_stacks(
    node_slot: usize,
    start: usize,
    end: usize,
    config: &MacroSolverConfig,
    cpi: f64,
    daily_damp: f64,
    scratch: &mut MacroSolverScratch,
    summary: &mut MacroStepSummary,
) {
    let host_org_id = scratch.nodes[node_slot].sovereign_org_id;
    let wage_index = scratch.wage_index;
    for idx in start..end {
        let Some(p_idx) = scratch.stacks[idx].preset_idx else { continue; };
        if !scratch.presets[p_idx].enabled || scratch.stacks[idx].count == 0 { continue; }
        let (owner_id, owner_slot, arch) = (
            scratch.stacks[idx].owner_org_id,
            scratch.stacks[idx].owner_org_slot,
            scratch.stacks[idx].archetype,
        );
        let acct = compute_stack_accounting(idx, node_slot, p_idx, config, cpi, wage_index, scratch);
        let tax = apply_two_tier_taxes(acct.gross_profit, owner_id, owner_slot, host_org_id, config, scratch);
        let net_profit = acct.gross_profit - tax;

        settle_equity_profit(idx, owner_slot, net_profit, scratch);
        record_stack_telemetry(node_slot, owner_slot, &acct, tax, net_profit, scratch, summary);
        let org_floor = owner_slot.map_or(0.0, |s| scratch.orgs[s].utilization_floor.clamp(0.0, 1.0));
        apply_damped_utilization(&mut scratch.stacks[idx], arch, acct.gross_profit, org_floor, daily_damp);
    }
}

fn compute_stack_accounting(
    stack_idx: usize,
    node_slot: usize,
    preset_idx: usize,
    config: &MacroSolverConfig,
    cpi: f64,
    wage_index: f64,
    scratch: &MacroSolverScratch,
) -> StackAccounting {
    let stack = &scratch.stacks[stack_idx];
    let spec = &scratch.presets[preset_idx].spec;
    let active_units = stack_active_units(stack);
    let count_f = f64::from(stack.count);
    let output_qty = active_units * spec.output_rate.max(0.0);
    let p_i = resolve_output_price(spec.output, &scratch.nodes[node_slot], cpi);
    let share = lookup_org_share(&scratch.node_output_totals, &scratch.node_org_outputs, spec.output, stack.owner_org_id);
    let rent_seeking = stack.owner_org_slot.map_or(0.0, |s| f64::from(scratch.orgs[s].rent_seeking).max(0.0));
    let p_sale = apply_option_c_monopoly_price(p_i, share, rent_seeking, config.monopoly_rent_coeff);

    let revenue = output_qty * p_sale;
    let monopoly_rent = (output_qty * (p_sale - p_i)).max(0.0);
    let input_cost = compute_input_cost(&spec.inputs, active_units, &scratch.nodes[node_slot]);
    let wage_bill = active_units * spec.daily_wage_bill_per_unit.max(0.0) * wage_index;
    let maintenance = count_f * spec.daily_maintenance_per_unit.max(0.0) * cpi;
    let total_cost = input_cost + wage_bill + maintenance;
    let book_value = count_f * f64::from(stack.health).clamp(0.0, 1.0) * spec.book_value_per_unit.max(0.0);
    StackAccounting {
        revenue, monopoly_rent, input_cost, wage_bill, total_cost,
        gross_profit: revenue - total_cost, book_value,
    }
}

fn record_stack_telemetry(
    node_slot: usize,
    owner_slot: Option<usize>,
    acct: &StackAccounting,
    total_tax: f64,
    net_profit: f64,
    scratch: &mut MacroSolverScratch,
    summary: &mut MacroStepSummary,
) {
    scratch.nodes[node_slot].wages_earned += acct.wage_bill;
    scratch.nodes[node_slot].daily_value_added += (acct.revenue - acct.input_cost).max(0.0);
    summary.total_monopoly_rent += acct.monopoly_rent;
    if let Some(s) = owner_slot {
        let t = &mut scratch.orgs[s].telemetry;
        t.revenue += acct.revenue;
        t.costs += acct.total_cost;
        t.taxes_paid += total_tax;
        t.net_profit += net_profit;
        t.monopoly_rent_collected += acct.monopoly_rent;
        t.book_value += acct.book_value;
    }
}

#[inline]
pub(super) fn apply_option_c_monopoly_price(p_i: f64, share: f64, rent_seeking: f64, coeff: f64) -> f64 {
    if share > 0.50 && rent_seeking > 0.0 && coeff > 0.0 {
        let excess_share = ((share - 0.50) / 0.50).clamp(0.0, 1.0);
        p_i * (1.0 + coeff * rent_seeking * excess_share)
    } else {
        p_i
    }
}

fn apply_two_tier_taxes(
    gross_profit: f64,
    owner_org_id: OrganisationId,
    owner_slot: Option<usize>,
    host_org_id: Option<OrganisationId>,
    config: &MacroSolverConfig,
    scratch: &mut MacroSolverScratch,
) -> f64 {
    if gross_profit <= 0.0 { return 0.0; }
    let mut host_tax = 0.0;
    if let Some(host_id) = host_org_id && let Some(&host_slot) = scratch.org_index.get(&host_id) {
        host_tax = gross_profit * config.host_corp_tax_rate.clamp(0.0, 1.0);
        scratch.orgs[host_slot].ledger.cash_balance += host_tax;
        scratch.orgs[host_slot].taxes_collected += host_tax;
    }
    let mut repat_tax = 0.0;
    if let Some(dom_id) = owner_slot.and_then(|s| scratch.orgs[s].home_nation_id)
        && Some(dom_id) != host_org_id
        && dom_id != owner_org_id
        && let Some(&dom_slot) = scratch.org_index.get(&dom_id)
    {
        repat_tax = (gross_profit - host_tax).max(0.0) * config.domicile_repatriation_tax_rate.clamp(0.0, 1.0);
        scratch.orgs[dom_slot].ledger.cash_balance += repat_tax;
        scratch.orgs[dom_slot].taxes_collected += repat_tax;
    }
    host_tax + repat_tax
}

fn settle_equity_profit(stack_idx: usize, owner_slot: Option<usize>, net_profit: f64, scratch: &mut MacroSolverScratch) {
    let shares = &scratch.stacks[stack_idx].equity_shares;
    let share_sum: f64 = shares.iter().filter(|(_, w)| w.is_finite() && *w > 0.0).map(|(_, w)| *w).sum();
    if share_sum <= 0.0 {
        if let Some(slot) = owner_slot { scratch.orgs[slot].ledger.cash_balance += net_profit; }
        return;
    }
    let mut unabsorbed_loss = 0.0;
    for &(actor, weight) in shares {
        if !weight.is_finite() || weight <= 0.0 { continue; }
        let delta = net_profit * (weight / share_sum);
        match actor {
            ActorId::Organisation(oid) => {
                if let Some(&slot) = scratch.org_index.get(&oid) { scratch.orgs[slot].ledger.cash_balance += delta; }
            }
            ActorId::Agent(aid) => {
                if let Some(&slot) = scratch.agent_index.get(&aid) {
                    let next = scratch.agents[slot].ledger.cash_balance + delta;
                    if next < 0.0 { unabsorbed_loss += next; scratch.agents[slot].ledger.cash_balance = 0.0; }
                    else { scratch.agents[slot].ledger.cash_balance = next; }
                    scratch.agents[slot].dirty = true;
                }
            }
        }
    }
    if unabsorbed_loss < 0.0 && let Some(slot) = owner_slot {
        scratch.orgs[slot].ledger.cash_balance += unabsorbed_loss;
    }
}

fn apply_damped_utilization(
    stack: &mut MacroStackWork,
    archetype: ClassAArchetype,
    gross_profit: f64,
    org_floor: f32,
    daily_damp: f64,
) {
    let min_floor = org_floor.max(essential_utilization_floor(archetype)).clamp(0.0, 1.0);
    let step = daily_damp as f32;
    let cur = stack.utilization.clamp(0.0, 1.0);
    let next = if gross_profit >= 0.0 { (cur + step).clamp(min_floor, 1.0) } else { (cur - step).clamp(min_floor, 1.0) };
    if (next - stack.utilization).abs() > 0.0 {
        stack.next_utilization = next;
        stack.dirty_util = true;
    }
}

#[inline]
pub(super) const fn essential_utilization_floor(archetype: ClassAArchetype) -> f32 {
    match archetype {
        ClassAArchetype::PowerPlant | ClassAArchetype::EnergyStorage | ClassAArchetype::ComputeNode
        | ClassAArchetype::Housing | ClassAArchetype::Hospital | ClassAArchetype::AgriProducer
        | ClassAArchetype::Extractor | ClassAArchetype::Processor => 0.75,
        _ => 0.0,
    }
}

fn update_node_grp(node: &mut MacroNodeWork, alpha: f64, summary: &mut MacroStepSummary) {
    let annualized = node.daily_value_added * 365.0;
    let prev = if node.local_grp.is_finite() && node.local_grp >= 0.0 { node.local_grp } else { 0.0 };
    node.local_grp = (prev + alpha * (annualized - prev)).max(0.0);
    summary.total_global_grp += node.local_grp;
}

#[inline]
fn stack_active_units(s: &MacroStackWork) -> f64 {
    f64::from(s.count) * f64::from(s.utilization).clamp(0.0, 1.0) * f64::from(s.health).clamp(0.0, 1.0)
        * f64::from(s.power_fulfillment).clamp(0.0, 1.0) * f64::from(s.compute_fulfillment).clamp(0.0, 1.0)
}

fn compute_input_cost(inputs: &[crate::economy_solver::EconomyRecipeInput], units: f64, node: &MacroNodeWork) -> f64 {
    inputs.iter().map(|i| units * i.rate_kt_day.max(0.0) * node.spot_prices[cell_flat_idx(i.commodity)]).sum()
}

fn resolve_output_price(output: AssetOutput, node: &MacroNodeWork, cpi: f64) -> f64 {
    match output {
        AssetOutput::Stockpile(cid) => node.spot_prices[cell_flat_idx(cid)],
        AssetOutput::PowerGw => 450.0 * cpi,
        AssetOutput::StorageGwh => 30.0 * cpi,
        AssetOutput::Compute => 6.0 * cpi,
        AssetOutput::BuildCapacity => 1_200.0 * cpi,
        AssetOutput::StockpileCap => 1.5 * cpi,
        AssetOutput::DurableCapacity(DurableCapKind::MerchantFleetCap) => 0.8 * cpi,
        AssetOutput::DurableCapacity(DurableCapKind::AirFleetCap) => 3.5 * cpi,
        AssetOutput::DurableCapacity(_) => 120.0 * cpi,
        AssetOutput::Service(ServiceKind::Habitation) => 0.005 * cpi,
        AssetOutput::Service(ServiceKind::Terminal) => 2.0 * cpi,
        AssetOutput::Service(_) => 400.0 * cpi,
    }
}

fn add_output_total(totals: &mut Vec<(AssetOutput, f64)>, output: AssetOutput, qty: f64) {
    if let Some((_, sum)) = totals.iter_mut().find(|(o, _)| *o == output) { *sum += qty; }
    else { totals.push((output, qty)); }
}

fn add_org_output(org_outs: &mut Vec<(AssetOutput, OrganisationId, f64)>, output: AssetOutput, id: OrganisationId, qty: f64) {
    if let Some((_, _, sum)) = org_outs.iter_mut().find(|(o, oid, _)| *o == output && *oid == id) { *sum += qty; }
    else { org_outs.push((output, id, qty)); }
}

fn lookup_org_share(totals: &[(AssetOutput, f64)], org_outs: &[(AssetOutput, OrganisationId, f64)], output: AssetOutput, id: OrganisationId) -> f64 {
    let total = totals.iter().find(|(o, _)| *o == output).map_or(0.0, |(_, v)| *v);
    if total <= 0.0 { return 0.0; }
    let org_qty = org_outs.iter().find(|(o, oid, _)| *o == output && *oid == id).map_or(0.0, |(_, _, v)| *v);
    (org_qty / total).clamp(0.0, 1.0)
}
