//! Unit tests covering Slice 1 gate acceptance and failure detection in `tools/sim_soak`.

use bevy_ecs::prelude::World;
use sim_core::{
    CommodityId, CommodityTier, InvariantCheckResult, NodeEconomy, ResourceCategory, SliceGate,
    SoakAcceptanceBounds, SurfaceLogisticsGraph, TrialStage,
};
use sim_data::{BalanceCatalog, build_micro_earth_fixture, hydrate_micro_earth_world};

use crate::checks::{CheckContext, evaluate_world_checks};
use crate::utility_checks::UtilityRunTelemetry;

fn hydrated_micro_world(stage: TrialStage) -> (World, BalanceCatalog) {
    let catalog = BalanceCatalog::load_embedded(stage).expect("embedded catalog");
    let fixture = build_micro_earth_fixture(stage).expect("micro-earth fixture");
    let world = hydrate_micro_earth_world(&fixture, &catalog).expect("micro-earth world");
    (world, catalog)
}

fn passing_utility_telemetry() -> UtilityRunTelemetry {
    let mut t = UtilityRunTelemetry::begin(500.0);
    t.record_hour(1.0e-12, 0.0, 0, 0.96, 0.995, 1.25);
    t.record_hour(2.0e-12, 1.0e-13, 0, 0.94, 0.992, 0.75);
    t.finish(498.0);
    t
}

fn check_by_name<'a>(checks: &'a [InvariantCheckResult], name: &str) -> &'a InvariantCheckResult {
    checks
        .iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("missing expected check '{name}'"))
}

fn run_slice1_checks(
    world: &mut World,
    catalog: &BalanceCatalog,
    telemetry: Option<UtilityRunTelemetry>,
    replay_hash: Option<u64>,
    final_hash: u64,
) -> Vec<InvariantCheckResult> {
    let bounds = SoakAcceptanceBounds::default();
    let ctx = CheckContext {
        catalog,
        slice_gate: SliceGate::Slice1Utility30d,
        bounds: &bounds,
        replay_hash,
        final_hash,
        is_micro_earth: true,
        has_hydrated_nodes: true,
        utility: telemetry,
        slice2: None,
        slice3: None,
    };
    evaluate_world_checks(world, &ctx)
}

#[test]
fn slice1_gate_passes_when_all_bounds_hold() {
    let (mut world, catalog) = hydrated_micro_world(TrialStage::Trial1a);
    let checks = run_slice1_checks(
        &mut world,
        &catalog,
        Some(passing_utility_telemetry()),
        Some(0x1234_5678),
        0x1234_5678,
    );
    assert!(
        checks.iter().all(|c| c.passed),
        "expected all checks to pass, got: {checks:#?}"
    );
    assert!(check_by_name(&checks, "determinism_replay_hash").passed);
    assert!(check_by_name(&checks, "power_conservation_residual").passed);
    assert!(check_by_name(&checks, "compute_zero_storage_overuse").passed);
    assert!(check_by_name(&checks, "compute_air_gap_isolation").passed);
    assert!(check_by_name(&checks, "weighted_power_fulfillment").passed);
    assert!(check_by_name(&checks, "p0_power_fulfillment").passed);
    assert!(check_by_name(&checks, "fuel_stockpile_conservation").passed);
    assert!(check_by_name(&checks, "stockpile_invariants").passed);
    assert!(check_by_name(&checks, "chokepoints_resolved").passed);
}

#[test]
fn slice1_gate_detects_missing_utility_execution() {
    let (mut world, catalog) = hydrated_micro_world(TrialStage::Trial1a);
    let checks = run_slice1_checks(&mut world, &catalog, None, None, 1);
    assert!(!check_by_name(&checks, "slice1_utility_hours_executed").passed);
}

#[test]
fn slice1_gate_detects_determinism_mismatch() {
    let (mut world, catalog) = hydrated_micro_world(TrialStage::Trial1a);
    let checks = run_slice1_checks(
        &mut world,
        &catalog,
        Some(passing_utility_telemetry()),
        Some(0xAAAA),
        0xBBBB,
    );
    assert!(!check_by_name(&checks, "determinism_replay_hash").passed);
}

#[test]
fn slice1_gate_detects_power_residual_and_compute_overuse() {
    let (mut world, catalog) = hydrated_micro_world(TrialStage::Trial1a);
    let mut bad = passing_utility_telemetry();
    bad.max_power_residual_gw = 1.5e-9;
    bad.max_compute_overuse = 2.0e-9;
    let checks = run_slice1_checks(&mut world, &catalog, Some(bad), None, 1);
    assert!(!check_by_name(&checks, "power_conservation_residual").passed);
    assert!(!check_by_name(&checks, "compute_zero_storage_overuse").passed);
}

#[test]
fn slice1_gate_detects_air_gap_and_fulfillment_breaches() {
    let (mut world, catalog) = hydrated_micro_world(TrialStage::Trial1a);
    let mut bad = passing_utility_telemetry();
    bad.air_gap_violations = 1;
    bad.min_weighted_power_fulfillment = 0.919;
    bad.min_p0_power_fulfillment = 0.989;
    let checks = run_slice1_checks(&mut world, &catalog, Some(bad), None, 1);
    assert!(!check_by_name(&checks, "compute_air_gap_isolation").passed);
    assert!(!check_by_name(&checks, "weighted_power_fulfillment").passed);
    assert!(!check_by_name(&checks, "p0_power_fulfillment").passed);
}

#[test]
fn slice1_gate_detects_fuel_conservation_and_negative_stockpile() {
    let (mut world, catalog) = hydrated_micro_world(TrialStage::Trial1a);
    {
        let mut q = world.query::<&mut NodeEconomy>();
        let mut econ = q.iter_mut(&mut world).next().expect("node economy");
        let cell = econ
            .stockpiles
            .get_mut(CommodityId::new(ResourceCategory::Fuel, CommodityTier::T1));
        cell.current_kt = -0.01;
    }

    let mut bad = passing_utility_telemetry();
    bad.final_fuel_kt = 497.5; // delta 2.5 vs reported 2.0 -> 0.5 kt residual
    let checks = run_slice1_checks(&mut world, &catalog, Some(bad), None, 1);
    assert!(!check_by_name(&checks, "stockpile_invariants").passed);
    assert!(!check_by_name(&checks, "fuel_stockpile_conservation").passed);
}

#[test]
fn slice1_gate_detects_unresolved_chokepoints() {
    let (mut world, catalog) = hydrated_micro_world(TrialStage::Trial1a);
    world.resource_mut::<SurfaceLogisticsGraph>().chokepoints.pop();
    let checks = run_slice1_checks(
        &mut world,
        &catalog,
        Some(passing_utility_telemetry()),
        None,
        1,
    );
    assert!(!check_by_name(&checks, "chokepoints_resolved").passed);
}

#[test]
fn nan_utility_metrics_fail_bounds() {
    let (mut world, catalog) = hydrated_micro_world(TrialStage::Trial1a);
    let mut bad = UtilityRunTelemetry::begin(100.0);
    bad.record_hour(f64::NAN, f64::NAN, 0, f64::NAN, f64::NAN, 0.0);
    bad.finish(100.0);
    let checks = run_slice1_checks(&mut world, &catalog, Some(bad), None, 1);
    assert!(!check_by_name(&checks, "power_conservation_residual").passed);
    assert!(!check_by_name(&checks, "compute_zero_storage_overuse").passed);
    assert!(!check_by_name(&checks, "weighted_power_fulfillment").passed);
    assert!(!check_by_name(&checks, "p0_power_fulfillment").passed);
}

#[test]
fn missing_earth_32k_bundle_reports_clean_error() {
    let missing = std::path::Path::new("assets/seeds/nonexistent_earth_bundle.soworld");
    let err = crate::fixtures::verify_earth_32k_bundle_paths(missing, missing, missing)
        .expect_err("expected clean missing-artifact error");
    assert!(err.contains("missing Earth 32k Slice 1 seed artifact"));
    assert!(err.contains("nonexistent_earth_bundle.soworld"));
}

#[test]
fn run_soak_micro_earth_slice1_passes_with_determinism_trial1a_and_trial1b() {
    for stage in [TrialStage::Trial1a, TrialStage::Trial1b] {
        let cfg = crate::runner::SoakConfig {
            fixture: crate::runner::FixtureKind::MicroEarth,
            stage,
            balance_override: None,
            days: 2,
            slice_gate: SliceGate::Slice1Utility30d,
            utility_hours_per_day: 24,
            determinism_check: true,
            record_daily_hashes: false,
            profile: false,
            trace: crate::diagnostics::TraceConfig::default(),
            bisect_on_fail: false,
        };
        let report = crate::runner::run_soak(&cfg).expect("micro-earth slice1 soak");
        assert!(
            report.all_passed(),
            "stage {stage:?} failed checks: {:#?}",
            report.checks
        );
        assert_eq!(report.replay_state_hash, Some(report.final_state_hash));
        assert_eq!(report.daily_metrics.len(), 2);
        assert_eq!(report.daily_metrics[0].state_hash, 0);
        assert_eq!(report.daily_metrics[1].state_hash, report.final_state_hash);
        assert!(check_by_name(&report.checks, "power_conservation_residual").passed);
        assert!(check_by_name(&report.checks, "compute_zero_storage_overuse").passed);
        assert!(check_by_name(&report.checks, "compute_air_gap_isolation").passed);
        assert!(check_by_name(&report.checks, "weighted_power_fulfillment").passed);
        assert!(check_by_name(&report.checks, "p0_power_fulfillment").passed);
        assert!(check_by_name(&report.checks, "fuel_stockpile_conservation").passed);
    }
}

#[test]
fn run_soak_micro_earth_slice0_contract_remains_passing() {
    let cfg = crate::runner::SoakConfig {
        fixture: crate::runner::FixtureKind::MicroEarth,
        stage: TrialStage::Trial1a,
        balance_override: None,
        days: 2,
        slice_gate: SliceGate::Slice0Contract,
        utility_hours_per_day: 24,
        determinism_check: true,
        record_daily_hashes: true,
        profile: false,
        trace: crate::diagnostics::TraceConfig::default(),
        bisect_on_fail: false,
    };
    let report = crate::runner::run_soak(&cfg).expect("micro-earth slice0 soak");
    assert!(report.all_passed(), "slice0 checks failed: {:#?}", report.checks);
    assert_eq!(report.replay_state_hash, Some(report.final_state_hash));
    assert_ne!(report.daily_metrics[0].state_hash, 0);
    assert_eq!(report.daily_metrics[1].state_hash, report.final_state_hash);
}
