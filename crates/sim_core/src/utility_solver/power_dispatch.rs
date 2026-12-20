//! Zero-allocation merit-order thermal/nuclear/hydro dispatch, dense fuel burn accounting,
//! energy storage charge/discharge, and P0..P3 priority shedding for Pass 1 (Power).

use crate::types::AstroNodeId;
use crate::utility::{PowerSourceKind, UtilityFuelSpec, UtilityPresetSpec};
use crate::utility_solver::scratch::UtilitySolverScratch;
use crate::utility_solver::types::{NodeWork, StackWork};

pub(super) struct PowerPassOutcome {
    pub max_residual_gw: f64,
    pub total_demand_gw: f64,
    pub total_served_gw: f64,
    pub total_p0_demand_gw: f64,
    pub total_p0_served_gw: f64,
    pub fuel_burned_kt: [f64; 4],
}

pub(super) fn dispatch_source_tier(
    body_id: AstroNodeId,
    has_o2: bool,
    source: PowerSourceKind,
    tier_idx: usize,
    needed_gw: f64,
    scratch: &mut UtilitySolverScratch,
) -> f64 {
    let spec = scratch.fuel_map.spec_for(source);
    if let Some(s) = spec
        && s.requires_oxidizer
        && !has_o2
    {
        return 0.0;
    }

    collect_tier_capacities(body_id, source, tier_idx, scratch);
    if scratch.dispatch_caps.is_empty() {
        return 0.0;
    }

    apply_fuel_limits(body_id, spec, scratch);
    for idx in scratch.node_cap_touched.drain(..) {
        scratch.node_cap_sum[idx] = 0.0;
    }
    let total_avail: f64 = scratch.dispatch_caps.iter().map(|&(_, c)| c).sum();
    if total_avail <= 0.0 {
        return 0.0;
    }
    let scale = (needed_gw / total_avail).min(1.0);
    commit_tier_dispatch(body_id, source, spec, scale, scratch)
}

fn collect_tier_capacities(
    body_id: AstroNodeId,
    source: PowerSourceKind,
    tier_idx: usize,
    scratch: &mut UtilitySolverScratch,
) {
    scratch.dispatch_caps.clear();
    let nodes = &scratch.body_nodes[&body_id];
    let presets = &scratch.preset_specs;
    let is_hydro = source == PowerSourceKind::Hydro;
    for &s_idx in &scratch.grid_dispatch_stacks[tier_idx] {
        let sw = &scratch.stacks[s_idx];
        let base_cap = presets[usize::from(sw.preset_idx)].output_rate.max(0.0) * sw.scale;
        let node_idx = sw.node_idx as usize;
        let cap = if is_hydro {
            base_cap * f64::from(nodes[node_idx].hydro_pot).clamp(0.0, 1.0)
        } else {
            base_cap
        };
        if cap > 0.0 {
            scratch.dispatch_caps.push((s_idx, cap));
            if scratch.node_cap_sum[node_idx] == 0.0 {
                scratch.node_cap_touched.push(node_idx);
            }
            scratch.node_cap_sum[node_idx] += cap;
        }
    }
}

fn apply_fuel_limits(
    body_id: AstroNodeId,
    spec: Option<UtilityFuelSpec>,
    scratch: &mut UtilitySolverScratch,
) {
    let Some(s) = spec else {
        return;
    };
    let Some(cid) = s.fuel_commodity else {
        return;
    };
    let dense_slot = scratch.fuel_map.slot(cid);
    let fuel_slice = scratch.body_fuel.get(&body_id).map_or(&[][..], Vec::as_slice);
    let gwh_per_kt = s.gwh_e_per_kt.max(0.0);
    for (s_idx, cap) in &mut scratch.dispatch_caps {
        let node_idx = scratch.stacks[*s_idx].node_idx as usize;
        let avail_kt = match dense_slot {
            Some(slot) => fuel_slice.get(node_idx).map_or(0.0, |nf| nf.fuel_kt[slot]),
            None => scratch.fuel_pool_overflow.get(&(body_id, node_idx, cid)).copied().unwrap_or(0.0),
        };
        let fuel_gw = (avail_kt * gwh_per_kt).max(0.0);
        let sum_cap = scratch.node_cap_sum[node_idx];
        if sum_cap > fuel_gw && sum_cap > 0.0 {
            *cap *= fuel_gw / sum_cap;
        }
    }
}

fn commit_tier_dispatch(
    body_id: AstroNodeId,
    source: PowerSourceKind,
    spec: Option<UtilityFuelSpec>,
    scale: f64,
    scratch: &mut UtilitySolverScratch,
) -> f64 {
    let mut dispatched_total = 0.0_f64;
    let summary_slot = fuel_summary_slot(source);
    let dense_slot = spec.and_then(|s| s.fuel_commodity).and_then(|c| scratch.fuel_map.slot(c));
    let nodes = scratch.body_nodes.get_mut(&body_id).expect("body exists");
    let mut fuel_vec = scratch.body_fuel.get_mut(&body_id);

    for &(s_idx, cap) in &scratch.dispatch_caps {
        let disp = cap * scale;
        if disp <= 0.0 {
            continue;
        }
        let node_idx = scratch.stacks[s_idx].node_idx as usize;
        let actual = if let Some(s) = spec
            && let Some(cid) = s.fuel_commodity
            && s.gwh_e_per_kt > 0.0
        {
            let burn_kt = if let Some(slot) = dense_slot {
                if let Some(nf) = fuel_vec.as_deref_mut().and_then(|v| v.get_mut(node_idx)) {
                    let avail_kt = nf.fuel_kt[slot];
                    let burn = (disp / s.gwh_e_per_kt).min(avail_kt).max(0.0);
                    nf.fuel_kt[slot] = (avail_kt - burn).max(0.0);
                    nf.burned_kt[slot] += burn;
                    if burn > 0.0 {
                        nodes[node_idx].set_fuel_burned(true);
                    }
                    burn
                } else {
                    0.0
                }
            } else {
                let key = (body_id, node_idx, cid);
                let avail_kt = scratch.fuel_pool_overflow.get(&key).copied().unwrap_or(0.0);
                let burn = (disp / s.gwh_e_per_kt).min(avail_kt).max(0.0);
                scratch.fuel_pool_overflow.insert(key, (avail_kt - burn).max(0.0));
                *scratch.fuel_burned_overflow.entry(key).or_insert(0.0) += burn;
                burn
            };
            if let Some(slot) = summary_slot
                && burn_kt > 0.0
            {
                scratch.fuel_burned_acc[slot].add(burn_kt);
            }
            burn_kt * s.gwh_e_per_kt
        } else {
            disp
        };
        nodes[node_idx].power_gen_gw += actual;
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

pub(super) fn charge_storage(
    storage_stacks: &[usize],
    surplus_gw: f64,
    nodes: &mut [NodeWork],
    stacks: &mut [StackWork],
    presets: &[UtilityPresetSpec],
    caps: &mut Vec<(usize, f64, f64, f64)>,
) -> f64 {
    if surplus_gw <= 1.0e-12 {
        return 0.0;
    }
    caps.clear();
    let mut sum_absorb = 0.0_f64;
    for &s_idx in storage_stacks {
        let sw = &stacks[s_idx];
        let p = &presets[usize::from(sw.preset_idx)];
        let cap_gwh = p.output_rate.max(0.0) * sw.scale;
        let eta = p.storage_round_trip_eta.clamp(0.01, 1.0);
        let rate = if p.power_draw_gw > 0.0 { p.power_draw_gw * sw.scale } else { cap_gwh };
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
    for &(s_idx, absorb, cap_gwh, eta) in caps.iter() {
        let c = absorb * scale;
        let sw = &mut stacks[s_idx];
        sw.stored_energy_gwh = (sw.stored_energy_gwh + c * eta).min(cap_gwh);
        nodes[sw.node_idx as usize].power_charge_gw += c;
        total += c;
    }
    total
}

pub(super) fn discharge_storage(
    storage_stacks: &[usize],
    deficit_gw: f64,
    nodes: &mut [NodeWork],
    stacks: &mut [StackWork],
    presets: &[UtilityPresetSpec],
    caps: &mut Vec<(usize, f64)>,
) -> f64 {
    caps.clear();
    let mut sum_avail = 0.0_f64;
    for &s_idx in storage_stacks {
        let sw = &stacks[s_idx];
        let p = &presets[usize::from(sw.preset_idx)];
        let cap_gwh = p.output_rate.max(0.0) * sw.scale;
        let rate = if p.power_draw_gw > 0.0 { p.power_draw_gw * sw.scale } else { cap_gwh };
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
    for &(s_idx, avail) in caps.iter() {
        let d = avail * scale;
        let sw = &mut stacks[s_idx];
        sw.stored_energy_gwh = (sw.stored_energy_gwh - d).max(0.0);
        nodes[sw.node_idx as usize].power_gen_gw += d;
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
