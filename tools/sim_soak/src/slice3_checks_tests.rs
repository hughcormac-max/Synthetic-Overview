//! Unit tests covering Slice 3 equilibrium checks, breach detection, and Neumaier summation.

use sim_core::{
    EconomyStepSummary, GovernanceStepSummary, InvariantCheckResult, LogisticsStepSummary,
    MacroStepSummary, NationOrgRollups, Organisation, OrganisationKind, SliceGate,
    SoakAcceptanceBounds, SocietyStepSummary, TrialStage, step_daily_governance,
};
use sim_data::{BalanceCatalog, build_micro_earth_fixture, hydrate_micro_earth_world};

use crate::checks::{CheckContext, evaluate_world_checks};
use crate::slice2_checks::Slice2RunTelemetry;
use crate::slice3_checks::Slice3RunTelemetry;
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
    for day in 1..=400 {
        let econ = EconomyStepSummary {
            total_produced_kt: 10.0,
            total_consumed_kt: 7.0,
            mean_life_support_fulfillment: 0.98,
            min_life_support_fulfillment: 0.96,
            median_price_ratio: 1.05,
            ..Default::default()
        };
        let logi = LogisticsStepSummary {
            total_fuel_burned_kt: 0.5,
            total_pipeline_loss_kt: 0.1,
            in_transit_kt: 10.0,
            stalled_kt: 0.0,
            ..Default::default()
        };
        let cur_mass = 1_000.0 + f64::from(day) * 1.4;
        s2.record_day(day, 1.0, &econ, &logi, NeumaierSum::from_scalar(cur_mass));
    }
    s2.finish(NeumaierSum::from_scalar(1_000.0 + 400.0 * 1.4));
    s2
}

fn passing_slice3() -> Slice3RunTelemetry {
    let mut s3 = Slice3RunTelemetry::begin(1_000_000, 30);
    for day in 1..=400 {
        let soc = SocietyStepSummary {
            day: u64::from(day),
            total_population: 1_000_000 + u64::from(day) * 20,
            unemployment_rate: 0.08,
            births_this_step: if day % 30 == 0 { 100 } else { 0 },
            deaths_this_step: if day % 30 == 0 { 80 } else { 0 },
            ..Default::default()
        };
        let mac = MacroStepSummary {
            day: u64::from(day),
            cpi: 1.02 + f64::from(day) * 0.0001,
            global_base_rate: 0.04,
            unemployment_rate: 0.08,
            ..Default::default()
        };
        let gov = GovernanceStepSummary {
            day: u64::from(day),
            mean_megacorp_rent_seeking: 0.35,
            mean_nation_rent_seeking: 0.0,
            mean_megacorp_buffer: 0.25,
            mean_nation_buffer: 0.55,
            ..Default::default()
        };
        s3.record_day(day, &soc, &mac, &gov);
    }
    s3.finish(1_008_000);
    s3
}

#[test]
fn slice3_gate_passes_and_removes_deferred_placeholder() {
    let catalog = BalanceCatalog::load_embedded(TrialStage::Trial1a).expect("catalog");
    let fixture = build_micro_earth_fixture(TrialStage::Trial1a).expect("fixture");
    let mut world = hydrate_micro_earth_world(&fixture, &catalog).expect("world");
    step_daily_governance(&mut world).expect("governance policy step");
    let bounds = SoakAcceptanceBounds::default();
    let s2 = passing_slice2();
    let s3 = passing_slice3();
    let ctx = CheckContext {
        catalog: &catalog,
        slice_gate: SliceGate::Slice3Equilibrium5yr,
        bounds: &bounds,
        replay_hash: Some(0xCAFE),
        final_hash: 0xCAFE,
        is_micro_earth: true,
        has_hydrated_nodes: true,
        utility: Some(passing_utility()),
        slice2: Some(&s2),
        slice3: Some(&s3),
    };
    let checks = evaluate_world_checks(&mut world, &ctx);
    assert!(checks.iter().all(|c| c.passed), "expected all Slice 3 checks to pass: {checks:#?}");
    assert!(check_by_name(&checks, "slice3_cohort_nation_rollups").passed);
    assert!(check_by_name(&checks, "slice3_population_drift").passed);
    assert!(check_by_name(&checks, "slice3_cpi_annual_drift").passed);
    assert!(check_by_name(&checks, "slice3_unemployment_rate").passed);
    assert!(check_by_name(&checks, "slice3_emergent_org_divergence").passed);
    assert!(check_by_name(&checks, "slice3_monetary_ledgers_finite").passed);
    assert!(
        !checks.iter().any(|c| c.name == "slice_gate_deferred_bounds_Slice3Equilibrium5yr"),
        "deferred placeholder must be removed for Slice 3"
    );
}

#[test]
fn slice3_gate_detects_pop_cpi_unemp_rollup_and_org_breaches() {
    let catalog = BalanceCatalog::load_embedded(TrialStage::Trial1a).expect("catalog");
    let fixture = build_micro_earth_fixture(TrialStage::Trial1a).expect("fixture");
    let mut world = hydrate_micro_earth_world(&fixture, &catalog).expect("world");
    step_daily_governance(&mut world).expect("governance policy step");

    // Corrupt NationOrgRollups by 1 headcount and flatten Megacorp rent_seeking.
    if let Some(grid) = world.resource_mut::<NationOrgRollups>().by_org.values_mut().next() {
        grid.cells[0] = grid.cells[0].saturating_add(1);
    }
    for mut org in world.query::<&mut Organisation>().iter_mut(&mut world) {
        if org.kind == OrganisationKind::Megacorp {
            org.rent_seeking = 0.0;
        }
    }

    let mut bad = passing_slice3();
    bad.final_population = 1_100_000; // 10% drift > 5%
    bad.daily_cpi[399] = 1.40; // >15% YoY CPI jump
    bad.all_peak_unemployment_rate = 0.30; // >25%

    let bounds = SoakAcceptanceBounds::default();
    let s2 = passing_slice2();
    let ctx = CheckContext {
        catalog: &catalog,
        slice_gate: SliceGate::Slice3Equilibrium5yr,
        bounds: &bounds,
        replay_hash: None,
        final_hash: 1,
        is_micro_earth: true,
        has_hydrated_nodes: true,
        utility: Some(passing_utility()),
        slice2: Some(&s2),
        slice3: Some(&bad),
    };
    let checks = evaluate_world_checks(&mut world, &ctx);
    assert!(!check_by_name(&checks, "slice3_cohort_nation_rollups").passed);
    assert!(!check_by_name(&checks, "slice3_population_drift").passed);
    assert!(!check_by_name(&checks, "slice3_cpi_annual_drift").passed);
    assert!(!check_by_name(&checks, "slice3_unemployment_rate").passed);
    assert!(!check_by_name(&checks, "slice3_emergent_org_divergence").passed);
}

#[test]
fn slice3_gate_rejects_runaway_negative_org_cash_insolvency() {
    let catalog = BalanceCatalog::load_embedded(TrialStage::Trial1a).expect("catalog");
    let fixture = build_micro_earth_fixture(TrialStage::Trial1a).expect("fixture");
    let mut world = hydrate_micro_earth_world(&fixture, &catalog).expect("world");
    step_daily_governance(&mut world).expect("governance policy step");

    if let Some(mut org) = world.query::<&mut Organisation>().iter_mut(&mut world).next() {
        org.ledger.cash_balance = -6.0e15;
    }

    let bounds = SoakAcceptanceBounds::default();
    let s2 = passing_slice2();
    let s3 = passing_slice3();
    let ctx = CheckContext {
        catalog: &catalog,
        slice_gate: SliceGate::Slice3Equilibrium5yr,
        bounds: &bounds,
        replay_hash: None,
        final_hash: 1,
        is_micro_earth: true,
        has_hydrated_nodes: true,
        utility: Some(passing_utility()),
        slice2: Some(&s2),
        slice3: Some(&s3),
    };
    let checks = evaluate_world_checks(&mut world, &ctx);
    assert!(!check_by_name(&checks, "slice3_monetary_ledgers_finite").passed);
}

#[test]
fn neumaier_sum_eliminates_multi_year_fuel_accumulation_drift() {
    let hours = 1825 * 24; // 43,800 hourly ticks (5 years)
    let burn_per_hour = 0.137_913_579_135_79_f64;
    let mut compensated = NeumaierSum::default();
    let mut tel = UtilityRunTelemetry::begin(10_000.0);
    for _ in 0..hours {
        compensated.add(burn_per_hour);
        tel.record_hour(0.0, 0.0, 0, 1.0, 1.0, burn_per_hour);
    }
    let exact = f64::from(hours) * burn_per_hour;
    tel.finish(10_000.0 - exact);
    assert!((compensated.total() - exact).abs() < 1.0e-11);
    assert!(
        tel.fuel_mass_residual_kt() < 1.0e-11,
        "expected <1e-11 kt residual, got {:.3e}",
        tel.fuel_mass_residual_kt()
    );
}
