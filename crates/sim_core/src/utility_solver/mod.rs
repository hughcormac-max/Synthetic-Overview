//! Deterministic 2-step hourly (`dt = 3,600 s`) utility solver:
//! Pass 1 (Conserved Regional Power Grids) -> Pass 2 (Zero-Storage 3-Layer Compute).

mod compute;
mod compute_match;
mod compute_private;
mod compute_public;
mod dsu;
mod power;
mod power_dispatch;
mod power_eval;
mod power_flow;
mod power_grid;
mod scratch;
pub mod solar;
mod types;
mod world_sync;
mod world_sync_stacks;
mod writeback;

use std::collections::{HashMap, HashSet};

use bevy_ecs::prelude::World;

use crate::clock::SimClock;
use crate::resources::{CommodityId, CommodityTier, ResourceCategory};
use crate::types::SimError;
use crate::utility::{
    DiurnalCurveSpec, PowerSourceKind, UtilityFuelSpec, UtilityNetworkGraph, UtilitySolverConfig,
    UtilityStepSummary, UtilityStepTelemetry,
};
use crate::utility_solver::compute::solve_compute_pass;
use crate::utility_solver::power::solve_power_pass;
use crate::utility_solver::scratch::UtilitySolverScratch;
use crate::utility_solver::world_sync::{extract_bodies_and_solar, extract_surface_nodes};
use crate::utility_solver::world_sync_stacks::extract_stacks_and_fuel;
use crate::utility_solver::writeback::writeback_world_and_telemetry;

pub use solar::{
    AU_KM, body_orientation, compute_eclipse_factor, compute_local_solar_hour,
    compute_solar_irradiance,
};

impl Default for UtilitySolverConfig {
    fn default() -> Self {
        Self {
            solar_constant_w_m2: 1_361.0,
            diurnal_urban_curve: DiurnalCurveSpec::default(),
            compute_idle_power_fraction: 0.30,
            power_line_loss_per_1000km: 0.035,
            fuel_specs: default_fuel_specs(),
            presets: HashMap::new(),
            provider_contracts: HashMap::new(),
            public_web_firewalls: HashSet::new(),
            has_ambient_oxidizer: HashMap::new(),
        }
    }
}

fn default_fuel_specs() -> Vec<UtilityFuelSpec> {
    vec![
        UtilityFuelSpec {
            source: PowerSourceKind::Coal,
            fuel_commodity: Some(CommodityId::new(ResourceCategory::Fuel, CommodityTier::T1)),
            gwh_e_per_kt: 2.3,
            thermal_efficiency: 0.35,
            requires_oxidizer: true,
        },
        UtilityFuelSpec {
            source: PowerSourceKind::OilPeaker,
            fuel_commodity: Some(CommodityId::new(ResourceCategory::Fuel, CommodityTier::T2)),
            gwh_e_per_kt: 4.8,
            thermal_efficiency: 0.40,
            requires_oxidizer: true,
        },
        UtilityFuelSpec {
            source: PowerSourceKind::GasCcgt,
            fuel_commodity: Some(CommodityId::new(ResourceCategory::Volatiles, CommodityTier::T2)),
            gwh_e_per_kt: 8.0,
            thermal_efficiency: 0.58,
            requires_oxidizer: true,
        },
        UtilityFuelSpec {
            source: PowerSourceKind::NuclearFission,
            fuel_commodity: Some(CommodityId::new(ResourceCategory::Fuel, CommodityTier::T4)),
            gwh_e_per_kt: 400_000.0,
            thermal_efficiency: 0.33,
            requires_oxidizer: false,
        },
    ]
}

/// Advances all bodies through one deterministic hourly (`dt = 3,600 s`) Stage 0
/// `Power -> Compute` solve, updating `AssetStack`, `NodeEconomy` fuel stockpiles,
/// `NodeInfrastructure`, and `UtilityStepTelemetry` in place.
pub fn step_hourly_utilities(world: &mut World) -> Result<UtilityStepSummary, SimError> {
    let sim_time_sec = world.get_resource::<SimClock>().map_or(0.0, |c| c.sim_time_sec);
    let had_config = world.contains_resource::<UtilitySolverConfig>();
    let config = world.remove_resource::<UtilitySolverConfig>().unwrap_or_default();
    let had_graph = world.contains_resource::<UtilityNetworkGraph>();
    let mut graph = world.remove_resource::<UtilityNetworkGraph>().unwrap_or_default();
    let mut telemetry = world.remove_resource::<UtilityStepTelemetry>().unwrap_or_default();
    let mut scratch = world.remove_resource::<UtilitySolverScratch>().unwrap_or_default();

    let result = run_hourly_solve(
        world, sim_time_sec, &config, &mut graph, &mut telemetry, &mut scratch,
    );

    if had_config {
        world.insert_resource(config);
    }
    if had_graph {
        world.insert_resource(graph);
    }
    world.insert_resource(telemetry);
    world.insert_resource(scratch);
    result
}

fn run_hourly_solve(
    world: &mut World,
    sim_time_sec: f64,
    config: &UtilitySolverConfig,
    graph: &mut UtilityNetworkGraph,
    telemetry: &mut UtilityStepTelemetry,
    scratch: &mut UtilitySolverScratch,
) -> Result<UtilityStepSummary, SimError> {
    scratch.begin_step(config);
    if !graph.power_corridors.is_sorted_by_key(|e| e.id) {
        graph.power_corridors.sort_by_key(|e| e.id);
    }
    if !graph.comms_corridors.is_sorted_by_key(|e| e.id) {
        graph.comms_corridors.sort_by_key(|e| e.id);
    }

    let (mut body_ids, solar_frames) = extract_bodies_and_solar(world, scratch);
    extract_stacks_and_fuel(world, scratch);
    extract_surface_nodes(world, config, &solar_frames, scratch);
    for &bid in scratch.body_nodes.keys() {
        if !body_ids.contains(&bid) {
            body_ids.push(bid);
        }
    }
    body_ids.sort_unstable();

    let power_out = solve_power_pass(
        &body_ids,
        config,
        &graph.power_corridors,
        scratch,
        &mut telemetry.grids,
        &mut telemetry.power_corridor_flows,
    )?;
    let _ = power_out.fuel_burned_kt;
    let compute_telem = solve_compute_pass(&body_ids, config, &graph.comms_corridors, scratch)?;
    let realized_fuel_burned_kt =
        writeback_world_and_telemetry(world, config, &body_ids, scratch, telemetry);

    let weighted_power_fulfillment = if power_out.total_demand_gw > 0.0 {
        (power_out.total_served_gw / power_out.total_demand_gw).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let p0_power_fulfillment = if power_out.total_p0_demand_gw > 0.0 {
        (power_out.total_p0_served_gw / power_out.total_p0_demand_gw).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let summary = UtilityStepSummary {
        sim_time_sec,
        grid_count: telemetry.grids.len() as u32,
        max_power_residual_gw: power_out.max_residual_gw,
        weighted_power_fulfillment,
        p0_power_fulfillment,
        compute: compute_telem,
        fuel_burned_kt_this_hour: realized_fuel_burned_kt,
    };
    telemetry.summary = summary;
    Ok(summary)
}
