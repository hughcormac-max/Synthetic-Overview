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

use crate::logistics::{SurfaceLogisticsGraph, TransportMode};
use crate::logistics_solver::flow::{
    ensure_initialized_potentials, run_pass1_arrivals, run_pass2_desired_flows,
};
use crate::logistics_solver::flow_pass3::run_pass3_normalize_and_commit;
use crate::logistics_solver::scratch::{
    LogisticsSolverScratch, extract_active_world, writeback_world,
};
use crate::neumaier::{NeumaierCommodityGrid, NeumaierSum};
use crate::types::SimError;

pub use astar::{route_corridor_astar, route_corridor_astar_on_graph};
pub use chokepoint::set_chokepoint_status;
pub use types::{
    ChokepointEventSummary, CorridorFlowRecord, FeederFlowRecord, LogisticsSolverConfig,
    LogisticsStepSummary, LogisticsStepTelemetry, ModeTransportSpec, RoutedPath,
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
    let mut telemetry = world
        .remove_resource::<LogisticsStepTelemetry>()
        .unwrap_or_default();

    let result = run_daily_step(world, &mut config, &mut graph, &mut scratch, &mut telemetry);

    world.insert_resource(config);
    if had_graph {
        world.insert_resource(graph);
    }
    world.insert_resource(scratch);
    world.insert_resource(telemetry);
    result
}

fn run_daily_step(
    world: &mut World,
    config: &mut LogisticsSolverConfig,
    graph: &mut SurfaceLogisticsGraph,
    scratch: &mut LogisticsSolverScratch,
    telemetry: &mut LogisticsStepTelemetry,
) -> Result<LogisticsStepSummary, SimError> {
    config.validate()?;
    let day = config.current_day;
    telemetry.day = day;
    telemetry.feeder_flows.clear();
    telemetry.corridor_daily_flows.clear();
    let mut summary = LogisticsStepSummary {
        day,
        ..Default::default()
    };

    scratch.begin_step();
    extract_active_world(world, graph, scratch);
    run_pass1_arrivals(day, config, graph, scratch);
    ensure_initialized_potentials(config, scratch);
    run_pass2_desired_flows(config, graph, scratch, &mut summary);
    run_pass3_normalize_and_commit(day, config, graph, scratch, telemetry);
    scratch.summary_acc.finalize(&mut summary);
    writeback_world(world, config, scratch);

    summary.in_transit_kt = sum_in_transit_kt(graph);
    summary.stalled_kt = sum_stalled_kt(graph);

    config.current_day = config.current_day.saturating_add(1);
    Ok(summary)
}

/// Private Neumaier-compensated per-step mass/fuel summary accumulators for `step_daily_logistics`.
#[derive(Default)]
pub(super) struct LogisticsSummaryAccum {
    pub fuel_burned: NeumaierCommodityGrid,
    pub pipeline_loss: NeumaierCommodityGrid,
    pub arrived_kt: NeumaierSum,
    pub mode_kt: [NeumaierSum; 5],
}

impl LogisticsSummaryAccum {
    pub fn reset(&mut self) {
        self.fuel_burned.reset();
        self.pipeline_loss.reset();
        self.arrived_kt.reset();
        self.mode_kt = [NeumaierSum::new(); 5];
    }

    #[inline]
    pub fn add_dispatch(&mut self, mode: TransportMode, mass_kt: f64) {
        let idx = match mode {
            TransportMode::LocalFeeder => 0,
            TransportMode::Rail => 1,
            TransportMode::Pipeline => 2,
            TransportMode::Maritime => 3,
            TransportMode::AirCargo => 4,
        };
        self.mode_kt[idx].add(mass_kt);
    }

    pub fn finalize(&self, summary: &mut LogisticsStepSummary) {
        summary.total_fuel_burned_kt =
            self.fuel_burned.finalize(&mut summary.fuel_burned_by_commodity_kt);
        summary.total_pipeline_loss_kt =
            self.pipeline_loss.finalize(&mut summary.pipeline_loss_by_commodity_kt);
        summary.arrived_kt = self.arrived_kt.total();
        let modes = [
            self.mode_kt[0].total(),
            self.mode_kt[1].total(),
            self.mode_kt[2].total(),
            self.mode_kt[3].total(),
            self.mode_kt[4].total(),
        ];
        summary.local_feeder_kt = modes[0];
        summary.rail_kt = modes[1];
        summary.pipeline_kt = modes[2];
        summary.maritime_kt = modes[3];
        summary.air_cargo_kt = modes[4];
        let mut dispatched = NeumaierSum::new();
        for m in modes {
            dispatched.add(m);
        }
        summary.dispatched_kt = dispatched.total();
    }
}

fn sum_in_transit_kt(graph: &SurfaceLogisticsGraph) -> f64 {
    let mut acc = NeumaierSum::new();
    for corridor in &graph.corridors {
        for (_, batch) in &corridor.in_transit {
            acc.add(batch.mass_kt);
        }
    }
    acc.total()
}

fn sum_stalled_kt(graph: &SurfaceLogisticsGraph) -> f64 {
    let mut acc = NeumaierSum::new();
    for entry in graph.stalled_cargo.values() {
        for batch in &entry.batches {
            acc.add(batch.mass_kt);
        }
    }
    acc.total()
}
