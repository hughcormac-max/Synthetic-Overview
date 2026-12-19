//! Deterministic two-layer single-body surface logistics solver:
//! event-driven A* corridor routing, maritime chokepoint rerouting & sparse `StalledCargo`,
//! and daily 3-pass demand-gradient flow allocation with strict mass conservation.

mod astar;
mod chokepoint;
mod chokepoint_effects;
mod flow;
mod flow_pass3;
mod graph_extract;
mod scratch;
mod types;

use bevy_ecs::prelude::World;

use crate::logistics::SurfaceLogisticsGraph;
use crate::logistics_solver::flow::{
    ensure_initialized_potentials, run_pass1_arrivals, run_pass2_desired_flows,
};
use crate::logistics_solver::flow_pass3::run_pass3_normalize_and_commit;
use crate::logistics_solver::scratch::{
    LogisticsSolverScratch, extract_active_world, writeback_world,
};
use crate::types::SimError;

pub use astar::{route_corridor_astar, route_corridor_astar_on_graph};
pub use chokepoint::set_chokepoint_status;
pub use types::{
    ChokepointEventSummary, LogisticsSolverConfig, LogisticsStepSummary, ModeTransportSpec,
    RoutedPath,
};

/// Rebuilds the sparse reverse-lookup `node_to_routes` index deterministically from all corridors.
pub fn rebuild_node_to_routes(graph: &mut SurfaceLogisticsGraph) {
    graph.node_to_routes.clear();
    let mut order: Vec<usize> = (0..graph.corridors.len()).collect();
    order.sort_unstable_by_key(|&idx| graph.corridors[idx].id);

    for idx in order {
        let corridor = &graph.corridors[idx];
        let cid = corridor.id;
        for &node_id in &corridor.path {
            let entry = graph.node_to_routes.entry(node_id).or_default();
            if entry.last().copied() != Some(cid) && !entry.contains(&cid) {
                entry.push(cid);
            }
        }
    }
    for list in graph.node_to_routes.values_mut() {
        list.sort_unstable();
        list.dedup();
    }
}

/// Advances all bodies through one deterministic daily two-layer surface logistics step:
/// Pass 1 (Arrivals) -> Pass 2 (Dual-potential desired flows) -> Pass 3 (Pro-rata commit).
///
/// Never runs A* pathfinding during the daily tick; advances `config.current_day` by `1`.
pub fn step_daily_logistics(world: &mut World) -> Result<LogisticsStepSummary, SimError> {
    let mut config = world
        .remove_resource::<LogisticsSolverConfig>()
        .unwrap_or_default();
    let had_graph = world.contains_resource::<SurfaceLogisticsGraph>();
    let mut graph = world
        .remove_resource::<SurfaceLogisticsGraph>()
        .unwrap_or_default();
    let mut scratch = world
        .remove_resource::<LogisticsSolverScratch>()
        .unwrap_or_default();

    let result = run_daily_step(world, &mut config, &mut graph, &mut scratch);

    world.insert_resource(config);
    if had_graph {
        world.insert_resource(graph);
    }
    world.insert_resource(scratch);
    result
}

fn run_daily_step(
    world: &mut World,
    config: &mut LogisticsSolverConfig,
    graph: &mut SurfaceLogisticsGraph,
    scratch: &mut LogisticsSolverScratch,
) -> Result<LogisticsStepSummary, SimError> {
    config.validate()?;
    let day = config.current_day;
    let mut summary = LogisticsStepSummary {
        day,
        ..Default::default()
    };

    scratch.begin_step();
    extract_active_world(world, graph, scratch);
    run_pass1_arrivals(day, config, graph, scratch, &mut summary);
    ensure_initialized_potentials(config, scratch);
    run_pass2_desired_flows(config, graph, scratch, &mut summary);
    run_pass3_normalize_and_commit(day, config, graph, scratch, &mut summary);
    writeback_world(world, config, scratch);

    summary.in_transit_kt = graph
        .corridors
        .iter()
        .flat_map(|c| c.in_transit.iter())
        .map(|(_, b)| b.mass_kt)
        .sum();
    summary.stalled_kt = graph
        .stalled_cargo
        .values()
        .flat_map(|e| e.batches.iter())
        .map(|b| b.mass_kt)
        .sum();

    config.current_day = config.current_day.saturating_add(1);
    Ok(summary)
}
