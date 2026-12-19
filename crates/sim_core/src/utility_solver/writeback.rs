//! In-place ECS writeback of fuel burns, `AssetStack` states, `NodeInfrastructure`,
//! and `UtilityStepTelemetry` snapshots.

use bevy_ecs::prelude::World;

use crate::assets::{AssetStack, ClassAArchetype};
use crate::types::AstroNodeId;
use crate::utility::{NodeUtilitySnapshot, UtilityStepTelemetry};
use crate::utility_solver::types::{NodeWork, UtilitySolverScratch};
use crate::world::{NodeEconomy, NodeInfrastructure, NodeSpatial};

pub(super) fn writeback_world_and_telemetry(
    world: &mut World,
    body_ids: &[AstroNodeId],
    scratch: &UtilitySolverScratch,
    telemetry: &mut UtilityStepTelemetry,
) {
    for (&(body_id, node_idx, cid), &burn_kt) in &scratch.fuel_burned {
        if burn_kt <= 0.0 {
            continue;
        }
        if let Some(entity) = scratch
            .body_nodes
            .get(&body_id)
            .and_then(|v| v.get(node_idx))
            .and_then(|n| n.entity)
            && let Some(mut econ) = world.get_mut::<NodeEconomy>(entity)
        {
            let cell = econ.stockpiles.get_mut(cid);
            cell.current_kt = (cell.current_kt - burn_kt).max(0.0);
        }
    }

    for sw in &scratch.stacks {
        if let Some(mut stack) = world.get_mut::<AssetStack>(sw.entity) {
            stack.power_fulfillment = sw.power_fulfillment as f32;
            stack.compute_fulfillment = sw.compute_fulfillment as f32;
            if sw.archetype == ClassAArchetype::EnergyStorage {
                stack.stored_energy_gwh = sw.stored_energy_gwh;
            }
            if sw.archetype == ClassAArchetype::ComputeNode {
                stack.utilization = sw.next_util as f32;
            }
        }
    }

    writeback_snapshots_and_infra(world, body_ids, scratch, telemetry);
}

fn writeback_snapshots_and_infra(
    world: &mut World,
    body_ids: &[AstroNodeId],
    scratch: &UtilitySolverScratch,
    telemetry: &mut UtilityStepTelemetry,
) {
    let grid_f: Vec<f32> = telemetry.grids.iter().map(|g| g.weighted_fulfillment as f32).collect();

    for &body_id in body_ids {
        let Some(nodes) = scratch.body_nodes.get(&body_id) else {
            continue;
        };
        let snaps = telemetry.body_nodes.entry(body_id).or_default();
        snaps.resize(nodes.len(), NodeUtilitySnapshot::default());
        for (snap, nw) in snaps.iter_mut().zip(nodes.iter()) {
            *snap = build_node_snapshot(nw, &grid_f);
        }
    }

    let mut cached_id: Option<AstroNodeId> = None;
    let mut cached_slice: &[NodeWork] = &[];
    let mut q_infra = world.query::<(&NodeSpatial, &mut NodeInfrastructure)>();
    for (spatial, mut infra) in q_infra.iter_mut(world) {
        if cached_id != Some(spatial.id.body_id) {
            cached_id = Some(spatial.id.body_id);
            cached_slice = scratch.body_nodes.get(&spatial.id.body_id).map_or(&[], Vec::as_slice);
        }
        if let Some(nw) = cached_slice.get(spatial.id.node_index as usize)
            && (nw.has_active_power()
                || nw.compute_gen > 0.0
                || nw.compute_load > 0.0
                || infra.power_gen_gw != 0.0
                || infra.power_load_gw != 0.0
                || infra.compute_cap != 0.0
                || infra.compute_load != 0.0)
        {
            infra.power_gen_gw = nw.power_gen_gw as f32;
            infra.power_load_gw = nw.power_demand_gw as f32;
            infra.power_storage_gwh = nw.storage_gwh as f32;
            infra.compute_cap = nw.compute_gen as f32;
            infra.compute_load = nw.compute_load as f32;
        }
    }
}

#[inline]
fn build_node_snapshot(nw: &NodeWork, grid_f: &[f32]) -> NodeUtilitySnapshot {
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
