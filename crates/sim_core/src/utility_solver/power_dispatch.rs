//! Merit-order thermal/nuclear/hydro dispatch, fuel burn accounting, energy storage
//! charge/discharge, and P0..P3 priority shedding helpers for Pass 1 (Power).

use std::collections::HashMap;

use crate::assets::ClassAArchetype;
use crate::types::AstroNodeId;
use crate::utility::{PowerSourceKind, UtilityFuelSpec, UtilitySolverConfig};
use crate::utility_solver::types::{NodeWork, StackWork, UtilitySolverScratch};

pub(super) struct PowerPassOutcome {
    pub max_residual_gw: f64,
    pub total_demand_gw: f64,
    pub total_served_gw: f64,
    pub total_p0_demand_gw: f64,
    pub total_p0_served_gw: f64,
    pub fuel_burned_kt: [f64; 4],
}

#[allow(clippy::too_many_arguments)]
pub(super) fn dispatch_source_tier(
    body_id: AstroNodeId,
    has_o2: bool,
    source: PowerSourceKind,
    needed_gw: f64,
    config: &UtilitySolverConfig,
    stack_indices: &[usize],
    scratch: &mut UtilitySolverScratch,
    outcome: &mut PowerPassOutcome,
) -> f64 {
    let spec = config.fuel_specs.iter().find(|f| f.source == source).copied();
    if let Some(s) = spec
        && s.requires_oxidizer
        && !has_o2
    {
        return 0.0;
    }

    let (mut caps, node_cap_sum) = collect_tier_capacities(body_id, source, stack_indices, scratch);
    if caps.is_empty() {
        return 0.0;
    }

    apply_fuel_limits(body_id, spec, &node_cap_sum, &mut caps, scratch);
    let total_avail: f64 = caps.iter().map(|&(_, c)| c).sum();
    if total_avail <= 0.0 {
        return 0.0;
    }
    let scale = (needed_gw / total_avail).min(1.0);
    commit_tier_dispatch(body_id, source, spec, &caps, scale, scratch, outcome)
}

fn collect_tier_capacities(
    body_id: AstroNodeId,
    source: PowerSourceKind,
    stack_indices: &[usize],
    scratch: &UtilitySolverScratch,
) -> (Vec<(usize, f64)>, HashMap<usize, f64>) {
    let mut caps = Vec::new();
    let mut node_cap_sum = HashMap::new();
    let nodes = &scratch.body_nodes[&body_id];
    for &s_idx in stack_indices {
        let sw = &scratch.stacks[s_idx];
        if sw.archetype != ClassAArchetype::PowerPlant || sw.power_source != Some(source) {
            continue;
        }
        let base_cap = sw.output_rate.max(0.0) * f64::from(sw.count) * sw.health;
        let cap = if source == PowerSourceKind::Hydro {
            base_cap * f64::from(nodes[sw.node_idx].hydro_pot).clamp(0.0, 1.0)
        } else {
            base_cap
        };
        if cap > 0.0 {
            caps.push((s_idx, cap));
            *node_cap_sum.entry(sw.node_idx).or_insert(0.0) += cap;
        }
    }
    (caps, node_cap_sum)
}

fn apply_fuel_limits(
    body_id: AstroNodeId,
    spec: Option<UtilityFuelSpec>,
    node_cap_sum: &HashMap<usize, f64>,
    caps: &mut [(usize, f64)],
    scratch: &UtilitySolverScratch,
) {
    let Some(s) = spec else {
        return;
    };
    let Some(cid) = s.fuel_commodity else {
        return;
    };
    for (s_idx, cap) in caps.iter_mut() {
        let node_idx = scratch.stacks[*s_idx].node_idx;
        let avail_kt = scratch.fuel_pool.get(&(body_id, node_idx, cid)).copied().unwrap_or(0.0);
        let fuel_gw = (avail_kt * s.gwh_e_per_kt.max(0.0)).max(0.0);
        let sum_cap = node_cap_sum.get(&node_idx).copied().unwrap_or(0.0);
        if sum_cap > fuel_gw && sum_cap > 0.0 {
            *cap *= fuel_gw / sum_cap;
        }
    }
}

fn commit_tier_dispatch(
    body_id: AstroNodeId,
    source: PowerSourceKind,
    spec: Option<UtilityFuelSpec>,
    caps: &[(usize, f64)],
    scale: f64,
    scratch: &mut UtilitySolverScratch,
    outcome: &mut PowerPassOutcome,
) -> f64 {
    let mut dispatched_total = 0.0_f64;
    let fuel_slot = fuel_summary_slot(source);
    for &(s_idx, cap) in caps {
        let disp = cap * scale;
        if disp <= 0.0 {
            continue;
        }
        let node_idx = scratch.stacks[s_idx].node_idx;
        let actual = if let Some(s) = spec
            && let Some(cid) = s.fuel_commodity
            && s.gwh_e_per_kt > 0.0
        {
            let key = (body_id, node_idx, cid);
            let avail_kt = scratch.fuel_pool.get(&key).copied().unwrap_or(0.0);
            let burn_kt = (disp / s.gwh_e_per_kt).min(avail_kt).max(0.0);
            scratch.fuel_pool.insert(key, (avail_kt - burn_kt).max(0.0));
            *scratch.fuel_burned.entry(key).or_insert(0.0) += burn_kt;
            if let Some(slot) = fuel_slot {
                outcome.fuel_burned_kt[slot] += burn_kt;
            }
            burn_kt * s.gwh_e_per_kt
        } else {
            disp
        };
        scratch.body_nodes.get_mut(&body_id).expect("body")[node_idx].power_gen_gw += actual;
        dispatched_total += actual;
    }
    dispatched_total
}

fn fuel_summary_slot(source: PowerSourceKind) -> Option<usize> {
    match source {
        PowerSourceKind::Coal => Some(0),
        PowerSourceKind::OilPeaker => Some(1),
        PowerSourceKind::GasCcgt => Some(2),
        PowerSourceKind::NuclearFission => Some(3),
        _ => None,
    }
}

pub(super) fn charge_storage(stack_indices: &[usize], surplus_gw: f64, stacks: &mut [StackWork]) -> f64 {
    if surplus_gw <= 1.0e-12 {
        return 0.0;
    }
    let mut caps: Vec<(usize, f64, f64, f64)> = Vec::new();
    let mut sum_absorb = 0.0_f64;
    for &s_idx in stack_indices {
        let sw = &stacks[s_idx];
        if sw.archetype != ClassAArchetype::EnergyStorage {
            continue;
        }
        let cap_gwh = sw.output_rate.max(0.0) * f64::from(sw.count) * sw.health;
        let eta = sw.storage_round_trip_eta.clamp(0.01, 1.0);
        let rate = if sw.power_draw_gw > 0.0 {
            sw.power_draw_gw * f64::from(sw.count) * sw.health
        } else {
            cap_gwh
        };
        let absorb = rate.min((cap_gwh - sw.stored_energy_gwh).max(0.0) / eta);
        if absorb > 0.0 {
            caps.push((s_idx, absorb, cap_gwh, eta));
            sum_absorb += absorb;
        }
    }
    if sum_absorb <= 0.0 {
        return 0.0;
    }
    let scale = (surplus_gw / sum_absorb).min(1.0);
    let mut total = 0.0_f64;
    for (s_idx, absorb, cap_gwh, eta) in caps {
        let c = absorb * scale;
        let sw = &mut stacks[s_idx];
        sw.stored_energy_gwh = (sw.stored_energy_gwh + c * eta).min(cap_gwh);
        total += c;
    }
    total
}

pub(super) fn discharge_storage(
    stack_indices: &[usize],
    deficit_gw: f64,
    nodes: &mut [NodeWork],
    stacks: &mut [StackWork],
) -> f64 {
    let mut caps: Vec<(usize, f64)> = Vec::new();
    let mut sum_avail = 0.0_f64;
    for &s_idx in stack_indices {
        let sw = &stacks[s_idx];
        if sw.archetype != ClassAArchetype::EnergyStorage {
            continue;
        }
        let cap_gwh = sw.output_rate.max(0.0) * f64::from(sw.count) * sw.health;
        let rate = if sw.power_draw_gw > 0.0 {
            sw.power_draw_gw * f64::from(sw.count) * sw.health
        } else {
            cap_gwh
        };
        let avail = rate.min(sw.stored_energy_gwh.max(0.0));
        if avail > 0.0 {
            caps.push((s_idx, avail));
            sum_avail += avail;
        }
    }
    if sum_avail <= 0.0 {
        return 0.0;
    }
    let scale = (deficit_gw / sum_avail).min(1.0);
    let mut total = 0.0_f64;
    for (s_idx, avail) in caps {
        let d = avail * scale;
        let sw = &mut stacks[s_idx];
        sw.stored_energy_gwh = (sw.stored_energy_gwh - d).max(0.0);
        nodes[sw.node_idx].power_gen_gw += d;
        total += d;
    }
    total
}

pub(super) fn shed_priority_tiers(tier_demand: &[f64; 4], load_gw: f64) -> [f64; 4] {
    let mut rem = load_gw.max(0.0);
    let mut f = [1.0_f64; 4];
    for t in 0..4 {
        let dem = tier_demand[t];
        if dem <= 0.0 {
            f[t] = 1.0;
        } else if rem >= dem {
            f[t] = 1.0;
            rem -= dem;
        } else {
            f[t] = (rem / dem).clamp(0.0, 1.0);
            rem = 0.0;
        }
    }
    f
}
