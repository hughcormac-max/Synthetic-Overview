#![forbid(unsafe_code)]

//! Tests for Tier 3 `sim_soak` profiling, entity/org tracing, hash parity, and bisect tripwires.

use sim_core::{NodeEconomy, Organisation, SliceGate, SoakAcceptanceBounds, TrialStage};
use sim_data::build_and_hydrate_micro_earth;
use sim_soak::diagnostics::{SolverStage, TraceConfig};
use sim_soak::runner::{FixtureKind, SoakConfig, run_soak, run_soak_with_diagnostics};
use sim_soak::trace_extract::check_daily_tripwire;

fn base_config(profile: bool, trace: TraceConfig, bisect: bool) -> SoakConfig<'static> {
    SoakConfig {
        fixture: FixtureKind::MicroEarth,
        stage: TrialStage::Trial1a,
        balance_override: None,
        days: 5,
        slice_gate: SliceGate::Slice3Equilibrium5yr,
        utility_hours_per_day: 24,
        determinism_check: false,
        record_daily_hashes: true,
        profile,
        trace,
        bisect_on_fail: bisect,
    }
}

#[test]
fn profiling_and_tracing_preserve_exact_state_hash() {
    let baseline = run_soak(&base_config(false, TraceConfig::default(), false))
        .expect("baseline soak");
    let instrumented = run_soak_with_diagnostics(&base_config(
        true,
        TraceConfig {
            node_indices: vec![0, 1],
            org_ids: vec![1],
            out_path: None,
        },
        true,
    ))
    .expect("instrumented soak");

    assert_eq!(instrumented.report.final_state_hash, baseline.final_state_hash);
    assert!(instrumented.bisect_failure.is_none());

    let prof = instrumented.profile.expect("profile report present");
    assert_eq!(prof.days_recorded, 5);
    assert!(prof.stages.contains_key(&SolverStage::Utilities));
    assert!(prof.stages.contains_key(&SolverStage::Economy));
    assert!(prof.stages.contains_key(&SolverStage::Logistics));
    assert!(prof.stages.contains_key(&SolverStage::Society));
    assert!(prof.stages.contains_key(&SolverStage::Macro));
    assert!(prof.stages.contains_key(&SolverStage::Governance));

    let trace = instrumented.trace.expect("trace report present");
    assert_eq!(trace.days_recorded, 5);
    assert_eq!(trace.nodes.len(), 10);
    assert!(!trace.orgs.is_empty());
}

#[test]
fn bisect_tripwire_identifies_bad_stockpile_and_ledger_entities() {
    let (_fixture, mut world) =
        build_and_hydrate_micro_earth(TrialStage::Trial1a).expect("micro earth");
    let bounds = SoakAcceptanceBounds::default();

    assert!(check_daily_tripwire(&mut world, 1, SolverStage::Economy, 0.0, 0.0, 0.0, &bounds).is_none());

    // Inject negative stockpile mass on the first economy node.
    let mut q_econ = world.query::<&mut NodeEconomy>();
    if let Some(mut econ) = q_econ.iter_mut(&mut world).next() {
        econ.stockpiles.cells[0][0].current_kt = -1.0;
    }
    let fail = check_daily_tripwire(&mut world, 7, SolverStage::Economy, 0.0, 0.0, 0.0, &bounds)
        .expect("should detect negative stockpile");
    assert_eq!(fail.failing_day, 7);
    assert_eq!(fail.check_name, "stockpile_invariants");
    assert!(!fail.offending_entities.is_empty());
    assert!(fail.offending_entities[0].starts_with("node:"));

    // Restore stockpile and inject NaN org cash balance.
    let mut q_econ2 = world.query::<&mut NodeEconomy>();
    if let Some(mut econ) = q_econ2.iter_mut(&mut world).next() {
        econ.stockpiles.cells[0][0].current_kt = 10.0;
    }
    let mut q_org = world.query::<&mut Organisation>();
    if let Some(mut org) = q_org.iter_mut(&mut world).next() {
        org.ledger.cash_balance = f64::NAN;
    }
    let fail_org = check_daily_tripwire(&mut world, 9, SolverStage::Macro, 0.0, 0.0, 0.0, &bounds)
        .expect("should detect NaN ledger");
    assert_eq!(fail_org.failing_day, 9);
    assert_eq!(fail_org.check_name, "monetary_ledgers_finite");
    assert!(fail_org.offending_entities[0].starts_with("org:"));
}
