//! Single-pass grid stack demand evaluation, renewable generation, dispatch/storage
//! bucketing, and per-stack power fulfillment writeback for Pass 1 (Power).

use std::ops::Range;

use crate::assets::ClassAArchetype;
use crate::types::AstroNodeId;
use crate::utility::{PowerPriority, PowerSourceKind, UtilityPresetSpec};
use crate::utility_solver::scratch::UtilitySolverScratch;
use crate::utility_solver::types::{NodeWork, PrecomputedDiurnal, StackWork, dispatch_tier_index};

pub(super) fn evaluate_grid_stacks(
    body_id: AstroNodeId,
    idle: f64,
    diurnal: PrecomputedDiurnal,
    range: Range<usize>,
    scratch: &mut UtilitySolverScratch,
) -> ([f64; 4], f64) {
    let nodes = scratch.body_nodes.get_mut(&body_id).expect("body exists");
    let presets = &scratch.preset_specs;
    let mut tier_demand = [0.0_f64; 4];
    let mut ren_total = 0.0_f64;

    for &s_idx in &scratch.grid_stack_indices[range] {
        let sw = &mut scratch.stacks[s_idx];
        let preset = &presets[usize::from(sw.preset_idx)];
        let node = &mut nodes[sw.node_idx as usize];

        let demand = match preset.archetype {
            ClassAArchetype::EnergyStorage => {
                scratch.grid_storage_stacks.push(s_idx);
                0.0
            }
            ClassAArchetype::ComputeNode => {
                preset.power_draw_gw.max(0.0)
                    * sw.scale
                    * (idle + (1.0 - idle) * f64::from(sw.prev_util))
            }
            ClassAArchetype::PowerPlant => {
                ren_total += classify_power_plant(
                    s_idx, sw.scale, preset, node, &mut scratch.grid_dispatch_stacks,
                );
                eval_general_demand(sw, preset, node.local_solar_hour, diurnal)
            }
            _ => eval_general_demand(sw, preset, node.local_solar_hour, diurnal),
        };
        sw.demand_gw = demand.max(0.0);
        tier_demand[preset.power_priority as usize] += sw.demand_gw;
    }
    (tier_demand, ren_total)
}

#[inline]
fn eval_general_demand(
    sw: &StackWork,
    preset: &UtilityPresetSpec,
    local_solar_hour: f64,
    diurnal: PrecomputedDiurnal,
) -> f64 {
    let mut d = preset.power_draw_gw.max(0.0) * sw.scale;
    if d == 0.0 {
        return 0.0;
    }
    if preset.applies_diurnal_curve {
        d *= diurnal.eval_normalized(local_solar_hour);
    }
    if preset.power_priority != PowerPriority::P0LifeSupportBootstrap
        && preset.local_compute_load > preset.local_compute_gen
    {
        d *= f64::from(sw.prev_compute_fulfillment);
    }
    d
}

#[inline]
fn classify_power_plant(
    s_idx: usize,
    scale: f64,
    preset: &UtilityPresetSpec,
    node: &mut NodeWork,
    dispatch_stacks: &mut [Vec<usize>; 5],
) -> f64 {
    let Some(src) = preset.power_source else {
        return 0.0;
    };
    if let Some(tier) = dispatch_tier_index(src) {
        dispatch_stacks[tier].push(s_idx);
        return 0.0;
    }
    let cap = preset.output_rate.max(0.0) * scale;
    let plant_gw = match src {
        PowerSourceKind::SolarPv => cap * (node.solar_irradiance / 1_000.0).clamp(0.0, 1.0),
        PowerSourceKind::Wind => {
            let base = f64::from(node.wind_cf).clamp(0.0, 1.0);
            let cf = if node.is_coastal() {
                (base * (1.0 + preset.ocean_adjacency_bonus.max(0.0))).clamp(0.0, 1.0)
            } else {
                base
            };
            cap * cf
        }
        PowerSourceKind::Geothermal => cap * f64::from(node.geo_pot).clamp(0.0, 1.0),
        _ => 0.0,
    };
    node.power_gen_gw += plant_gw;
    plant_gw
}

pub(super) fn apply_grid_stack_results(
    stack_indices: &[usize],
    tier_f: [f64; 4],
    nodes: &mut [NodeWork],
    stacks: &mut [StackWork],
    presets: &[UtilityPresetSpec],
) {
    for &s_idx in stack_indices {
        let sw = &mut stacks[s_idx];
        let preset = &presets[usize::from(sw.preset_idx)];
        let node = &mut nodes[sw.node_idx as usize];
        let pf = if preset.archetype == ClassAArchetype::EnergyStorage {
            node.storage_gwh += sw.stored_energy_gwh;
            node.storage_cap_gwh += preset.output_rate.max(0.0) * sw.scale;
            tier_f[0]
        } else {
            let tier = preset.power_priority as usize;
            node.power_demand_gw += sw.demand_gw;
            node.power_served_gw += sw.demand_gw * tier_f[tier];
            tier_f[tier]
        };
        sw.power_fulfillment = pf;
    }
}
