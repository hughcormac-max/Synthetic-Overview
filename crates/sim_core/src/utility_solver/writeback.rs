//! Sequential in-place ECS writeback of fuel burns, `AssetStack` states,
//! `NodeInfrastructure`, and `UtilityStepTelemetry` snapshots.

use bevy_ecs::prelude::{Entity, World};

use crate::assets::{AssetStack, ClassAArchetype};
use crate::neumaier::NeumaierSum;
use crate::resources::CommodityId;
use crate::types::AstroNodeId;
use crate::utility::{
    NodeUtilitySnapshot, PowerSourceKind, UtilityPresetSpec, UtilitySolverConfig,
    UtilityStepTelemetry,
};
use crate::utility_solver::scratch::UtilitySolverScratch;
use crate::utility_solver::types::{NodeFuel, NodeWork, StackWork};
use crate::world::{NodeEconomy, NodeInfrastructure, NodeSpatial};

pub(super) fn writeback_world_and_telemetry(
    world: &mut World,
    config: &UtilitySolverConfig,
    body_ids: &[AstroNodeId],
    scratch: &mut UtilitySolverScratch,
    telemetry: &mut UtilityStepTelemetry,
) -> [f64; 4] {
    writeback_stacks(world, scratch);
    writeback_snapshots(body_ids, scratch, telemetry);
    writeback_nodes_and_fuel(world, config, scratch)
}

fn writeback_stacks(world: &mut World, scratch: &UtilitySolverScratch) {
    let presets = &scratch.preset_specs;
    if scratch.stack_id_identity {
        let mut q = world.query::<(Entity, &mut AssetStack)>();
        for (entity, mut stack) in q.iter_mut(world) {
            if let Some(sw) = scratch.stacks.get(stack.id.0 as usize)
                && sw.entity == entity
            {
                apply_stack_writeback(&mut stack, sw, presets);
            }
        }
    } else if scratch.stack_id_dense {
        let mut q = world.query::<(Entity, &mut AssetStack)>();
        for (entity, mut stack) in q.iter_mut(world) {
            let w_idx =
                scratch.stack_id_to_work.get(stack.id.0 as usize).copied().unwrap_or(u32::MAX);
            if w_idx != u32::MAX {
                let sw = &scratch.stacks[w_idx as usize];
                if sw.entity == entity {
                    apply_stack_writeback(&mut stack, sw, presets);
                }
            }
        }
    } else {
        for sw in &scratch.stacks {
            if let Some(mut stack) = world.get_mut::<AssetStack>(sw.entity) {
                apply_stack_writeback(&mut stack, sw, presets);
            }
        }
    }
}

#[inline]
fn apply_stack_writeback(stack: &mut AssetStack, sw: &StackWork, presets: &[UtilityPresetSpec]) {
    stack.power_fulfillment = sw.power_fulfillment as f32;
    stack.compute_fulfillment = sw.compute_fulfillment;
    let archetype = presets[usize::from(sw.preset_idx)].archetype;
    if archetype == ClassAArchetype::EnergyStorage {
        stack.stored_energy_gwh = sw.stored_energy_gwh;
    } else if archetype == ClassAArchetype::ComputeNode {
        stack.utilization = sw.next_util;
    }
}

fn writeback_snapshots(
    body_ids: &[AstroNodeId],
    scratch: &mut UtilitySolverScratch,
    telemetry: &mut UtilityStepTelemetry,
) {
    scratch.grid_f.clear();
    scratch.grid_f.extend(telemetry.grids.iter().map(|g| g.weighted_fulfillment as f32));

    for &body_id in body_ids {
        let Some(nodes) = scratch.body_nodes.get(&body_id) else {
            continue;
        };
        let snaps = telemetry.body_nodes.entry(body_id).or_default();
        snaps.resize(nodes.len(), NodeUtilitySnapshot::default());
        for (snap, nw) in snaps.iter_mut().zip(nodes.iter()) {
            *snap = build_node_snapshot(nw, &scratch.grid_f);
        }
    }
}

#[inline]
fn commodity_summary_slot(config: &UtilitySolverConfig, cid: CommodityId) -> Option<usize> {
    config.fuel_specs.iter().find_map(|spec| {
        if spec.fuel_commodity != Some(cid) {
            return None;
        }
        match spec.source {
            PowerSourceKind::Coal => Some(0),
            PowerSourceKind::OilPeaker => Some(1),
            PowerSourceKind::GasCcgt => Some(2),
            PowerSourceKind::NuclearFission => Some(3),
            _ => None,
        }
    })
}

#[inline]
fn deduct_fuel_cell(econ: &mut NodeEconomy, cid: CommodityId, burn_kt: f64) -> f64 {
    let cell = econ.stockpiles.get_mut(cid);
    let before = cell.current_kt;
    let after = (before - burn_kt).max(0.0);
    cell.current_kt = after;
    before - after
}

#[derive(Default)]
struct RealizedBurns {
    dense: Vec<(AstroNodeId, usize, [f64; 4])>,
    overflow: Vec<(AstroNodeId, usize, CommodityId, f64)>,
}

fn writeback_nodes_and_fuel(
    world: &mut World,
    config: &UtilitySolverConfig,
    scratch: &UtilitySolverScratch,
) -> [f64; 4] {
    let has_overflow = !scratch.fuel_burned_overflow.is_empty();
    let mut burns = RealizedBurns::default();
    let (mut cached_id, mut cached_slice, mut cached_fuel) = (None, &[][..], &[][..]);

    let mut q =
        world.query::<(&NodeSpatial, Option<&mut NodeEconomy>, Option<&mut NodeInfrastructure>)>();
    for (spatial, econ, infra) in q.iter_mut(world) {
        let body_id = spatial.id.body_id;
        if cached_id != Some(body_id) {
            cached_id = Some(body_id);
            cached_slice = scratch.body_nodes.get(&body_id).map_or(&[], Vec::as_slice);
            cached_fuel = scratch.body_fuel.get(&body_id).map_or(&[], Vec::as_slice);
        }
        let idx = spatial.id.node_index as usize;
        let Some(nw) = cached_slice.get(idx) else { continue };
        if (nw.has_fuel_burned() || has_overflow)
            && let Some(mut econ) = econ
        {
            apply_node_fuel_burn(
                (body_id, idx, nw.has_fuel_burned()), cached_fuel, scratch, &mut econ, &mut burns,
            );
        }
        if let Some(mut infra) = infra {
            apply_infra_writeback(nw, &mut infra);
        }
    }
    finalize_realized_burns(config, scratch, &mut burns)
}

#[inline]
fn apply_infra_writeback(nw: &NodeWork, infra: &mut NodeInfrastructure) {
    let dirty = nw.has_active_power() || nw.compute_gen > 0.0 || nw.compute_load > 0.0
        || infra.power_gen_gw != 0.0 || infra.power_load_gw != 0.0
        || infra.compute_cap != 0.0 || infra.compute_load != 0.0;
    if dirty {
        infra.power_gen_gw = nw.power_gen_gw as f32;
        infra.power_load_gw = nw.power_demand_gw as f32;
        infra.power_storage_gwh = nw.storage_gwh as f32;
        infra.compute_cap = nw.compute_gen as f32;
        infra.compute_load = nw.compute_load as f32;
    }
}

fn apply_node_fuel_burn(
    (body_id, idx, has_dense): (AstroNodeId, usize, bool),
    cached_fuel: &[NodeFuel],
    scratch: &UtilitySolverScratch,
    econ: &mut NodeEconomy,
    burns: &mut RealizedBurns,
) {
    let (fuel_count, fuel_cids) = (scratch.fuel_map.count, scratch.fuel_map.commodities);
    if has_dense
        && let Some(nf) = cached_fuel.get(idx)
    {
        let (mut deltas, mut any) = ([0.0_f64; 4], false);
        for (slot, cid_opt) in fuel_cids.iter().enumerate().take(fuel_count) {
            if nf.burned_kt[slot] > 0.0
                && let Some(cid) = *cid_opt
            {
                let actual = deduct_fuel_cell(econ, cid, nf.burned_kt[slot]);
                if actual > 0.0 {
                    deltas[slot] = actual;
                    any = true;
                }
            }
        }
        if any {
            burns.dense.push((body_id, idx, deltas));
        }
    }
    for (&(bid, nidx, cid), &burn_kt) in &scratch.fuel_burned_overflow {
        if bid == body_id && nidx == idx && burn_kt > 0.0 {
            let actual = deduct_fuel_cell(econ, cid, burn_kt);
            if actual > 0.0 {
                burns.overflow.push((body_id, idx, cid, actual));
            }
        }
    }
}

fn finalize_realized_burns(
    config: &UtilitySolverConfig,
    scratch: &UtilitySolverScratch,
    burns: &mut RealizedBurns,
) -> [f64; 4] {
    let (fuel_count, fuel_cids) = (scratch.fuel_map.count, scratch.fuel_map.commodities);
    let dense_slots: [Option<usize>; 4] = std::array::from_fn(|i| {
        (i < fuel_count)
            .then(|| fuel_cids[i].and_then(|cid| commodity_summary_slot(config, cid)))
            .flatten()
    });
    let mut realized = [NeumaierSum::new(); 4];
    if !burns.dense.is_sorted_by_key(|&(bid, idx, _)| (bid, idx)) {
        burns.dense.sort_unstable_by_key(|&(bid, idx, _)| (bid, idx));
    }
    for &(_, _, deltas) in &burns.dense {
        for (slot, &actual) in deltas.iter().enumerate().take(fuel_count) {
            if actual > 0.0
                && let Some(sum_slot) = dense_slots[slot]
            {
                realized[sum_slot].add(actual);
            }
        }
    }
    if !burns.overflow.is_empty() {
        if !burns.overflow.is_sorted_by_key(|&(bid, idx, cid, _)| (bid, idx, cid)) {
            burns.overflow.sort_unstable_by_key(|&(bid, idx, cid, _)| (bid, idx, cid));
        }
        for &(_, _, cid, actual) in &burns.overflow {
            if let Some(sum_slot) = commodity_summary_slot(config, cid) {
                realized[sum_slot].add(actual);
            }
        }
    }
    [realized[0].total(), realized[1].total(), realized[2].total(), realized[3].total()]
}

#[inline]
fn build_node_snapshot(nw: &NodeWork, grid_f: &[f32]) -> NodeUtilitySnapshot {
    if !nw.has_active_power() && nw.compute_gen == 0.0 && nw.compute_load == 0.0 {
        return NodeUtilitySnapshot {
            solar_irradiance_w_m2: nw.solar_irradiance as f32,
            cos_zenith: nw.cos_zenith as f32,
            local_solar_hour: nw.local_solar_hour as f32,
            grid_id: nw.grid_id,
            ..NodeUtilitySnapshot::default()
        };
    }
    let power_f = if nw.power_demand_gw > 0.0 {
        (nw.power_served_gw / nw.power_demand_gw).clamp(0.0, 1.0) as f32
    } else if (nw.grid_id as usize) < grid_f.len() {
        grid_f[nw.grid_id as usize]
    } else {
        0.0
    };
    let soc = if nw.storage_cap_gwh > 0.0 {
        (nw.storage_gwh / nw.storage_cap_gwh).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let compute_f = if nw.compute_load > 0.0 {
        (nw.compute_served / nw.compute_load).clamp(0.0, 1.0) as f32
    } else if nw.compute_gen > 0.0 {
        1.0
    } else {
        0.0
    };
    let dominant_layer = if nw.layer_weights[2] > nw.layer_weights[1]
        && nw.layer_weights[2] > nw.layer_weights[0]
    {
        2
    } else {
        u8::from(nw.layer_weights[1] > nw.layer_weights[0])
    };

    NodeUtilitySnapshot {
        solar_irradiance_w_m2: nw.solar_irradiance as f32,
        cos_zenith: nw.cos_zenith as f32,
        local_solar_hour: nw.local_solar_hour as f32,
        grid_id: nw.grid_id,
        power_gen_gw: nw.power_gen_gw as f32,
        power_load_gw: nw.power_demand_gw as f32,
        power_fulfillment: power_f,
        storage_soc_frac: soc,
        compute_gen: nw.compute_gen as f32,
        compute_load: nw.compute_load as f32,
        compute_fulfillment: compute_f,
        dominant_comms_layer: dominant_layer,
    }
}
