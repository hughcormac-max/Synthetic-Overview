use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

use glam::DVec3;
use sim_core::{
    AstroNode, AstroNodeId, AstroPosition, BodyKind, BodyTier, KeplerianElements, SimClock,
    SimError, build_simulation_world, evaluate_keplerian_state, sample_orbit_uniform_arclength,
    solve_kepler_eccentric_anomaly, step_ephemeris,
};

fn sample_inclined_orbit(eccentricity: f64) -> KeplerianElements {
    KeplerianElements {
        semi_major_axis_km: 149_597_870.7,
        eccentricity,
        inclination_rad: 25.0_f64.to_radians(),
        lon_asc_node_rad: 40.0_f64.to_radians(),
        arg_periapsis_rad: 60.0_f64.to_radians(),
        mean_anomaly_epoch_rad: 0.75,
        mu_parent_km3_s2: 1.327_124_400_18e11,
    }
}

fn test_body(
    id: u16,
    name: &'static str,
    kind: BodyKind,
    parent_id: Option<u16>,
    rotation_period_sec: f64,
    orbit: Option<KeplerianElements>,
) -> AstroNode {
    AstroNode {
        id: AstroNodeId(id),
        name,
        kind,
        tier: BodyTier::SecondaryBody,
        parent_id: parent_id.map(AstroNodeId),
        radius_km: 1_000.0,
        mass_kg: 1.0e22,
        axial_tilt_rad: 0.0,
        rotation_period_sec,
        node_count: 100,
        default_rgb: [200, 200, 200],
        orbit,
    }
}

#[test]
fn kepler_solver_residual_below_1e12_across_eccentricities() {
    for &e in &[0.0, 0.0167, 0.25, 0.5, 0.8, 0.95, 0.989] {
        for step in -20..=40 {
            let m = f64::from(step) * (TAU / 20.0);
            let e_anom = solve_kepler_eccentric_anomaly(m, e).expect("should converge");
            let residual = (e_anom - e * e_anom.sin() - m).abs();
            assert!(
                residual < 1.0e-12,
                "e={e}, M={m}: residual {residual} exceeded 1e-12"
            );
        }
    }
}

#[test]
fn kepler_solver_rejects_invalid_inputs() {
    assert!(solve_kepler_eccentric_anomaly(0.5, -0.01).is_err());
    assert!(solve_kepler_eccentric_anomaly(0.5, 1.0).is_err());
    assert!(solve_kepler_eccentric_anomaly(f64::NAN, 0.2).is_err());
    assert!(solve_kepler_eccentric_anomaly(f64::INFINITY, 0.2).is_err());
}

#[test]
fn vis_viva_energy_and_angular_momentum_conserved() {
    let orbit = sample_inclined_orbit(0.35);
    let expected_energy = -orbit.mu_parent_km3_s2 / (2.0 * orbit.semi_major_axis_km);
    let expected_h = (orbit.mu_parent_km3_s2
        * orbit.semi_major_axis_km
        * (1.0 - orbit.eccentricity * orbit.eccentricity))
        .sqrt();

    for step in 0..16 {
        let dt = f64::from(step) * 2_000_000.0;
        let state = evaluate_keplerian_state(&orbit, dt).expect("valid orbit");
        let r = state.position_km.length();
        let v2 = state.velocity_km_s.length_squared();
        let energy = 0.5 * v2 - orbit.mu_parent_km3_s2 / r;

        let rel_energy_err = ((energy - expected_energy) / expected_energy).abs();
        assert!(rel_energy_err < 1.0e-12, "vis-viva err {rel_energy_err}");

        let h_mag = state.position_km.cross(state.velocity_km_s).length();
        let rel_h_err = ((h_mag - expected_h) / expected_h).abs();
        assert!(rel_h_err < 1.0e-12, "angular momentum err {rel_h_err}");
    }
}

#[test]
fn perifocal_rotation_matches_3d_axes_and_velocity_derivative() {
    let orbit = KeplerianElements {
        semi_major_axis_km: 10_000.0,
        eccentricity: 0.2,
        inclination_rad: PI * 0.5,
        lon_asc_node_rad: PI * 0.5,
        arg_periapsis_rad: 0.0,
        mean_anomaly_epoch_rad: 0.0,
        mu_parent_km3_s2: 398_600.441_8,
    };

    let s0 = evaluate_keplerian_state(&orbit, 0.0).expect("valid");
    assert!((s0.position_km - DVec3::new(0.0, 8_000.0, 0.0)).length() < 1.0e-9);
    assert!(s0.velocity_km_s.z > 0.0);
    assert!(s0.velocity_km_s.x.abs() < 1.0e-9);
    assert!(s0.velocity_km_s.y.abs() < 1.0e-9);

    let eps = 0.01;
    let s_minus = evaluate_keplerian_state(&orbit, 1_234.0 - eps).expect("valid");
    let s_mid = evaluate_keplerian_state(&orbit, 1_234.0).expect("valid");
    let s_plus = evaluate_keplerian_state(&orbit, 1_234.0 + eps).expect("valid");
    let num_vel = (s_plus.position_km - s_minus.position_km) / (2.0 * eps);
    assert!((num_vel - s_mid.velocity_km_s).length() < 1.0e-6);
}

#[test]
fn uniform_arclength_sampling_on_eccentric_inclined_orbit() {
    let orbit = sample_inclined_orbit(0.25);
    assert!(
        sample_orbit_uniform_arclength(&orbit, 0)
            .expect("zero dots")
            .is_empty()
    );
    assert_eq!(
        sample_orbit_uniform_arclength(&orbit, 1)
            .expect("one dot")
            .len(),
        1
    );

    let num_dots = 128;
    let points = sample_orbit_uniform_arclength(&orbit, num_dots).expect("valid");
    assert_eq!(points.len(), num_dots);

    let ref_state = evaluate_keplerian_state(&orbit, 0.0).expect("ref state");
    let normal = ref_state
        .position_km
        .cross(ref_state.velocity_km_s)
        .normalize();

    let mut min_seg = f64::INFINITY;
    let mut max_seg = 0.0_f64;
    for idx in 0..num_dots {
        let cur = points[idx];
        let next = points[(idx + 1) % num_dots];
        assert!(cur.dot(normal).abs() < 1.0e-6, "point off orbital plane");

        let seg_len = (next - cur).length();
        min_seg = min_seg.min(seg_len);
        max_seg = max_seg.max(seg_len);
    }

    let spread = (max_seg - min_seg) / min_seg;
    assert!(
        spread < 0.01,
        "segment spacing not uniform: min={min_seg}, max={max_seg}, spread={spread}"
    );
}

#[test]
fn hierarchical_composition_is_independent_of_spawn_order() {
    let planet_orbit = KeplerianElements {
        semi_major_axis_km: 149_597_870.7,
        eccentricity: 0.0167,
        inclination_rad: 0.02,
        lon_asc_node_rad: 0.5,
        arg_periapsis_rad: 1.2,
        mean_anomaly_epoch_rad: 0.4,
        mu_parent_km3_s2: 1.327_124_400_18e11,
    };
    let moon_orbit = KeplerianElements {
        semi_major_axis_km: 384_400.0,
        eccentricity: 0.0549,
        inclination_rad: 0.09,
        lon_asc_node_rad: 2.1,
        arg_periapsis_rad: 0.8,
        mean_anomaly_epoch_rad: 1.1,
        mu_parent_km3_s2: 398_600.441_8,
    };

    // Intentionally spawn Moon -> Planet -> Star in reverse hierarchy order.
    let mut world = build_simulation_world(vec![
        test_body(
            2,
            "Luna",
            BodyKind::Moon,
            Some(1),
            2_360_591.5,
            Some(moon_orbit),
        ),
        test_body(
            1,
            "Earth",
            BodyKind::Planet,
            Some(0),
            86_164.1,
            Some(planet_orbit),
        ),
        test_body(0, "Sun", BodyKind::Star, None, 2_192_832.0, None),
    ]);

    step_ephemeris(&mut world, 3_600.0).expect("step succeeds");

    let dt_j2000 = world.resource::<SimClock>().seconds_since_j2000();
    let expected_planet = evaluate_keplerian_state(&planet_orbit, dt_j2000).expect("planet");
    let expected_moon_local = evaluate_keplerian_state(&moon_orbit, dt_j2000).expect("moon");

    let mut by_id = HashMap::new();
    let mut query = world.query::<(&AstroNode, &AstroPosition)>();
    for (node, pos) in query.iter(&world) {
        by_id.insert(node.id.0, *pos);
    }

    assert_eq!(by_id[&0].heliocentric_km, DVec3::ZERO);
    assert_eq!(by_id[&0].velocity_km_s, DVec3::ZERO);
    assert!((by_id[&1].heliocentric_km - expected_planet.position_km).length() < 1.0e-9);
    assert!((by_id[&1].velocity_km_s - expected_planet.velocity_km_s).length() < 1.0e-9);

    let expected_moon_pos = expected_planet.position_km + expected_moon_local.position_km;
    let expected_moon_vel = expected_planet.velocity_km_s + expected_moon_local.velocity_km_s;
    assert!((by_id[&2].heliocentric_km - expected_moon_pos).length() < 1.0e-9);
    assert!((by_id[&2].velocity_km_s - expected_moon_vel).length() < 1.0e-9);
}

#[test]
fn spin_angle_handles_prograde_retrograde_zero_and_pause() {
    let mut world = build_simulation_world(vec![
        test_body(0, "Prograde", BodyKind::Planet, None, 1_000.0, None),
        test_body(1, "Retrograde", BodyKind::Planet, None, -1_000.0, None),
        test_body(2, "ZeroPeriod", BodyKind::Planet, None, 0.0, None),
    ]);

    step_ephemeris(&mut world, 250.0).expect("step succeeds");
    world.resource_mut::<SimClock>().toggle_pause();
    step_ephemeris(&mut world, 500.0).expect("paused step succeeds");

    let mut spins = HashMap::new();
    let mut query = world.query::<(&AstroNode, &AstroPosition)>();
    for (node, pos) in query.iter(&world) {
        spins.insert(node.id.0, pos.spin_angle_rad);
    }

    assert!((spins[&0] - 0.25 * TAU).abs() < 1.0e-12);
    assert!((spins[&1] - 0.75 * TAU).abs() < 1.0e-12);
    assert!((spins[&2] - 0.0).abs() < 1.0e-12);
}

#[test]
fn step_ephemeris_rejects_missing_parent_and_cycle() {
    let mut missing_world = build_simulation_world(vec![test_body(
        1,
        "Orphan",
        BodyKind::Moon,
        Some(99),
        1_000.0,
        None,
    )]);
    assert_eq!(
        step_ephemeris(&mut missing_world, 1.0),
        Err(SimError::InvalidBodyId(99))
    );

    let mut cycle_world = build_simulation_world(vec![
        test_body(0, "A", BodyKind::Planet, Some(1), 1_000.0, None),
        test_body(1, "B", BodyKind::Planet, Some(0), 1_000.0, None),
    ]);
    assert!(matches!(
        step_ephemeris(&mut cycle_world, 1.0),
        Err(SimError::InvalidOrbit(_))
    ));
}
