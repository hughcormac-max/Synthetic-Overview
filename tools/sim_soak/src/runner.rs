//! Deterministic headless soak runner driving `micro-earth` and `earth-32k` fixtures.

use std::path::Path;
use std::time::Instant;

use bevy_ecs::prelude::World;
use sim_core::{
    CommodityId, CommodityTier, HOURLY_TICK_SEC, NodeEconomy, NodeSociety, ResourceCategory,
    SimClock, SliceGate, SoakAcceptanceBounds, SoakReport, SoakStepMetrics, TrialStage,
    UtilitySolverConfig, compute_world_state_hash, step_ephemeris, step_hourly_utilities,
};
use sim_data::BalanceCatalog;

use crate::checks::{CheckContext, evaluate_world_checks};
use crate::fixtures::{LoadedFixture, hydrate_fixture, load_catalog, load_fixture};
use crate::utility_checks::UtilityRunTelemetry;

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
    pub record_daily_hashes: bool,
}

struct PassOutput {
    world: World,
    daily_metrics: Vec<SoakStepMetrics>,
    utility: Option<UtilityRunTelemetry>,
    has_hydrated_nodes: bool,
    final_state_hash: u64,
}

/// Executes a deterministic headless soak run and optional independent replay hash audit.
pub fn run_soak(config: &SoakConfig<'_>) -> Result<SoakReport, String> {
    let start = Instant::now();
    let catalog = load_catalog(config.balance_override, config.stage)?;
    let loaded = load_fixture(config)?;
    let bounds = SoakAcceptanceBounds::default();

    let mut primary = run_single_pass(config, &loaded, &catalog, true)?;
    let replay_state_hash = if config.determinism_check {
        let replay = run_single_pass(config, &loaded, &catalog, false)?;
        Some(replay.final_state_hash)
    } else {
        None
    };

    let check_ctx = CheckContext {
        catalog: &catalog,
        slice_gate: config.slice_gate,
        bounds: &bounds,
        replay_hash: replay_state_hash,
        final_hash: primary.final_state_hash,
        is_micro_earth: config.fixture == FixtureKind::MicroEarth,
        has_hydrated_nodes: primary.has_hydrated_nodes,
        utility: primary.utility,
    };
    let checks = evaluate_world_checks(&mut primary.world, &check_ctx);

    Ok(SoakReport {
        fixture_name: fixture_label(config.fixture).to_string(),
        profile_name: format!("{:?}", config.stage),
        slice_gate: config.slice_gate,
        days_run: config.days,
        elapsed_ms: start.elapsed().as_secs_f64() * 1_000.0,
        final_state_hash: primary.final_state_hash,
        replay_state_hash,
        checks,
        daily_metrics: primary.daily_metrics,
    })
}

fn fixture_label(fixture: FixtureKind) -> &'static str {
    match fixture {
        FixtureKind::MicroEarth => "micro-earth",
        FixtureKind::Earth32k => "earth-32k",
    }
}

fn run_single_pass(
    config: &SoakConfig<'_>,
    loaded: &LoadedFixture,
    catalog: &BalanceCatalog,
    record_daily: bool,
) -> Result<PassOutput, String> {
    let (mut world, has_hydrated_nodes) = hydrate_fixture(loaded, catalog)?;
    let (daily_metrics, utility) = if config.slice_gate == SliceGate::Slice0Contract {
        (
            step_contract_days(
                &mut world,
                config.days,
                record_daily,
                config.record_daily_hashes,
            )?,
            None,
        )
    } else {
        let (daily, util) = step_utility_days(
            &mut world,
            config.days,
            record_daily,
            config.record_daily_hashes,
        )?;
        (daily, Some(util))
    };

    let final_state_hash = daily_metrics
        .last()
        .map_or_else(|| compute_world_state_hash(&mut world), |m| m.state_hash);

    Ok(PassOutput {
        world,
        daily_metrics,
        utility,
        has_hydrated_nodes,
        final_state_hash,
    })
}

fn step_contract_days(
    world: &mut World,
    days: u32,
    record_daily: bool,
    record_daily_hashes: bool,
) -> Result<Vec<SoakStepMetrics>, String> {
    let mut daily = Vec::with_capacity(if record_daily { days as usize } else { 0 });
    for day in 1..=days {
        step_ephemeris(world, 86_400.0)
            .map_err(|e| format!("ephemeris step failed at day {day}: {e}"))?;
        if record_daily {
            daily.push(build_day_metrics(
                world,
                day,
                record_daily_hashes || day == days,
                (0.0, 0.0, 1.0, 1.0),
                0.0,
            ));
        }
    }
    Ok(daily)
}

fn step_utility_days(
    world: &mut World,
    days: u32,
    record_daily: bool,
    record_daily_hashes: bool,
) -> Result<(Vec<SoakStepMetrics>, UtilityRunTelemetry), String> {
    let fuel_ids = collect_utility_fuel_commodities(world);
    let mut telemetry = UtilityRunTelemetry::begin(sum_commodities_kt(world, &fuel_ids));
    let mut daily = Vec::with_capacity(if record_daily { days as usize } else { 0 });

    for day in 1..=days {
        let day_stats = step_one_utility_day(world, day, &mut telemetry)?;
        if record_daily {
            let current_fuel_kt = sum_commodities_kt(world, &fuel_ids);
            let mass_residual_kt = ((telemetry.initial_fuel_kt - current_fuel_kt)
                - telemetry.reported_fuel_burned_kt)
                .abs();
            daily.push(build_day_metrics(
                world,
                day,
                record_daily_hashes || day == days,
                day_stats,
                mass_residual_kt,
            ));
        }
    }

    telemetry.finish(sum_commodities_kt(world, &fuel_ids));
    Ok((daily, telemetry))
}

fn build_day_metrics(
    world: &mut World,
    day: u32,
    compute_hash: bool,
    day_stats: (f64, f64, f64, f64),
    mass_residual_kt: f64,
) -> SoakStepMetrics {
    let sim_time_sec = world.resource::<SimClock>().sim_time_sec;
    let state_hash = if compute_hash {
        compute_world_state_hash(world)
    } else {
        0
    };
    SoakStepMetrics {
        day,
        sim_time_sec,
        state_hash,
        max_power_residual_gw: day_stats.0,
        max_compute_overuse: day_stats.1,
        mass_residual_kt,
        weighted_power_fulfillment: day_stats.2,
        p0_power_fulfillment: day_stats.3,
        life_support_fulfillment: 1.0,
        median_price_ratio: 1.0,
        total_population: sum_population(world),
        unemployment_rate: 0.0,
    }
}

fn step_one_utility_day(
    world: &mut World,
    day: u32,
    telemetry: &mut UtilityRunTelemetry,
) -> Result<(f64, f64, f64, f64), String> {
    let mut max_res = 0.0_f64;
    let mut max_overuse = 0.0_f64;
    let mut min_weighted = 1.0_f64;
    let mut min_p0 = 1.0_f64;

    for hour in 0..24u32 {
        step_ephemeris(world, HOURLY_TICK_SEC)
            .map_err(|e| format!("ephemeris step failed at day {day} hour {hour}: {e}"))?;
        let summary = step_hourly_utilities(world)
            .map_err(|e| format!("utility step failed at day {day} hour {hour}: {e}"))?;
        let overuse = summary.compute.overuse();
        let burned_kt: f64 = summary.fuel_burned_kt_this_hour.iter().sum();

        telemetry.record_hour(
            summary.max_power_residual_gw,
            overuse,
            summary.compute.air_gap_violations,
            summary.weighted_power_fulfillment,
            summary.p0_power_fulfillment,
            burned_kt,
        );
        max_res = max_res.max(summary.max_power_residual_gw);
        max_overuse = max_overuse.max(overuse);
        min_weighted = min_weighted.min(summary.weighted_power_fulfillment);
        min_p0 = min_p0.min(summary.p0_power_fulfillment);
    }

    Ok((max_res, max_overuse, min_weighted, min_p0))
}

fn collect_utility_fuel_commodities(world: &World) -> Vec<CommodityId> {
    let mut ids = Vec::new();
    if let Some(cfg) = world.get_resource::<UtilitySolverConfig>() {
        for spec in &cfg.fuel_specs {
            if let Some(cid) = spec.fuel_commodity
                && !ids.contains(&cid)
            {
                ids.push(cid);
            }
        }
    }
    if ids.is_empty() {
        ids.extend([
            CommodityId::new(ResourceCategory::Fuel, CommodityTier::T1),
            CommodityId::new(ResourceCategory::Fuel, CommodityTier::T2),
            CommodityId::new(ResourceCategory::Volatiles, CommodityTier::T2),
            CommodityId::new(ResourceCategory::Fuel, CommodityTier::T4),
        ]);
    }
    ids
}

fn sum_commodities_kt(world: &mut World, ids: &[CommodityId]) -> f64 {
    let mut total = 0.0_f64;
    let mut q = world.query::<&NodeEconomy>();
    for econ in q.iter(world) {
        for &cid in ids {
            total += econ.stockpiles.total_mass_kt(cid);
        }
    }
    total
}

fn sum_population(world: &mut World) -> u64 {
    let mut total = 0u64;
    let mut q = world.query::<&NodeSociety>();
    for soc in q.iter(world) {
        total += soc.cohort.total_headcount();
    }
    total
}
