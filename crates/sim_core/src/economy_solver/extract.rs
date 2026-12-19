//! Single-pass deterministic ECS extraction and cached surface topology CSR
//! construction for `step_daily_economy`.

use bevy_ecs::prelude::{Entity, World};
use smallvec::SmallVec;

use crate::assets::AssetStack;
use crate::types::{AstroNodeId, SurfaceDomain};
use crate::utility::UtilityStepTelemetry;
use crate::world::{NodeEnvironment, NodeSociety, NodeSpatial};

use super::ConstructionQueue;
use super::scratch::{EconNodeWork, EconStackWork, EconomySolverScratch};

/// Extracts sorted stacks, active surface nodes, cached coastal/neighbor topology,
/// and optional `UtilityStepTelemetry` P0 power hints into `scratch`.
pub(super) fn extract_economy_world(
    world: &mut World,
    queue: &ConstructionQueue,
    scratch: &mut EconomySolverScratch,
) {
    extract_stacks(world, scratch);
    mark_stack_ranges_and_targets(queue, scratch);
    extract_nodes(world, scratch);
    sync_body_topology_caches(world, scratch);
    apply_topology_and_p0_hints(world, scratch);
    collect_active_nodes(scratch);
}

fn extract_stacks(world: &mut World, scratch: &mut EconomySolverScratch) {
    let mut is_sorted = true;
    let mut prev_key: Option<(AstroNodeId, u32, u32)> = None;

    let mut q = world.query::<(Entity, &AssetStack)>();
    for (entity, stack) in q.iter(world) {
        scratch.max_stack_id = scratch.max_stack_id.max(stack.id.0);
        let Some(preset_idx) = scratch.lookup_preset_idx(stack.key.preset_id) else {
            continue;
        };
        let body_id = stack.key.node_id.body_id;
        let node_index = stack.key.node_id.node_index;
        let key = (body_id, node_index, stack.id.0);
        if let Some(prev) = prev_key
            && key < prev
        {
            is_sorted = false;
        }
        prev_key = Some(key);
        let util = stack.utilization.clamp(0.0, 1.0);
        scratch.stacks.push(EconStackWork {
            entity,
            id: stack.id,
            body_id,
            node_index,
            owner_org_id: stack.key.owner_org_id,
            archetype: stack.key.archetype,
            preset_id: stack.key.preset_id,
            comms_layer: stack.key.comms_layer,
            preset_idx,
            count: stack.count,
            health: stack.avg_condition_health.clamp(0.0, 1.0),
            next_utilization: util,
            power_fulfillment: stack.power_fulfillment.clamp(0.0, 1.0),
            compute_fulfillment: stack.compute_fulfillment.clamp(0.0, 1.0),
            equipment_stock: stack.equipment_stock.max(0.0),
            dirty_util: false,
            dirty_health: false,
            dirty_equip: false,
        });
    }

    if !is_sorted {
        scratch
            .stacks
            .sort_unstable_by_key(|s| (s.body_id, s.node_index, s.id));
    }
}

fn mark_stack_ranges_and_targets(queue: &ConstructionQueue, scratch: &mut EconomySolverScratch) {
    let mut idx = 0usize;
    while idx < scratch.stacks.len() {
        let bid = scratch.stacks[idx].body_id;
        let nidx = scratch.stacks[idx].node_index;
        let start = idx;
        while idx < scratch.stacks.len()
            && scratch.stacks[idx].body_id == bid
            && scratch.stacks[idx].node_index == nidx
        {
            idx += 1;
        }
        let vec = scratch.body_nodes.entry(bid).or_default();
        let n_usize = nidx as usize;
        if vec.len() <= n_usize {
            vec.resize(n_usize + 1, EconNodeWork::default());
        }
        let nw = &mut vec[n_usize];
        nw.has_stacks = true;
        nw.stack_start = start as u32;
        nw.stack_end = idx as u32;
    }

    for item in &queue.items {
        let vec = scratch.body_nodes.entry(item.target_node.body_id).or_default();
        let n_usize = item.target_node.node_index as usize;
        if vec.len() <= n_usize {
            vec.resize(n_usize + 1, EconNodeWork::default());
        }
        vec[n_usize].is_build_target = true;
    }
}

fn extract_nodes(world: &mut World, scratch: &mut EconomySolverScratch) {
    let mut cached_bid: Option<AstroNodeId> = None;
    let mut cached_vec: Option<&mut Vec<EconNodeWork>> = None;

    let mut q = world.query::<(Entity, &NodeSpatial, &NodeEnvironment, Option<&NodeSociety>)>();
    for (entity, spatial, env, soc) in q.iter(world) {
        let bid = spatial.id.body_id;
        if cached_bid != Some(bid) {
            cached_bid = Some(bid);
            cached_vec = Some(scratch.body_nodes.entry(bid).or_default());
        }
        let vec = cached_vec.as_deref_mut().expect("cached body vec");
        let n_usize = spatial.id.node_index as usize;
        if vec.len() <= n_usize {
            vec.resize(n_usize + 1, EconNodeWork::default());
        }
        let nw = &mut vec[n_usize];
        nw.entity = entity;
        nw.present = true;
        nw.is_lithic = env.substrate == SurfaceDomain::Lithic;
        nw.is_ocean = env.substrate == SurfaceDomain::Hydrospheric;
        nw.fertility = env.biosphere_fertility.clamp(0.0, 1.0);
        nw.area_km2 = spatial.area_km2.max(1.0);
        nw.population = soc.map_or(0, |s| s.cohort.total_headcount());
    }

    scratch.body_ids.extend(scratch.body_nodes.keys().copied());
    scratch.body_ids.sort_unstable();
}

fn sync_body_topology_caches(world: &mut World, scratch: &mut EconomySolverScratch) {
    let mut any_stale = false;
    for &bid in &scratch.body_ids {
        let node_len = scratch.body_nodes[&bid].len();
        let fresh = scratch
            .topology
            .get(&bid)
            .is_some_and(|t| t.node_count == node_len);
        if !fresh {
            any_stale = true;
            let topo = scratch.topology.entry(bid).or_default();
            topo.node_count = node_len;
            topo.is_ocean.clear();
            topo.is_ocean.extend(
                scratch.body_nodes[&bid]
                    .iter()
                    .map(|n| u8::from(n.is_ocean)),
            );
            topo.is_coastal.clear();
            topo.is_coastal.extend_from_slice(&topo.is_ocean);
            topo.neighbor_offsets.clear();
            topo.neighbor_targets.clear();
        }
    }
    if !any_stale {
        return;
    }

    let mut adj: Vec<(AstroNodeId, Vec<SmallVec<[u32; 8]>>)> = scratch
        .body_ids
        .iter()
        .map(|&bid| (bid, vec![SmallVec::new(); scratch.body_nodes[&bid].len()]))
        .collect();

    let mut q = world.query::<&NodeSpatial>();
    for spatial in q.iter(world) {
        let bid = spatial.id.body_id;
        let idx = spatial.id.node_index as usize;
        let Ok(pos) = adj.binary_search_by_key(&bid, |e| e.0) else {
            continue;
        };
        let lists = &mut adj[pos].1;
        let lists_len = lists.len();
        if idx >= lists_len {
            continue;
        }
        let ocean_mask = &scratch.topology[&bid].is_ocean;
        let mut coastal = ocean_mask[idx] != 0;
        let nbrs = &mut lists[idx];
        for &(nid, _) in &spatial.neighbors {
            if nid.body_id == bid && (nid.node_index as usize) < lists_len {
                nbrs.push(nid.node_index);
                if ocean_mask[nid.node_index as usize] != 0 {
                    coastal = true;
                }
            }
        }
        nbrs.sort_unstable();
        nbrs.dedup();
        if coastal {
            scratch.topology.get_mut(&bid).expect("topo").is_coastal[idx] = 1;
        }
    }

    for (bid, lists) in adj {
        let topo = scratch.topology.get_mut(&bid).expect("topo");
        topo.neighbor_offsets.reserve(lists.len() + 1);
        topo.neighbor_offsets.push(0);
        for nbrs in lists {
            topo.neighbor_targets.extend_from_slice(&nbrs);
            topo.neighbor_offsets.push(topo.neighbor_targets.len() as u32);
        }
    }
}

fn apply_topology_and_p0_hints(world: &mut World, scratch: &mut EconomySolverScratch) {
    if let Some(telem) = world.get_resource::<UtilityStepTelemetry>() {
        scratch
            .grid_p0_buf
            .extend(telem.grids.iter().map(|g| g.p0_fulfillment as f32));
        for &bid in &scratch.body_ids {
            let topo = &scratch.topology[&bid];
            let nodes = scratch.body_nodes.get_mut(&bid).expect("body nodes");
            let snaps = telem.body_nodes.get(&bid).map_or(&[][..], Vec::as_slice);
            for (idx, nw) in nodes.iter_mut().enumerate() {
                nw.is_coastal = topo.is_coastal.get(idx).copied().unwrap_or(0) != 0;
                if let Some(snap) = snaps.get(idx)
                    && (snap.grid_id as usize) < scratch.grid_p0_buf.len()
                {
                    nw.p0_power_hint = scratch.grid_p0_buf[snap.grid_id as usize];
                    nw.has_p0_hint = true;
                }
            }
        }
    } else {
        for &bid in &scratch.body_ids {
            let topo = &scratch.topology[&bid];
            let nodes = scratch.body_nodes.get_mut(&bid).expect("body nodes");
            for (idx, nw) in nodes.iter_mut().enumerate() {
                nw.is_coastal = topo.is_coastal.get(idx).copied().unwrap_or(0) != 0;
            }
        }
    }
}

fn collect_active_nodes(scratch: &mut EconomySolverScratch) {
    for &bid in &scratch.body_ids {
        let nodes = &scratch.body_nodes[&bid];
        for (idx, nw) in nodes.iter().enumerate() {
            if !nw.present {
                continue;
            }
            if nw.is_ocean && !nw.has_stacks && !nw.is_build_target && nw.population == 0 {
                continue;
            }
            scratch.active_nodes.push((bid, idx as u32));
        }
    }
}
