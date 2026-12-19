use std::f64::consts::PI;

use glam::{DQuat, DVec3, Vec2};
use sim_data::{EARTH_ID, MARS_ID, PHOBOS_ID};

use crate::radar::{
    CenterSnapMode, CompassNorth, RADAR_DEFAULT_EXTENT_MULTIPLIER, RADAR_MAX_EXTENT_MULTIPLIER,
    RADAR_MORPH_DURATION_SEC, RADAR_NORTH_SLERP_DURATION_SEC, RADAR_SETTLE_DURATION_SEC,
    RadarScreenTransform, RadarViewState, compute_radar_lod_count, forward_aeqd_with_frame,
    inverse_aeqd_with_frame, north_up_frame, radar_corridor_antipodal_alpha,
    radar_extent_bounds_km, radar_icon_antipodal_alpha, radar_range_ring_radii_km,
    rim_drag_damping,
};

const EARTH_R_KM: f64 = 6_371.0;
const MARS_R_KM: f64 = 3_389.5;
const PHOBOS_R_KM: f64 = 11.27;

fn assert_near(actual: f64, expected: f64, tol: f64) {
    assert!(
        (actual - expected).abs() < tol,
        "expected {expected}, got {actual} (err={})",
        (actual - expected).abs()
    );
}

fn assert_vec_near(a: DVec3, b: DVec3, tol: f64) {
    assert!(
        (a - b).length() < tol,
        "expected {b:?}, got {a:?} (err={})",
        (a - b).length()
    );
}

#[test]
fn forward_inverse_round_trip_across_directions_and_frames() {
    let centers = [
        DVec3::X,
        DVec3::new(0.6, 0.7, 0.35).normalize(),
        DVec3::new(-0.3, -0.5, -0.8).normalize(),
        DVec3::Z,
        -DVec3::Z,
    ];
    let dirs = [
        DVec3::X,
        -DVec3::X,
        DVec3::Y,
        -DVec3::Y,
        DVec3::Z,
        -DVec3::Z,
        DVec3::new(0.2, -0.9, 0.3).normalize(),
        DVec3::new(-0.7, 0.1, 0.7).normalize(),
        DVec3::new(0.01, 0.02, 0.9997).normalize(),
    ];

    for center in centers {
        let frame_q = north_up_frame(center);
        for dir in dirs {
            if center.dot(dir) < -0.999_999 {
                continue;
            }
            let pt = forward_aeqd_with_frame(dir, frame_q, EARTH_R_KM);
            assert!(pt.x_km.is_finite() && pt.y_km.is_finite() && pt.theta_rad.is_finite());
            let back = inverse_aeqd_with_frame(pt.x_km, pt.y_km, frame_q, EARTH_R_KM, 0.0)
                .expect("point inside disc unprojects");
            assert_vec_near(back, dir, 1.0e-9);
        }
    }
}

#[test]
fn exact_center_and_antipode_are_finite_and_deterministic() {
    let frame_q = north_up_frame(DVec3::new(0.4, -0.3, 0.86).normalize());
    let c = frame_q * DVec3::Z;

    let center_pt = forward_aeqd_with_frame(c, frame_q, EARTH_R_KM);
    assert_near(center_pt.x_km, 0.0, 1.0e-12);
    assert_near(center_pt.y_km, 0.0, 1.0e-12);
    assert_near(center_pt.theta_rad, 0.0, 1.0e-12);

    let anti_pt = forward_aeqd_with_frame(-c, frame_q, EARTH_R_KM);
    assert!(anti_pt.x_km.is_finite() && anti_pt.y_km.is_finite());
    assert_near(anti_pt.x_km, PI * EARTH_R_KM, 1.0e-6);
    assert_near(anti_pt.y_km, 0.0, 1.0e-12);
    assert_near(anti_pt.theta_rad, PI, 1.0e-12);

    let back_center =
        inverse_aeqd_with_frame(0.0, 0.0, frame_q, EARTH_R_KM, 0.0).expect("center unprojects");
    assert_vec_near(back_center, c, 1.0e-12);
}

#[test]
fn inverse_rejects_outside_disc_and_accepts_within_limb_margin() {
    let frame_q = north_up_frame(DVec3::X);
    let disc_r = PI * EARTH_R_KM;
    let margin = 0.04;

    assert!(inverse_aeqd_with_frame(disc_r + 1.0, 0.0, frame_q, EARTH_R_KM, 0.0).is_none());
    let in_margin =
        inverse_aeqd_with_frame((PI + 0.02) * EARTH_R_KM, 0.0, frame_q, EARTH_R_KM, margin)
            .expect("within limb margin");
    assert_vec_near(in_margin, -DVec3::X, 1.0e-12);
    assert!(
        inverse_aeqd_with_frame((PI + 0.05) * EARTH_R_KM, 0.0, frame_q, EARTH_R_KM, margin)
            .is_none()
    );
    assert!(inverse_aeqd_with_frame(10.0, 0.0, frame_q, 0.0, 0.0).is_none());
}

#[test]
fn north_up_frame_is_right_handed_with_east_plus_y_and_pole_fallbacks() {
    let eq = north_up_frame(DVec3::X);
    assert_vec_near(eq * DVec3::X, DVec3::Y, 1.0e-12);
    assert_vec_near(eq * DVec3::Y, DVec3::Z, 1.0e-12);
    assert_vec_near(eq * DVec3::Z, DVec3::X, 1.0e-12);

    let north = north_up_frame(DVec3::Z);
    assert_vec_near(north * DVec3::X, DVec3::Y, 1.0e-12);
    assert_vec_near(north * DVec3::Y, -DVec3::X, 1.0e-12);
    assert_vec_near(north * DVec3::Z, DVec3::Z, 1.0e-12);

    let south = north_up_frame(-DVec3::Z);
    assert_vec_near(south * DVec3::X, DVec3::Y, 1.0e-12);
    assert_vec_near(south * DVec3::Y, DVec3::X, 1.0e-12);
    assert_vec_near(south * DVec3::Z, -DVec3::Z, 1.0e-12);

    for sample in [
        DVec3::new(0.2, 0.5, 0.84).normalize(),
        DVec3::new(-0.9, 0.2, -0.3).normalize(),
    ] {
        let q = north_up_frame(sample);
        let (u, v, c) = (q * DVec3::X, q * DVec3::Y, q * DVec3::Z);
        assert_vec_near(u.cross(v), c, 1.0e-12);
        assert_vec_near(c, sample, 1.0e-12);
    }
}

#[test]
fn trackball_drag_moves_surface_with_pointer_without_twist_and_damps_at_rim() {
    let disc_r = PI * EARTH_R_KM;
    assert!((rim_drag_damping(0.0, EARTH_R_KM) - 1.0).abs() < 1.0e-12);
    assert!((rim_drag_damping(0.75 * disc_r, EARTH_R_KM) - 1.0).abs() < 1.0e-12);
    let mid = rim_drag_damping(0.875 * disc_r, EARTH_R_KM);
    assert!(mid > 0.25 && mid < 1.0);
    assert!((rim_drag_damping(disc_r, EARTH_R_KM) - 0.25).abs() < 1.0e-12);
    assert!((rim_drag_damping(1.2 * disc_r, EARTH_R_KM) - 0.25).abs() < 1.0e-12);

    let vp = Vec2::new(1000.0, 1000.0);
    let transform = RadarScreenTransform::from_distance(vp, 50_000.0, 45.0_f32.to_radians(), EARTH_R_KM);
    let mut state = RadarViewState::new(EARTH_ID, EARTH_R_KM);
    state.enter(EARTH_ID, EARTH_R_KM, None, DVec3::X, 25_000.0);
    let original_q = state.frame_q;
    let original_center = state.center_unit();

    state.apply_drag(Vec2::new(40.0, -25.0), transform.center_px, &transform);
    let moved_pt = state.forward_aeqd(original_center, EARTH_R_KM);
    assert!(moved_pt.x_km > 0.0, "surface should move right with +dx drag");
    assert!(moved_pt.y_km > 0.0, "surface should move up with -dy screen drag");

    // Step rotation axis lies strictly in the tangent plane (zero intrinsic twist about c).
    let step_q = (state.frame_q * original_q.inverse()).normalize();
    let step_vec = DVec3::new(step_q.x, step_q.y, step_q.z);
    assert!(step_vec.dot(original_center).abs() < 1.0e-12);

    // Small diagonal drag keeps horizon roll negligible.
    let mut small = RadarViewState::new(EARTH_ID, EARTH_R_KM);
    small.enter(EARTH_ID, EARTH_R_KM, None, DVec3::X, 25_000.0);
    small.apply_drag(Vec2::new(4.0, -2.5), transform.center_px, &transform);
    let (u, _v, _c) = small.basis_uvc();
    assert!(u.z.abs() < 0.001, "small drag must not inject noticeable roll/twist");
}

#[test]
fn settle_on_release_vs_live_snap_behavior() {
    let node_u = DVec3::new(0.99, 0.14, 0.0).normalize();
    let mut settle = RadarViewState::new(EARTH_ID, EARTH_R_KM);
    settle.enter(EARTH_ID, EARTH_R_KM, Some(7), DVec3::X, 25_000.0);
    settle.snap_mode = CenterSnapMode::SettleOnRelease;
    settle.update_center_node(Some(7), Some(node_u));

    assert_vec_near(settle.projection_frame() * DVec3::Z, DVec3::X, 1.0e-12);
    settle.on_drag_released();
    settle.step(RADAR_SETTLE_DURATION_SEC * 0.5);
    let mid_c = settle.center_unit();
    assert!(mid_c.dot(node_u) > DVec3::X.dot(node_u));
    assert!(mid_c.dot(node_u) < 1.0 - 1.0e-6);
    settle.step(RADAR_SETTLE_DURATION_SEC);
    assert_vec_near(settle.center_unit(), node_u, 1.0e-12);

    let mut live = RadarViewState::new(EARTH_ID, EARTH_R_KM);
    live.enter(EARTH_ID, EARTH_R_KM, Some(7), DVec3::X, 25_000.0);
    live.snap_mode = CenterSnapMode::LiveSnap;
    live.update_center_node(Some(7), Some(node_u));
    assert_vec_near(live.projection_frame() * DVec3::Z, node_u, 1.0e-12);
    assert_vec_near(live.center_unit(), DVec3::X, 1.0e-12);
}

#[test]
fn morph_animation_and_eased_unwrap_bounds() {
    let mut state = RadarViewState::new(EARTH_ID, EARTH_R_KM);
    state.enter(EARTH_ID, EARTH_R_KM, None, DVec3::X, 30_000.0);
    assert!(state.is_engaged());
    assert!(!state.is_fully_unwrapped());
    assert_near(state.eased_unwrap_t(), 0.0, 1.0e-12);

    state.step(RADAR_MORPH_DURATION_SEC * 0.5);
    assert_near(state.unwrap_t, 0.5, 1.0e-12);
    assert_near(state.eased_unwrap_t(), 0.5, 1.0e-12);

    state.step(RADAR_MORPH_DURATION_SEC);
    assert_near(state.unwrap_t, 1.0, 1.0e-12);
    assert_near(state.eased_unwrap_t(), 1.0, 1.0e-12);
    assert!(state.is_fully_unwrapped());

    let vp = Vec2::new(1280.0, 720.0);
    let radar_d = state.radar_distance_km(vp, 45.0_f32.to_radians());
    assert!((state.effective_camera_distance_km(vp, 45.0_f32.to_radians()) - radar_d).abs() < 1.0e-6);

    state.exit();
    state.step(RADAR_MORPH_DURATION_SEC * 0.5);
    assert!(state.is_engaged());
    state.step(RADAR_MORPH_DURATION_SEC);
    assert_near(state.unwrap_t, 0.0, 1.0e-12);
    assert!(!state.is_engaged());
    assert!(
        (state.effective_camera_distance_km(vp, 45.0_f32.to_radians()) - 30_000.0).abs() < 1.0e-6
    );
}

#[test]
fn north_slerp_and_compass_pole_detection() {
    let mut state = RadarViewState::new(EARTH_ID, EARTH_R_KM);
    state.enter(EARTH_ID, EARTH_R_KM, None, DVec3::X, 25_000.0);
    state.frame_q = (DQuat::from_axis_angle(DVec3::X, 1.2) * state.frame_q).normalize();

    match state.compass_north() {
        CompassNorth::Bearing { dir_x, dir_y } => {
            assert!((dir_x.hypot(dir_y) - 1.0).abs() < 1.0e-12);
            assert!(dir_x.abs() > 0.5);
        }
        CompassNorth::Pole { .. } => panic!("expected bearing at equator"),
    }

    state.trigger_align_north();
    state.step(RADAR_NORTH_SLERP_DURATION_SEC * 0.5);
    assert!(state.frame_q.angle_between(north_up_frame(DVec3::X)) > 0.05);
    state.step(RADAR_NORTH_SLERP_DURATION_SEC);
    match state.compass_north() {
        CompassNorth::Bearing { dir_x, dir_y } => {
            assert!(dir_x.abs() < 1.0e-9);
            assert!((dir_y - 1.0).abs() < 1.0e-9);
        }
        CompassNorth::Pole { .. } => panic!("expected north bearing after align"),
    }

    let near_north = DVec3::new(0.005, 0.0, 1.0).normalize();
    state.recenter_body(EARTH_ID, EARTH_R_KM, None, near_north);
    assert_eq!(state.compass_north(), CompassNorth::Pole { is_north: true });

    let near_south = DVec3::new(0.0, 0.005, -1.0).normalize();
    state.recenter_body(EARTH_ID, EARTH_R_KM, None, near_south);
    assert_eq!(state.compass_north(), CompassNorth::Pole { is_north: false });
}

#[test]
fn screen_transform_round_trips_and_lod_allows_close_distance() {
    let vp = Vec2::new(1600.0, 900.0);
    let tf = RadarScreenTransform::from_distance(vp, 40_000.0, 45.0_f32.to_radians(), EARTH_R_KM);
    for (x, y) in [(0.0, 0.0), (5_000.0, -3_200.0), (-12_345.0, 8_765.0)] {
        let px = tf.disc_km_to_screen_px(x, y);
        let (bx, by) = tf.screen_px_to_disc_km(px);
        assert!((bx - x).abs() < 0.05);
        assert!((by - y).abs() < 0.05);
    }

    let close_lod =
        compute_radar_lod_count(EARTH_R_KM, 1_500.0, 900.0, 45.0_f32.to_radians(), 6.0, 50_000);
    assert_eq!(close_lod, 50_000);
    let mid_lod =
        compute_radar_lod_count(EARTH_R_KM, 800_000.0, 900.0, 45.0_f32.to_radians(), 6.0, 50_000);
    assert!((1..50_000).contains(&mid_lod));
    assert_eq!(
        compute_radar_lod_count(EARTH_R_KM, 0.0, 900.0, 45.0_f32.to_radians(), 6.0, 50_000),
        0
    );
}

#[test]
fn range_rings_and_antipodal_fade_curves() {
    let earth_rings = radar_range_ring_radii_km(EARTH_ID, EARTH_R_KM);
    assert_near(earth_rings[0], 5_000.0, 1.0e-9);
    assert_near(earth_rings[1], 10_000.0, 1.0e-9);
    assert_near(earth_rings[2], 15_000.0, 1.0e-9);
    assert_near(earth_rings[3], PI * EARTH_R_KM, 1.0e-9);

    for (id, r) in [(MARS_ID, MARS_R_KM), (PHOBOS_ID, PHOBOS_R_KM)] {
        let disc_r = PI * r;
        let rings = radar_range_ring_radii_km(id, r);
        assert!((rings[0] - 0.25 * disc_r).abs() < 1.0e-9);
        assert!((rings[1] - 0.50 * disc_r).abs() < 1.0e-9);
        assert!((rings[2] - 0.75 * disc_r).abs() < 1.0e-9);
        assert!((rings[3] - disc_r).abs() < 1.0e-9);
    }

    assert!((radar_corridor_antipodal_alpha(170.0_f64.to_radians()) - 1.0).abs() < 1.0e-6);
    assert!((radar_corridor_antipodal_alpha(172.0_f64.to_radians()) - 1.0).abs() < 1.0e-6);
    let mid_corr = radar_corridor_antipodal_alpha(174.0_f64.to_radians());
    assert!(mid_corr > 0.4 && mid_corr < 0.6);
    assert!(radar_corridor_antipodal_alpha(176.0_f64.to_radians()).abs() < 1.0e-6);

    assert!((radar_icon_antipodal_alpha(178.0_f64.to_radians()) - 1.0).abs() < 1.0e-6);
    let mid_icon = radar_icon_antipodal_alpha(179.0_f64.to_radians());
    assert!(mid_icon > 0.4 && mid_icon < 0.6);
    assert!(radar_icon_antipodal_alpha(PI).abs() < 1.0e-6);
}

#[test]
fn zoom_clamps_across_earth_mars_and_phobos() {
    for (id, radius) in [
        (EARTH_ID, EARTH_R_KM),
        (MARS_ID, MARS_R_KM),
        (PHOBOS_ID, PHOBOS_R_KM),
    ] {
        let (min_km, max_km) = radar_extent_bounds_km(radius);
        assert!(min_km > 0.0 && min_km < max_km);
        assert!((max_km - PI * radius * RADAR_MAX_EXTENT_MULTIPLIER).abs() < 1.0e-9);

        let mut state = RadarViewState::new(id, radius);
        state.enter(id, radius, None, DVec3::X, radius * 4.0);
        let default_ext = PI * radius * RADAR_DEFAULT_EXTENT_MULTIPLIER;
        assert!((state.view_half_extent_km - default_ext).abs() < 1.0e-9);

        for _ in 0..200 {
            state.zoom_log(5.0);
        }
        assert!((state.view_half_extent_km - min_km).abs() < 1.0e-9);

        for _ in 0..200 {
            state.zoom_log(-5.0);
        }
        assert!((state.view_half_extent_km - max_km).abs() < 1.0e-9);
    }
}
