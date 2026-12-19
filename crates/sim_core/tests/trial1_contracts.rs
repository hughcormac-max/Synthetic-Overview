//! Hermetic Slice 0 contract, layout, physics helper, and determinism invariant tests.

use std::mem::{align_of, size_of};

use sim_core::{
    COHORT_GRID_LEN, CohortAxis, CohortGrid, ConnectedPowerGridTelemetry, DiurnalCurveSpec,
    PotentialCurveParams, StockpileGrid, TrialStage, compute_world_state_hash,
    evaluate_diurnal_multiplier, evaluate_potential_curve,
};

fn sample_marginals() -> [&'static [f64]; 10] {
    [
        &[0.06, 0.55, 0.39],
        &[0.10, 0.06, 0.24, 0.12, 0.16, 0.16, 0.10, 0.06],
        &[0.20, 0.30, 0.25, 0.19, 0.06],
        &[0.03, 0.15, 0.42, 0.32, 0.08],
        &[0.08, 0.22, 0.44, 0.20, 0.06],
        &[0.04, 0.14, 0.30, 0.36, 0.16],
        &[0.02, 0.08, 0.30, 0.46, 0.14],
        &[0.21, 0.17, 0.22, 0.24, 0.16],
        &[0.01, 0.03, 0.02, 0.08, 0.86],
        &[0.08, 0.20, 0.72],
    ]
}

#[test]
fn cohort_grid_exact_size_alignment_and_zero_drift() {
    assert_eq!(COHORT_GRID_LEN, 1_128);
    assert_eq!(size_of::<CohortGrid>(), 9_024);
    assert_eq!(align_of::<CohortGrid>(), 64);

    let m = sample_marginals();
    let node_a = CohortGrid::seed_from_marginals_product(12_345_679, &m).expect("seed node A");
    let node_b = CohortGrid::seed_from_marginals_product(7_654_321, &m).expect("seed node B");
    node_a.validate_invariants().expect("node A valid");
    node_b.validate_invariants().expect("node B valid");

    assert_eq!(node_a.total_headcount(), 12_345_679);
    assert_eq!(node_a.marginal(CohortAxis::Sector).len(), 8);

    let mut rollup = CohortGrid::boxed_zero();
    rollup.add_assign_exact(&node_a);
    rollup.add_assign_exact(&node_b);
    rollup.validate_invariants().expect("additive Nation-Org rollup valid");
    assert_eq!(rollup.total_headcount(), 20_000_000);
}

#[test]
fn stockpile_grid_potential_curve_continuity_and_bounds() {
    let params = PotentialCurveParams::default();
    let cap = 1_000.0;
    let target = 500.0;

    // Deadband holds flat at P_base.
    let mid = evaluate_potential_curve(500.0, cap, target, params).expect("mid");
    let edge_lo = evaluate_potential_curve(480.0, cap, target, params).expect("edge lo");
    let edge_hi = evaluate_potential_curve(520.0, cap, target, params).expect("edge hi");
    assert!((mid - params.p_base).abs() < 1.0e-12);
    assert!((edge_lo - params.p_base).abs() < 1.0e-12);
    assert!((edge_hi - params.p_base).abs() < 1.0e-12);

    // Monotonic deficit toward P_max and surplus toward P_min.
    let p_zero = evaluate_potential_curve(0.0, cap, target, params).expect("zero");
    let p_low = evaluate_potential_curve(200.0, cap, target, params).expect("low");
    let p_high = evaluate_potential_curve(800.0, cap, target, params).expect("high");
    let p_full = evaluate_potential_curve(1_000.0, cap, target, params).expect("full");
    assert!((p_zero - params.p_max).abs() < 1.0e-9);
    assert!(p_zero > p_low && p_low > params.p_base);
    assert!(params.p_base > p_high && p_high > p_full);
    assert!((p_full - params.p_min).abs() < 1.0e-9);

    // Rejects NaN and negatives.
    assert!(evaluate_potential_curve(-1.0, cap, target, params).is_err());
    assert!(evaluate_potential_curve(f64::NAN, cap, target, params).is_err());
    assert!(evaluate_potential_curve(10.0, 0.0, target, params).is_err());

    let grid = StockpileGrid::boxed_default();
    grid.validate_invariants().expect("default stockpile valid");
    assert!(sim_core::CommodityTier::T3.is_enabled_in(TrialStage::Trial1a));
    assert!(!sim_core::CommodityTier::T4.is_enabled_in(TrialStage::Trial1a));
    assert!(sim_core::CommodityTier::T4.is_enabled_in(TrialStage::Trial1b));
}

#[test]
fn diurnal_curve_mean_is_unity_and_peaks_at_19h() {
    let spec = DiurnalCurveSpec::default();
    let trough = evaluate_diurnal_multiplier(3.0, spec);
    let peak = evaluate_diurnal_multiplier(19.0, spec);
    assert!((trough - 0.75).abs() < 1.0e-12);
    assert!((peak - 1.25).abs() < 1.0e-12);

    // High-resolution trapezoidal integral over [0, 24) matches exact mean 1.00.
    let steps = 24_000usize;
    let mut sum = 0.0_f64;
    for i in 0..steps {
        let h = 24.0 * (i as f64 + 0.5) / (steps as f64);
        let val = evaluate_diurnal_multiplier(h, spec);
        assert!((0.75..=1.25).contains(&val));
        sum += val;
    }
    let mean = sum / (steps as f64);
    assert!((mean - 1.0).abs() < 1.0e-9, "diurnal mean={mean}");
}

#[test]
fn power_grid_conservation_residual_detects_leak() {
    let balanced = ConnectedPowerGridTelemetry {
        grid_id: 0,
        gen_gw: 100.0,
        discharge_gw: 10.0,
        load_gw: 95.0,
        charge_gw: 5.0,
        line_loss_gw: 4.0,
        curtailed_gw: 6.0,
        p0_fulfillment: 1.0,
        weighted_fulfillment: 1.0,
    };
    assert!(balanced.conservation_residual_gw() <= 1.0e-9);

    let leaked = ConnectedPowerGridTelemetry {
        curtailed_gw: 5.999,
        ..balanced
    };
    assert!(leaked.conservation_residual_gw() > 1.0e-4);
}

#[test]
fn world_state_hash_is_deterministic_and_sensitive() {
    let mut w1 = sim_core::build_simulation_world(Vec::new());
    let mut w2 = sim_core::build_simulation_world(Vec::new());
    let h1 = compute_world_state_hash(&mut w1);
    let h2 = compute_world_state_hash(&mut w2);
    assert_eq!(h1, h2);

    w2.resource_mut::<sim_core::SimClock>().sim_time_sec += 1.0;
    let h3 = compute_world_state_hash(&mut w2);
    assert_ne!(h1, h3);
}
