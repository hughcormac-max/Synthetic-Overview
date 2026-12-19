//! Stalling/resuming cargo batches, `ScalarFleetPool` lock/unlock accounting,
//! and destination `incoming_in_transit_kt` synchronization for chokepoint transitions.

use std::collections::{HashMap, HashSet};

use bevy_ecs::prelude::World;

use crate::assets::ScalarFleetPool;
use crate::logistics::{
    StalledCargoEntry, StalledCargoKey, SurfaceLogisticsGraph, TransportCorridor,
};
use crate::logistics_solver::graph_extract::ordered_pair;
use crate::logistics_solver::types::{ChokepointEventSummary, LogisticsSolverConfig, RoutedPath};
use crate::resources::{CommodityId, evaluate_potential_curve};
use crate::types::{FleetPoolId, SurfaceNodeId};
use crate::world::{NodeEconomy, NodeSpatial};

pub(super) struct SideEffects {
    pub fleet_locks: HashMap<FleetPoolId, Vec<f64>>,
    pub fleet_unlocks: HashMap<FleetPoolId, Vec<f64>>,
    pub incoming_deltas: HashMap<(SurfaceNodeId, CommodityId), f64>,
}

impl SideEffects {
    pub(super) fn new() -> Self {
        Self {
            fleet_locks: HashMap::new(),
            fleet_unlocks: HashMap::new(),
            incoming_deltas: HashMap::new(),
        }
    }
}

pub(super) fn apply_corridor_reroute(
    corridor: &mut TransportCorridor,
    routed: RoutedPath,
    current_day: u64,
) {
    let delta_days = i64::from(routed.delay_days) - i64::from(corridor.delay_days);
    let min_day = current_day.saturating_add(1).cast_signed();
    corridor.path = routed.path;
    corridor.distance_km = routed.distance_km;
    corridor.delay_days = routed.delay_days;
    corridor.chokepoints_crossed = routed.chokepoints_crossed;
    corridor.transit_orgs = routed.transit_orgs;

    for (arrival_day, _) in &mut corridor.in_transit {
        let shifted = (*arrival_day).cast_signed().saturating_add(delta_days).max(min_day);
        *arrival_day = shifted.cast_unsigned();
    }
    corridor.in_transit.make_contiguous().sort_by_key(|(day, _)| *day);
}

pub(super) fn stall_corridor_cargo(
    corridor: &mut TransportCorridor,
    stalled_map: &mut HashMap<StalledCargoKey, StalledCargoEntry>,
    blocked_edges: &HashSet<(u32, u32)>,
    current_day: u64,
    summary: &mut ChokepointEventSummary,
    effects: &mut SideEffects,
) {
    if corridor.in_transit.is_empty() {
        return;
    }
    let last_unblocked_node = corridor
        .path
        .windows(2)
        .find(|w| blocked_edges.contains(&ordered_pair(w[0].node_index, w[1].node_index)))
        .map_or(corridor.origin, |w| w[0]);

    let key = StalledCargoKey {
        last_unblocked_node,
        corridor_id: corridor.id,
    };
    let entry = stalled_map.entry(key).or_insert_with(|| StalledCargoEntry {
        batches: Vec::new(),
        stalled_since_day: current_day,
    });

    while let Some((_, mut batch)) = corridor.in_transit.pop_front() {
        if let Some(pool_id) = batch.fleet_pool_id {
            if batch.locked_fleet_kt_km_day <= 0.0 {
                batch.locked_fleet_kt_km_day =
                    batch.mass_kt * corridor.distance_km / f64::from(corridor.delay_days.max(1));
            }
            effects
                .fleet_locks
                .entry(pool_id)
                .or_default()
                .push(batch.locked_fleet_kt_km_day);
        }
        *effects
            .incoming_deltas
            .entry((corridor.destination, batch.commodity))
            .or_insert(0.0) -= batch.mass_kt;
        summary.batches_stalled += 1;
        summary.stalled_mass_kt += batch.mass_kt;
        entry.batches.push(batch);
    }
}

pub(super) fn resume_stalled_cargo(
    corridor: &mut TransportCorridor,
    stalled_map: &mut HashMap<StalledCargoKey, StalledCargoEntry>,
    current_day: u64,
    summary: &mut ChokepointEventSummary,
    effects: &mut SideEffects,
) {
    let mut keys: Vec<StalledCargoKey> = stalled_map
        .keys()
        .copied()
        .filter(|k| k.corridor_id == corridor.id)
        .collect();
    keys.sort_unstable();

    let arrival_day = current_day.saturating_add(u64::from(corridor.delay_days));
    for key in keys {
        let Some(entry) = stalled_map.remove(&key) else {
            continue;
        };
        for batch in entry.batches.iter().rev() {
            if let Some(pool_id) = batch.fleet_pool_id {
                effects
                    .fleet_unlocks
                    .entry(pool_id)
                    .or_default()
                    .push(batch.locked_fleet_kt_km_day);
            }
        }
        for batch in entry.batches {
            *effects
                .incoming_deltas
                .entry((corridor.destination, batch.commodity))
                .or_insert(0.0) += batch.mass_kt;
            summary.batches_resumed += 1;
            summary.resumed_mass_kt += batch.mass_kt;
            corridor.in_transit.push_back((arrival_day, batch));
        }
    }
    corridor.in_transit.make_contiguous().sort_by_key(|(day, _)| *day);
}

pub(super) fn apply_fleet_pool_effects(
    world: &mut World,
    graph: &SurfaceLogisticsGraph,
    effects: &SideEffects,
) {
    if effects.fleet_locks.is_empty() && effects.fleet_unlocks.is_empty() {
        return;
    }
    let mut still_locked: HashSet<FleetPoolId> = HashSet::new();
    for entry in graph.stalled_cargo.values() {
        for batch in &entry.batches {
            if let Some(pid) = batch.fleet_pool_id {
                still_locked.insert(pid);
            }
        }
    }
    let mut q = world.query::<&mut ScalarFleetPool>();
    for mut pool in q.iter_mut(world) {
        if let Some(locks) = effects.fleet_locks.get(&pool.id) {
            for &amount in locks {
                pool.locked_by_stalled_kt_km_day += amount;
            }
        }
        if let Some(unlocks) = effects.fleet_unlocks.get(&pool.id) {
            for &amount in unlocks {
                pool.locked_by_stalled_kt_km_day = (pool.locked_by_stalled_kt_km_day - amount).max(0.0);
            }
            if !still_locked.contains(&pool.id) && pool.locked_by_stalled_kt_km_day < 1.0e-12 {
                pool.locked_by_stalled_kt_km_day = 0.0;
            }
        }
    }
}

pub(super) fn apply_incoming_deltas(
    world: &mut World,
    config: &LogisticsSolverConfig,
    deltas: &HashMap<(SurfaceNodeId, CommodityId), f64>,
) {
    if deltas.is_empty() {
        return;
    }
    let mut per_node: HashMap<SurfaceNodeId, Vec<(CommodityId, f64)>> = HashMap::new();
    for (&(node_id, cid), &delta) in deltas {
        if delta != 0.0 {
            per_node.entry(node_id).or_default().push((cid, delta));
        }
    }
    let mut q = world.query::<(&NodeSpatial, &mut NodeEconomy)>();
    for (spatial, mut econ) in q.iter_mut(world) {
        let Some(updates) = per_node.get(&spatial.id) else {
            continue;
        };
        for &(cid, delta) in updates {
            let cell = econ.stockpiles.get_mut(cid);
            let next_val = (cell.incoming_in_transit_kt + delta).max(0.0);
            cell.incoming_in_transit_kt = if next_val < 1.0e-12 { 0.0 } else { next_val };
            if cell.max_cap_kt > 0.0 {
                let params = config.potential_params(cid);
                let pipe_stock = (cell.current_kt + cell.incoming_in_transit_kt).min(cell.max_cap_kt);
                if let Ok(pot) = evaluate_potential_curve(
                    pipe_stock,
                    cell.max_cap_kt,
                    cell.target_buffer_kt,
                    params,
                ) {
                    cell.potential_pipeline = pot;
                }
            }
        }
    }
}
