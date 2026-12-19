//! Extended headless soak runner integrating `diagnostics` and `trace_extract`.

use std::path::Path;
use std::time::Instant;

use bevy_ecs::prelude::World;
use sim_core::{
    SliceGate, SoakAcceptanceBounds, SoakReport, SoakStepMetrics, TrialStage,
    compute_world_state_hash,
};
use sim_data::BalanceCatalog;

use crate::checks::{CheckContext, evaluate_world_checks};
use crate::diagnostics::{
    BisectFailure, EntityTraceReport, ProfileReport, SolverProfiler, TraceConfig,
};
use crate::fixtures::{LoadedFixture, hydrate_fixture, load_catalog, load_fixture};
use crate::slice2_checks::Slice2RunTelemetry;
use crate::slice3_checks::Slice3RunTelemetry;
use crate::step_loops::{
    DiagnosticHooks, step_contract_days, step_slice2_days, step_slice3_days, step_utility_days,
};
use crate::utility_checks::UtilityRunTelemetry;

/// Fixture dataset selector for `sim_soak`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixtureKind {
    MicroEarth,
    Earth32k,
}

/// Runtime options passed from the `sim_soak` CLI into `run_soak`.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone)]
pub struct SoakConfig<'a> {
    pub fixture: FixtureKind,
    pub stage: TrialStage,
    pub balance_override: Option<&'a Path>,
    pub days: u32,
    pub slice_gate: SliceGate,
    pub utility_hours_per_day: u32,
    pub determinism_check: bool,
    pub record_daily_hashes: bool,
    pub profile: bool,
    pub trace: TraceConfig,
    pub bisect_on_fail: bool,
}

/// Full outcome of a soak run including optional Tier 3 diagnostic artifacts.
#[derive(Debug, Clone)]
pub struct SoakRunOutcome {
    pub report: SoakReport,
    pub profile: Option<ProfileReport>,
    pub trace: Option<EntityTraceReport>,
    pub bisect_failure: Option<BisectFailure>,
}

struct PassOutput {
    world: World,
    daily_metrics: Vec<SoakStepMetrics>,
    utility: Option<UtilityRunTelemetry>,
    slice2: Option<Slice2RunTelemetry>,
    slice3: Option<Slice3RunTelemetry>,
    has_hydrated_nodes: bool,
    final_state_hash: u64,
    profile: Option<ProfileReport>,
    trace: Option<EntityTraceReport>,
    bisect_failure: Option<BisectFailure>,
}

/// Executes a deterministic headless soak run and optional independent replay hash audit.
pub fn run_soak(config: &SoakConfig<'_>) -> Result<SoakReport, String> {
    Ok(run_soak_with_diagnostics(config)?.report)
}

/// Executes a soak run with optional opt-in profiling, entity tracing, and daily bisection.
pub fn run_soak_with_diagnostics(config: &SoakConfig<'_>) -> Result<SoakRunOutcome, String> {
    if !(1..=24).contains(&config.utility_hours_per_day) {
        return Err(format!(
            "invalid utility_hours_per_day={} (expected 1..=24)",
            config.utility_hours_per_day
        ));
    }

    let start = Instant::now();
    let catalog = load_catalog(config.balance_override, config.stage)?;
    let loaded = load_fixture(config)?;
    let bounds = SoakAcceptanceBounds::default();

    let mut primary = run_single_pass(config, &loaded, &catalog, &bounds, true)?;
    let replay_state_hash = if config.determinism_check && primary.bisect_failure.is_none() {
        let replay = run_single_pass(config, &loaded, &catalog, &bounds, false)?;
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
        slice2: primary.slice2.as_ref(),
        slice3: primary.slice3.as_ref(),
    };
    let checks = evaluate_world_checks(&mut primary.world, &check_ctx);
    let days_run = primary.daily_metrics.last().map_or(config.days, |m| m.day);

    let report = SoakReport {
        fixture_name: fixture_label(config.fixture).to_string(),
        profile_name: format!("{:?}", config.stage),
        slice_gate: config.slice_gate,
        days_run,
        elapsed_ms: start.elapsed().as_secs_f64() * 1_000.0,
        final_state_hash: primary.final_state_hash,
        replay_state_hash,
        checks,
        daily_metrics: primary.daily_metrics,
    };

    Ok(SoakRunOutcome {
        report,
        profile: primary.profile,
        trace: primary.trace,
        bisect_failure: primary.bisect_failure,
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
    bounds: &SoakAcceptanceBounds,
    record_daily: bool,
) -> Result<PassOutput, String> {
    let (mut world, has_hydrated_nodes) = hydrate_fixture(loaded, catalog)?;
    let mut hooks = DiagnosticHooks::new(
        record_daily && config.profile,
        if record_daily {
            Some(&config.trace)
        } else {
            None
        },
        record_daily && config.bisect_on_fail,
        fixture_label(config.fixture),
    );
    let (daily_metrics, utility, slice2, slice3) = match config.slice_gate {
        SliceGate::Slice0Contract => (
            step_contract_days(&mut world, config, bounds, record_daily, &mut hooks)?,
            None,
            None,
            None,
        ),
        SliceGate::Slice1Utility30d => {
            let (daily, util) =
                step_utility_days(&mut world, config, bounds, record_daily, &mut hooks)?;
            (daily, Some(util), None, None)
        }
        SliceGate::Slice2Logistics365d => {
            let (daily, util, s2) =
                step_slice2_days(&mut world, config, bounds, record_daily, &mut hooks)?;
            (daily, Some(util), Some(s2), None)
        }
        SliceGate::Slice3Equilibrium5yr => {
            let (daily, util, s2, s3) =
                step_slice3_days(&mut world, config, bounds, record_daily, &mut hooks)?;
            (daily, Some(util), Some(s2), Some(s3))
        }
    };

    let final_state_hash = daily_metrics
        .last()
        .map_or_else(|| compute_world_state_hash(&mut world), |m| m.state_hash);
    let (profile, trace, bisect_failure) = hooks.finish();

    // Ensure unused-import cleanliness when profiling is disabled.
    let _ = SolverProfiler::is_enabled;

    Ok(PassOutput {
        world,
        daily_metrics,
        utility,
        slice2,
        slice3,
        has_hydrated_nodes,
        final_state_hash,
        profile,
        trace,
        bisect_failure,
    })
}
