//! Deterministic headless soak runner driving `micro-earth` and `earth-32k` fixtures.

use std::path::Path;
use std::time::Instant;

use bevy_ecs::prelude::World;
use sim_core::{
    NodeSociety, SimClock, SliceGate, SoakAcceptanceBounds, SoakReport, SoakStepMetrics,
    SurfaceLogisticsGraph, TrialStage, compute_world_state_hash, step_ephemeris,
};
use sim_data::{
    BalanceCatalog, EARTH_ID, EarthSeed, build_micro_earth_fixture, first_pass_solar_system,
    hydrate_micro_earth_world, resolve_chokepoints,
};

use crate::checks::evaluate_world_checks;

/// Fixture dataset selector for `sim_soak`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixtureKind {
    MicroEarth,
    Earth32k,
}

/// Runtime options passed from the `sim_soak` CLI into `run_soak`.
#[derive(Debug, Clone)]
pub struct SoakConfig<'a> {
    pub fixture: FixtureKind,
    pub stage: TrialStage,
    pub balance_override: Option<&'a Path>,
    pub days: u32,
    pub slice_gate: SliceGate,
    pub determinism_check: bool,
}

/// Executes a deterministic headless soak run and optional independent replay hash audit.
pub fn run_soak(config: &SoakConfig<'_>) -> Result<SoakReport, String> {
    let start = Instant::now();
    let catalog = load_catalog(config.balance_override, config.stage)?;
    let bounds = SoakAcceptanceBounds::default();

    let (mut world, mut metrics) = run_single_pass(config, &catalog)?;
    let final_state_hash = compute_world_state_hash(&mut world);
    let replay_state_hash = if config.determinism_check {
        let (mut replay_world, _) = run_single_pass(config, &catalog)?;
        Some(compute_world_state_hash(&mut replay_world))
    } else {
        None
    };

    let checks = evaluate_world_checks(
        &mut world,
        &catalog,
        config.slice_gate,
        &bounds,
        replay_state_hash,
        final_state_hash,
        config.fixture == FixtureKind::MicroEarth,
    );
    if let Some(last) = metrics.last_mut() {
        last.state_hash = final_state_hash;
    }

    Ok(SoakReport {
        fixture_name: match config.fixture {
            FixtureKind::MicroEarth => "micro-earth".to_string(),
            FixtureKind::Earth32k => "earth-32k".to_string(),
        },
        profile_name: format!("{:?}", config.stage),
        slice_gate: config.slice_gate,
        days_run: config.days,
        elapsed_ms: start.elapsed().as_secs_f64() * 1_000.0,
        final_state_hash,
        replay_state_hash,
        checks,
        daily_metrics: metrics,
    })
}

fn load_catalog(override_dir: Option<&Path>, stage: TrialStage) -> Result<BalanceCatalog, String> {
    match override_dir {
        Some(dir) => BalanceCatalog::load_from_dir(dir, stage),
        None => BalanceCatalog::load_embedded(stage),
    }
    .map_err(|e| format!("failed to load balance catalog: {e}"))
}

fn run_single_pass(
    config: &SoakConfig<'_>,
    catalog: &BalanceCatalog,
) -> Result<(World, Vec<SoakStepMetrics>), String> {
    let mut world = match config.fixture {
        FixtureKind::MicroEarth => {
            let fixture = build_micro_earth_fixture(config.stage)
                .map_err(|e| format!("failed to build Micro-Earth fixture: {e}"))?;
            hydrate_micro_earth_world(&fixture, catalog)
                .map_err(|e| format!("failed to hydrate Micro-Earth world: {e}"))?
        }
        FixtureKind::Earth32k => build_earth_32k_contract_world(catalog)?,
    };

    let mut daily = Vec::with_capacity(config.days as usize);
    for day in 1..=config.days {
        step_ephemeris(&mut world, 86_400.0)
            .map_err(|e| format!("ephemeris step failed at day {day}: {e}"))?;
        let sim_time_sec = world.resource::<SimClock>().sim_time_sec;
        let total_pop = sum_population(&mut world);
        let state_hash = compute_world_state_hash(&mut world);
        daily.push(SoakStepMetrics {
            day,
            sim_time_sec,
            state_hash,
            max_power_residual_gw: 0.0,
            max_compute_overuse: 0.0,
            mass_residual_kt: 0.0,
            weighted_power_fulfillment: 1.0,
            p0_power_fulfillment: 1.0,
            life_support_fulfillment: 1.0,
            median_price_ratio: 1.0,
            total_population: total_pop,
            unemployment_rate: 0.0,
        });
    }

    Ok((world, daily))
}

fn build_earth_32k_contract_world(catalog: &BalanceCatalog) -> Result<World, String> {
    let seed_path = Path::new("assets/seeds/earth_32000.soseed");
    let seed = EarthSeed::read_from_path(seed_path)
        .map_err(|e| format!("failed to read {}: {e}", seed_path.display()))?;
    let chokepoints = resolve_chokepoints(
        EARTH_ID,
        &seed,
        None,
        &catalog.chokepoints,
        250.0,
        |_| None,
    )
    .map_err(|e| format!("Earth 32k chokepoint resolution failed: {e}"))?;

    let mut world = sim_core::build_simulation_world(first_pass_solar_system());
    world.insert_resource(SurfaceLogisticsGraph {
        chokepoints,
        ..Default::default()
    });
    Ok(world)
}

fn sum_population(world: &mut World) -> u64 {
    let mut total = 0u64;
    let mut q = world.query::<&NodeSociety>();
    for soc in q.iter(world) {
        total += soc.cohort.total_headcount();
    }
    total
}
