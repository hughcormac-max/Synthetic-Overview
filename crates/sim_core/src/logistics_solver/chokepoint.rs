//! Event-driven maritime chokepoint status transitions: A* detour rerouting,
//! sparse `StalledCargo` creation, proportional `ScalarFleetPool` locking, and reopen resume.

use std::collections::{BTreeSet, HashSet};

use bevy_ecs::prelude::World;

use crate::logistics::{
    ChokepointInstance, ChokepointStatus, SurfaceLogisticsGraph, TransportMode,
};
use crate::logistics_solver::astar::route_corridor_astar_on_graph;
use crate::logistics_solver::chokepoint_effects::{
    SideEffects, apply_corridor_reroute, apply_fleet_pool_effects, apply_incoming_deltas,
    resume_stalled_cargo, stall_corridor_cargo,
};
use crate::logistics_solver::graph_extract::{
    ExtractedBodyGraph, extract_body_graph, is_chokepoint_blocked, ordered_pair,
};
use crate::logistics_solver::rebuild_node_to_routes;
use crate::logistics_solver::types::{ChokepointEventSummary, LogisticsSolverConfig};
use crate::types::{AstroNodeId, ChokepointId, CorridorId, SimError, SurfaceNodeId};

/// Updates a maritime chokepoint's operational status, deterministically rerouting or
/// stalling/resuming affected corridors and updating `ScalarFleetPool` locks.
pub fn set_chokepoint_status(
    world: &mut World,
    chokepoint_id: ChokepointId,
    new_status: ChokepointStatus,
    current_day: u64,
) -> Result<ChokepointEventSummary, SimError> {
    let config = world
        .get_resource::<LogisticsSolverConfig>()
        .cloned()
        .unwrap_or_default();
    let Some(mut graph) = world.remove_resource::<SurfaceLogisticsGraph>() else {
        return Err(SimError::ChokepointResolutionFailed(format!(
            "missing SurfaceLogisticsGraph for ChokepointId({})",
            chokepoint_id.0
        )));
    };

    let result = apply_chokepoint_transition(
        world,
        &config,
        &mut graph,
        chokepoint_id,
        new_status,
        current_day,
    );
    world.insert_resource(graph);
    result
}

fn apply_chokepoint_transition(
    world: &mut World,
    config: &LogisticsSolverConfig,
    graph: &mut SurfaceLogisticsGraph,
    chokepoint_id: ChokepointId,
    new_status: ChokepointStatus,
    current_day: u64,
) -> Result<ChokepointEventSummary, SimError> {
    let Some(cp_pos) = graph.chokepoints.iter().position(|c| c.id == chokepoint_id) else {
        return Err(SimError::ChokepointResolutionFailed(format!(
            "unknown ChokepointId({})",
            chokepoint_id.0
        )));
    };

    let old_status = graph.chokepoints[cp_pos].status;
    let cp_body_id = graph.chokepoints[cp_pos].resolved_edge.0.body_id;
    graph.chokepoints[cp_pos].status = new_status;

    let mut summary = ChokepointEventSummary {
        chokepoint_id,
        new_status,
        ..Default::default()
    };

    let Some(body_graph) = extract_body_graph(world, cp_body_id) else {
        rebuild_node_to_routes(graph);
        return Ok(summary);
    };

    let mut effects = SideEffects::new();
    let dirty_routes = if is_chokepoint_blocked(new_status) {
        handle_chokepoint_blocked(
            graph, &body_graph, config, cp_pos, old_status, current_day, &mut summary, &mut effects,
        )
    } else {
        handle_chokepoint_reopened(
            graph, &body_graph, config, chokepoint_id, old_status, current_day, &mut summary, &mut effects,
        )
    };

    apply_fleet_pool_effects(world, graph, &effects);
    apply_incoming_deltas(world, config, &effects.incoming_deltas);
    if dirty_routes {
        rebuild_node_to_routes(graph);
    }
    Ok(summary)
}

#[allow(clippy::too_many_arguments)]
fn handle_chokepoint_blocked(
    graph: &mut SurfaceLogisticsGraph,
    body_graph: &ExtractedBodyGraph,
    config: &LogisticsSolverConfig,
    cp_pos: usize,
    old_status: ChokepointStatus,
    current_day: u64,
    summary: &mut ChokepointEventSummary,
    effects: &mut SideEffects,
) -> bool {
    let cp = &graph.chokepoints[cp_pos];
    let cp_id = cp.id;
    let affected_ids = collect_affected_corridor_ids(graph, cp);
    if affected_ids.is_empty() {
        return false;
    }

    let all_blocked_edges = collect_all_blocked_edges(&graph.chokepoints, body_graph.body_id);
    let cp_snapshot = body_chokepoints(&graph.chokepoints, body_graph.body_id);
    let mut dirty = false;

    for cid in affected_ids {
        let Some(c_idx) = graph.corridors.iter().position(|c| c.id == cid) else {
            continue;
        };
        let c = &graph.corridors[c_idx];
        if c.mode != TransportMode::Maritime
            || c.origin.body_id != body_graph.body_id
            || c.destination.body_id != body_graph.body_id
        {
            continue;
        }
        let speed = config.mode_spec(c.mode).speed_km_day;
        let reroute = route_corridor_astar_on_graph(
            body_graph.body_id,
            &body_graph.unit_positions,
            &body_graph.substrates,
            &body_graph.neighbors,
            &body_graph.sovereigns,
            &cp_snapshot,
            body_graph.radius_km,
            TransportMode::Maritime,
            c.origin.node_index,
            c.destination.node_index,
            speed,
        );

        if let Some(routed) = reroute {
            apply_corridor_reroute(&mut graph.corridors[c_idx], routed, current_day);
            summary.corridors_rerouted += 1;
            dirty = true;
        } else {
            let already_stalled = is_chokepoint_blocked(old_status)
                && graph.corridors[c_idx].in_transit.is_empty()
                && graph.corridors[c_idx].chokepoints_crossed.contains(&cp_id);
            if !already_stalled {
                stall_corridor_cargo(
                    &mut graph.corridors[c_idx],
                    &mut graph.stalled_cargo,
                    &all_blocked_edges,
                    current_day,
                    summary,
                    effects,
                );
                summary.corridors_stalled += 1;
            }
        }
    }
    dirty
}

#[allow(clippy::too_many_arguments)]
fn handle_chokepoint_reopened(
    graph: &mut SurfaceLogisticsGraph,
    body_graph: &ExtractedBodyGraph,
    config: &LogisticsSolverConfig,
    chokepoint_id: ChokepointId,
    old_status: ChokepointStatus,
    current_day: u64,
    summary: &mut ChokepointEventSummary,
    effects: &mut SideEffects,
) -> bool {
    let cp_snapshot = body_chokepoints(&graph.chokepoints, body_graph.body_id);
    let mut stalled_ids: BTreeSet<CorridorId> = graph
        .stalled_cargo
        .keys()
        .map(|k| k.corridor_id)
        .collect();
    if is_chokepoint_blocked(old_status) {
        for c in &graph.corridors {
            if c.mode == TransportMode::Maritime
                && c.origin.body_id == body_graph.body_id
                && c.chokepoints_crossed.contains(&chokepoint_id)
            {
                stalled_ids.insert(c.id);
            }
        }
    }

    let mut dirty = false;
    let mut resumed_set = HashSet::new();
    for cid in &stalled_ids {
        let Some(c_idx) = graph.corridors.iter().position(|c| c.id == *cid) else {
            continue;
        };
        let (origin, dest, mode) = (
            graph.corridors[c_idx].origin,
            graph.corridors[c_idx].destination,
            graph.corridors[c_idx].mode,
        );
        if origin.body_id != body_graph.body_id || dest.body_id != body_graph.body_id {
            continue;
        }
        let speed = config.mode_spec(mode).speed_km_day;
        let Some(routed) = route_corridor_astar_on_graph(
            body_graph.body_id,
            &body_graph.unit_positions,
            &body_graph.substrates,
            &body_graph.neighbors,
            &body_graph.sovereigns,
            &cp_snapshot,
            body_graph.radius_km,
            mode,
            origin.node_index,
            dest.node_index,
            speed,
        ) else {
            continue;
        };
        apply_corridor_reroute(&mut graph.corridors[c_idx], routed, current_day);
        resume_stalled_cargo(
            &mut graph.corridors[c_idx],
            &mut graph.stalled_cargo,
            current_day,
            summary,
            effects,
        );
        summary.corridors_resumed += 1;
        resumed_set.insert(*cid);
        dirty = true;
    }

    if is_chokepoint_blocked(old_status) {
        dirty |= shorten_rerouted_corridors(
            graph, body_graph, config, &cp_snapshot, &resumed_set, current_day, summary,
        );
    }
    dirty
}

fn shorten_rerouted_corridors(
    graph: &mut SurfaceLogisticsGraph,
    body_graph: &ExtractedBodyGraph,
    config: &LogisticsSolverConfig,
    cp_snapshot: &[ChokepointInstance],
    resumed_set: &HashSet<CorridorId>,
    current_day: u64,
    summary: &mut ChokepointEventSummary,
) -> bool {
    let mut other_ids: Vec<CorridorId> = graph
        .corridors
        .iter()
        .filter(|c| {
            c.mode == TransportMode::Maritime
                && c.origin.body_id == body_graph.body_id
                && !resumed_set.contains(&c.id)
        })
        .map(|c| c.id)
        .collect();
    other_ids.sort_unstable();

    let mut dirty = false;
    let speed = config.mode_spec(TransportMode::Maritime).speed_km_day;
    for cid in other_ids {
        let Some(c_idx) = graph.corridors.iter().position(|c| c.id == cid) else {
            continue;
        };
        let (origin, dest, cur_dist) = (
            graph.corridors[c_idx].origin,
            graph.corridors[c_idx].destination,
            graph.corridors[c_idx].distance_km,
        );
        if let Some(routed) = route_corridor_astar_on_graph(
            body_graph.body_id,
            &body_graph.unit_positions,
            &body_graph.substrates,
            &body_graph.neighbors,
            &body_graph.sovereigns,
            cp_snapshot,
            body_graph.radius_km,
            TransportMode::Maritime,
            origin.node_index,
            dest.node_index,
            speed,
        ) && routed.distance_km + 1.0e-6 < cur_dist
        {
            apply_corridor_reroute(&mut graph.corridors[c_idx], routed, current_day);
            summary.corridors_rerouted += 1;
            dirty = true;
        }
    }
    dirty
}

fn body_chokepoints(chokepoints: &[ChokepointInstance], body_id: AstroNodeId) -> Vec<ChokepointInstance> {
    chokepoints
        .iter()
        .filter(|c| c.resolved_edge.0.body_id == body_id)
        .cloned()
        .collect()
}

fn collect_affected_corridor_ids(
    graph: &SurfaceLogisticsGraph,
    cp: &ChokepointInstance,
) -> Vec<CorridorId> {
    let mut cp_edges = HashSet::new();
    cp_edges.insert(ordered_pair(cp.resolved_edge.0.node_index, cp.resolved_edge.1.node_index));
    let mut cp_nodes = vec![cp.resolved_edge.0, cp.resolved_edge.1];
    for &(u, v) in &cp.gated_edges {
        cp_edges.insert(ordered_pair(u.node_index, v.node_index));
        cp_nodes.push(u);
        cp_nodes.push(v);
    }

    let mut candidates = BTreeSet::new();
    for node_id in cp_nodes {
        if let Some(ids) = graph.node_to_routes.get(&node_id) {
            candidates.extend(ids.iter().copied());
        }
    }
    for corridor in &graph.corridors {
        if corridor.chokepoints_crossed.contains(&cp.id) {
            candidates.insert(corridor.id);
        }
    }

    candidates
        .into_iter()
        .filter(|&cid| {
            graph.corridors.iter().find(|c| c.id == cid).is_some_and(|c| {
                c.chokepoints_crossed.contains(&cp.id) || path_uses_any_edge(&c.path, &cp_edges)
            })
        })
        .collect()
}

fn collect_all_blocked_edges(
    chokepoints: &[ChokepointInstance],
    body_id: AstroNodeId,
) -> HashSet<(u32, u32)> {
    let mut set = HashSet::new();
    for cp in chokepoints {
        if cp.resolved_edge.0.body_id == body_id && is_chokepoint_blocked(cp.status) {
            set.insert(ordered_pair(cp.resolved_edge.0.node_index, cp.resolved_edge.1.node_index));
            for &(u, v) in &cp.gated_edges {
                if u.body_id == body_id && v.body_id == body_id {
                    set.insert(ordered_pair(u.node_index, v.node_index));
                }
            }
        }
    }
    set
}

fn path_uses_any_edge(path: &[SurfaceNodeId], edges: &HashSet<(u32, u32)>) -> bool {
    path.windows(2)
        .any(|w| edges.contains(&ordered_pair(w[0].node_index, w[1].node_index)))
}
