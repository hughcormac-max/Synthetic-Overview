//! Unit tests covering Slice 2 gate enforcement, mass conservation, and `--utility-hours-per-day`.

use sim_core::{
    EconomyStepSummary, InvariantCheckResult, LogisticsStepSummary, SliceGate,
    SoakAcceptanceBounds, TrialStage,
};
use sim_data::{BalanceCatalog, build_micro_earth_fixture, hydrate_micro_earth_world};

use crate::checks::{CheckContext, evaluate_world_checks};
use crate::runner::{FixtureKind, SoakConfig, run_soak};
use crate::slice2_checks::Slice2RunTelemetry;
use crate::utility_checks::{NeumaierSum, UtilityRunTelemetry};

fn check_by_name<'a>(checks: &'a [InvariantCheckResult], name: &str) -> &'a InvariantCheckResult {
    checks
        .iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("missing expected check '{name}'"))
}

fn passing_utility() -> UtilityRunTelemetry {
    let mut t = UtilityRunTelemetry::begin(500.0);
    t.record_hour(1.0e-12, 0.0, 0, 0.96, 0.995, 1.0);
    t.finish(499.0);
    t
}

fn passing_slice2() -> Slice2RunTelemetry {
    let mut s2 = Slice2RunTelemetry::begin(NeumaierSum::from_scalar(1_000.0), 24, 30);
    for day in 1..=35 {
        let econ = EconomyStepSummary {
            total_produced_kt: 10.0,
            total_consumed_kt: 7.0,
            mean_life_support_fulfillment: if day <= 30 { 0.88 } else { 0.98 },
            min_life_support_fulfillment: if day <= 30 { 0.80 } else { 0.96 },
            median_price_ratio: if day <= 30 { 0.30 } else { 1.10 },
            ..Default::default()
        };
        let logi = LogisticsStepSummary {
            total_fuel_burned_kt: 0.5,
            total_pipeline_loss_kt: 0.1,
            in_transit_kt: 12.0,
            stalled_kt: 0.0,
            ..Default::default()
        };
        let cur_mass = 1_000.0 + f64::from(day) * (10.0 - 7.0 - 1.0 - 0.5 - 0.1);
        s2.record_day(day, 1.0, &econ, &logi, NeumaierSum::from_scalar(cur_mass));
    }
    s2.finish(NeumaierSum::from_scalar(1_000.0 + 35.0 * 1.4));
    s2
}

#[test]
fn slice2_gate_passes_and_removes_deferred_placeholder() {
    let catalog = BalanceCatalog::load_embedded(TrialStage::Trial1a).expect("catalog");
    let fixture = build_micro_earth_fixture(TrialStage::Trial1a).expect("fixture");
    let mut world = hydrate_micro_earth_world(&fixture, &catalog).expect("world");
    let bounds = SoakAcceptanceBounds::default();
    let s2 = passing_slice2();
    let ctx = CheckContext {
        catalog: &catalog,
        slice_gate: SliceGate::Slice2Logistics365d,
        bounds: &bounds,
        replay_hash: Some(0xBEEF),
        final_hash: 0xBEEF,
        is_micro_earth: true,
        has_hydrated_nodes: true,
        utility: Some(passing_utility()),
        slice2: Some(&s2),
        slice3: None,
    };
    let checks = evaluate_world_checks(&mut world, &ctx);
    assert!(
        checks.iter().all(|c| c.passed),
        "expected all Slice 2 checks to pass, got: {checks:#?}"
    );
    assert!(check_by_name(&checks, "slice2_global_mass_conservation").passed);
    assert!(check_by_name(&checks, "slice2_life_support_fulfillment").passed);
    assert!(check_by_name(&checks, "slice2_median_price_ratio").passed);
    assert!(
        !checks
            .iter()
            .any(|c| c.name == "slice_gate_deferred_bounds_Slice2Logistics365d"),
        "deferred placeholder must be removed for Slice 2"
    );
}

#[test]
fn slice2_gate_detects_mass_life_support_and_price_breaches() {
    let catalog = BalanceCatalog::load_embedded(TrialStage::Trial1a).expect("catalog");
    let fixture = build_micro_earth_fixture(TrialStage::Trial1a).expect("fixture");
    let mut world = hydrate_micro_earth_world(&fixture, &catalog).expect("world");
    let bounds = SoakAcceptanceBounds::default();

    let mut bad = passing_slice2();
    bad.final_total_mass_kt += 1.0e-5; // > 1e-6 kt
    bad.settled_mean_ls_sum = 5.0 * 0.94;
    bad.settled_mean_ls_min = 0.94;
    bad.settled_max_price_ratio = 2.60;

    let ctx = CheckContext {
        catalog: &catalog,
        slice_gate: SliceGate::Slice2Logistics365d,
        bounds: &bounds,
        replay_hash: None,
        final_hash: 1,
        is_micro_earth: true,
        has_hydrated_nodes: true,
        utility: Some(passing_utility()),
        slice2: Some(&bad),
        slice3: None,
    };
    let checks = evaluate_world_checks(&mut world, &ctx);
    assert!(!check_by_name(&checks, "slice2_global_mass_conservation").passed);
    assert!(!check_by_name(&checks, "slice2_life_support_fulfillment").passed);
    assert!(!check_by_name(&checks, "slice2_median_price_ratio").passed);
}

#[test]
fn invalid_utility_hours_per_day_is_rejected() {
    for bad_hours in [0u32, 25u32] {
        let cfg = SoakConfig {
            fixture: FixtureKind::MicroEarth,
            stage: TrialStage::Trial1a,
            balance_override: None,
            days: 1,
            slice_gate: SliceGate::Slice2Logistics365d,
            utility_hours_per_day: bad_hours,
            determinism_check: false,
            record_daily_hashes: false,
            profile: false,
            trace: crate::diagnostics::TraceConfig::default(),
            bisect_on_fail: false,
        };
        let err = run_soak(&cfg).expect_err("invalid utility_hours_per_day must fail");
        assert!(err.contains("utility_hours_per_day"));
    }
}

#[test]
fn micro_earth_slice2_subsampled_utility_hours_conserves_mass_and_replays() {
    let cfg = SoakConfig {
        fixture: FixtureKind::MicroEarth,
        stage: TrialStage::Trial1a,
        balance_override: None,
        days: 5,
        slice_gate: SliceGate::Slice2Logistics365d,
        utility_hours_per_day: 4,
        determinism_check: true,
        record_daily_hashes: false,
        profile: false,
        trace: crate::diagnostics::TraceConfig::default(),
        bisect_on_fail: false,
    };
    let report = run_soak(&cfg).expect("micro-earth slice2 soak");
    assert_eq!(report.replay_state_hash, Some(report.final_state_hash));
    assert!(check_by_name(&report.checks, "slice2_global_mass_conservation").passed);
    assert!(check_by_name(&report.checks, "power_conservation_residual").passed);
    assert!(check_by_name(&report.checks, "compute_zero_storage_overuse").passed);
    assert!(check_by_name(&report.checks, "compute_air_gap_isolation").passed);
    let mass_obs = &check_by_name(&report.checks, "slice2_global_mass_conservation").observed;
    assert!(mass_obs.contains("u_h/d=4"), "expected u_h/d=4 note, got: {mass_obs}");
}
