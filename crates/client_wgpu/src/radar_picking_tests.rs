use std::f64::consts::PI;

use glam::{DQuat, DVec3, Vec2};
use sim_core::{
    AstroNodeId, SurfaceNodeId, body_orientation, compute_progressive_lod_order,
    generate_fibonacci_lattice,
};
use sim_data::{EARTH_ID, MARS_ID, PHOBOS_ID, first_pass_solar_system};

use crate::camera::RteCamera;
use crate::picking::{PickBodyRef, PickConfig, PickTarget};
use crate::radar::{RadarScreenTransform, RadarViewState};
use crate::radar_picking::{
    nearest_surface_node, pick_radar_surface_node, select_initial_radar_center,
};
use crate::scene::{BodyCache, BodySnapshot};
use crate::spatial_grid::BodySpatialGrid;

const EARTH_R_KM: f64 = 6_371.0;
const PHOBOS_R_KM: f64 = 11.27;
const DENSE_NODES: u32 = 4_000;
const PHOBOS_NODES: u32 = 7;

struct TestLattice {
    pts: Vec<DVec3>,
    grid: BodySpatialGrid,
}

impl TestLattice {
    fn new(node_count: u32) -> Self {
        let pts = generate_fibonacci_lattice(node_count);
        let lod = compute_progressive_lod_order(&pts);
        let grid = BodySpatialGrid::from_lod_order(&pts, &lod);
        Self { pts, grid }
    }

    fn body_ref(&self, id: AstroNodeId, radius_km: f64, visible_lod_count: u32) -> PickBodyRef<'_> {
        PickBodyRef {
            id,
            center_km: DVec3::ZERO,
            radius_km,
            orientation: DQuat::IDENTITY,
            visible_lod_count,
            spatial_grid: &self.grid,
        }
    }
}

fn setup_radar_and_camera(
    body_id: AstroNodeId,
    radius_km: f64,
    center_node: Option<u32>,
    center_unit: DVec3,
    viewport: Vec2,
) -> (RadarViewState, RteCamera) {
    let mut radar = RadarViewState::new(body_id, radius_km);
    radar.enter(body_id, radius_km, center_node, center_unit, radius_km * 4.0);
    radar.unwrap_t = 1.0;
    let mut cam = RteCamera::for_body(body_id, radius_km * 4.0);
    cam.distance_km = radar.radar_distance_km(viewport, cam.fov_y_rad);
    (radar, cam)
}

fn project_node_px(
    unit_pos: DVec3,
    body_radius_km: f64,
    radar: &RadarViewState,
    camera: &RteCamera,
    viewport: Vec2,
) -> Vec2 {
    let tf = RadarScreenTransform::from_camera(camera, viewport, body_radius_km);
    let aeqd = radar.forward_aeqd(unit_pos, body_radius_km);
    tf.disc_km_to_screen_px(aeqd.x_km, aeqd.y_km)
}

fn brute_force_nearest(pts: &[DVec3], dir: DVec3) -> (u32, DVec3) {
    let (idx, &unit) = pts
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.dot(dir).total_cmp(&b.dot(dir)))
        .expect("non-empty lattice");
    (idx as u32, unit)
}

fn make_body_cache(body_id: AstroNodeId, node_count: u32) -> BodyCache {
    let node = first_pass_solar_system()
        .into_iter()
        .find(|n| n.id == body_id)
        .expect("body exists in catalog");
    let mut node_sized = node;
    node_sized.node_count = node_count;
    let unit_positions = generate_fibonacci_lattice(node_count);
    let lod_order = compute_progressive_lod_order(&unit_positions);
    let spatial_grid = BodySpatialGrid::from_lod_order(&unit_positions, &lod_order);
    let lod_unit_positions: Vec<DVec3> = lod_order
        .iter()
        .map(|&idx| unit_positions[idx as usize])
        .collect();
    let lod_unit_positions_f32 = lod_unit_positions.iter().map(|u| u.as_vec3()).collect();
    let lod_geo_rgb = vec![[1.0, 1.0, 1.0]; lod_order.len()];
    BodyCache {
        node: node_sized,
        unit_positions,
        lod_unit_positions,
        lod_unit_positions_f32,
        lod_node_indices: lod_order,
        lod_geo_rgb,
        spatial_grid,
        orbit_points_rel_km: Vec::new(),
    }
}

#[test]
fn center_pick_hits_p0() {
    let vp = Vec2::new(1280.0, 720.0);
    let lattice = TestLattice::new(DENSE_NODES);
    let p0 = lattice.pts[0];
    let (radar, cam) = setup_radar_and_camera(EARTH_ID, EARTH_R_KM, Some(0), p0, vp);
    let tf = RadarScreenTransform::from_camera(&cam, vp, EARTH_R_KM);
    let body = lattice.body_ref(EARTH_ID, EARTH_R_KM, DENSE_NODES);

    let hit = pick_radar_surface_node(tf.center_px, vp, &cam, &radar, &body, PickConfig::default());
    assert_eq!(
        hit,
        Some(PickTarget::SurfaceNode(SurfaceNodeId {
            body_id: EARTH_ID,
            node_index: 0,
        }))
    );
}

#[test]
fn mid_disc_pick_round_trips_forward_aeqd() {
    let vp = Vec2::new(1280.0, 720.0);
    let lattice = TestLattice::new(DENSE_NODES);
    let center_unit = lattice.pts[0];
    let (radar, cam) = setup_radar_and_camera(EARTH_ID, EARTH_R_KM, Some(0), center_unit, vp);
    let body = lattice.body_ref(EARTH_ID, EARTH_R_KM, DENSE_NODES);

    let target_dir = DVec3::new(0.57, 0.65, 0.50).normalize();
    let (target_idx, target_unit) = brute_force_nearest(&lattice.pts, target_dir);
    let theta_deg = radar.forward_aeqd(target_unit, EARTH_R_KM).theta_rad.to_degrees();
    assert!(theta_deg > 30.0 && theta_deg < 80.0, "got theta={theta_deg} deg");

    let cursor_px = project_node_px(target_unit, EARTH_R_KM, &radar, &cam, vp);
    let hit = pick_radar_surface_node(cursor_px, vp, &cam, &radar, &body, PickConfig::default());
    assert_eq!(
        hit,
        Some(PickTarget::SurfaceNode(SurfaceNodeId {
            body_id: EARTH_ID,
            node_index: target_idx,
        }))
    );
}

#[test]
fn far_hemisphere_pick_succeeds_beyond_90_degrees() {
    let vp = Vec2::new(1280.0, 720.0);
    let lattice = TestLattice::new(DENSE_NODES);
    let center_unit = lattice.pts[0];
    let (radar, cam) = setup_radar_and_camera(EARTH_ID, EARTH_R_KM, Some(0), center_unit, vp);
    let body = lattice.body_ref(EARTH_ID, EARTH_R_KM, DENSE_NODES);

    let (target_idx, target_unit) = lattice
        .pts
        .iter()
        .copied()
        .enumerate()
        .find(|(_, p)| {
            let deg = radar.forward_aeqd(*p, EARTH_R_KM).theta_rad.to_degrees();
            (125.0..=145.0).contains(&deg)
        })
        .map(|(i, p)| (i as u32, p))
        .expect("far-hemisphere node exists");
    assert!(center_unit.dot(target_unit) < 0.0);

    let cursor_px = project_node_px(target_unit, EARTH_R_KM, &radar, &cam, vp);
    let hit = pick_radar_surface_node(cursor_px, vp, &cam, &radar, &body, PickConfig::default());
    assert_eq!(
        hit,
        Some(PickTarget::SurfaceNode(SurfaceNodeId {
            body_id: EARTH_ID,
            node_index: target_idx,
        }))
    );
}

#[test]
fn near_rim_pick_succeeds_and_outside_rim_misses() {
    let vp = Vec2::new(1280.0, 720.0);
    let lattice = TestLattice::new(DENSE_NODES);
    let center_unit = lattice.pts[0];
    let (radar, cam) = setup_radar_and_camera(EARTH_ID, EARTH_R_KM, Some(0), center_unit, vp);
    let body = lattice.body_ref(EARTH_ID, EARTH_R_KM, DENSE_NODES);

    let (target_idx, target_unit) = lattice
        .pts
        .iter()
        .copied()
        .enumerate()
        .find(|(_, p)| {
            let deg = radar.forward_aeqd(*p, EARTH_R_KM).theta_rad.to_degrees();
            (170.0..=178.0).contains(&deg)
        })
        .map(|(i, p)| (i as u32, p))
        .expect("near-rim node exists");

    let cursor_px = project_node_px(target_unit, EARTH_R_KM, &radar, &cam, vp);
    let hit = pick_radar_surface_node(cursor_px, vp, &cam, &radar, &body, PickConfig::default());
    assert_eq!(
        hit,
        Some(PickTarget::SurfaceNode(SurfaceNodeId {
            body_id: EARTH_ID,
            node_index: target_idx,
        }))
    );

    // Cursor well beyond pi * R + margin must miss cleanly.
    let tf = RadarScreenTransform::from_camera(&cam, vp, EARTH_R_KM);
    let config = PickConfig::default();
    let outside_px = Vec2::new(
        tf.center_px.x + tf.disc_radius_px as f32 + config.pick_radius_px + config.limb_margin_px + 25.0,
        tf.center_px.y,
    );
    assert_eq!(
        pick_radar_surface_node(outside_px, vp, &cam, &radar, &body, config),
        None
    );

    // Single node at 179 deg remains pickable from just outside the mathematical rim.
    let (u, _v, c) = radar.basis_uvc();
    let theta_rim = 179.0_f64.to_radians();
    let rim_unit = (theta_rim.cos() * c + theta_rim.sin() * u).normalize();
    let rim_grid = BodySpatialGrid::from_lod_order(&[rim_unit], &[0]);
    let rim_body = PickBodyRef {
        id: EARTH_ID,
        center_km: DVec3::ZERO,
        radius_km: EARTH_R_KM,
        orientation: DQuat::IDENTITY,
        visible_lod_count: 1,
        spatial_grid: &rim_grid,
    };
    let just_outside_px = tf.disc_km_to_screen_px((PI + 0.02) * EARTH_R_KM, 0.0);
    assert_eq!(
        pick_radar_surface_node(just_outside_px, vp, &cam, &radar, &rim_body, config),
        Some(PickTarget::SurfaceNode(SurfaceNodeId {
            body_id: EARTH_ID,
            node_index: 0,
        }))
    );
}

#[test]
fn zoomed_in_regional_pick_hits_target_node() {
    let vp = Vec2::new(1280.0, 720.0);
    let lattice = TestLattice::new(DENSE_NODES);
    let center_unit = lattice.pts[0];
    let (mut radar, mut cam) =
        setup_radar_and_camera(EARTH_ID, EARTH_R_KM, Some(0), center_unit, vp);
    for _ in 0..16 {
        radar.zoom_log(1.0);
    }
    cam.distance_km = radar.radar_distance_km(vp, cam.fov_y_rad);
    let body = lattice.body_ref(EARTH_ID, EARTH_R_KM, DENSE_NODES);

    let (target_idx, target_unit) = lattice
        .pts
        .iter()
        .copied()
        .enumerate()
        .find(|(_, p)| {
            let deg = radar.forward_aeqd(*p, EARTH_R_KM).theta_rad.to_degrees();
            (4.0..=8.0).contains(&deg)
        })
        .map(|(i, p)| (i as u32, p))
        .expect("regional node exists");

    let cursor_px = project_node_px(target_unit, EARTH_R_KM, &radar, &cam, vp);
    let hit = pick_radar_surface_node(cursor_px, vp, &cam, &radar, &body, PickConfig::default());
    assert_eq!(
        hit,
        Some(PickTarget::SurfaceNode(SurfaceNodeId {
            body_id: EARTH_ID,
            node_index: target_idx,
        }))
    );
}

#[test]
fn tiny_body_phobos_seven_node_lattice_picks_all_nodes() {
    let vp = Vec2::new(1280.0, 720.0);
    let lattice = TestLattice::new(PHOBOS_NODES);
    let (radar, cam) = setup_radar_and_camera(PHOBOS_ID, PHOBOS_R_KM, Some(0), lattice.pts[0], vp);
    let body = lattice.body_ref(PHOBOS_ID, PHOBOS_R_KM, PHOBOS_NODES);

    for (idx, &unit_pos) in lattice.pts.iter().enumerate() {
        let cursor_px = project_node_px(unit_pos, PHOBOS_R_KM, &radar, &cam, vp);
        let hit = pick_radar_surface_node(cursor_px, vp, &cam, &radar, &body, PickConfig::default());
        assert_eq!(
            hit,
            Some(PickTarget::SurfaceNode(SurfaceNodeId {
                body_id: PHOBOS_ID,
                node_index: idx as u32,
            }))
        );
    }
}

#[test]
fn guards_and_lod_visibility_filter_are_respected() {
    let vp = Vec2::new(1280.0, 720.0);
    let pts = vec![DVec3::Z, DVec3::X];
    let grid = BodySpatialGrid::from_lod_order(&pts, &[0, 1]);
    let (radar, cam) = setup_radar_and_camera(EARTH_ID, EARTH_R_KM, Some(1), DVec3::X, vp);
    let tf = RadarScreenTransform::from_camera(&cam, vp, EARTH_R_KM);
    let cfg = PickConfig::default();

    let hidden = PickBodyRef {
        id: EARTH_ID,
        center_km: DVec3::ZERO,
        radius_km: EARTH_R_KM,
        orientation: DQuat::IDENTITY,
        visible_lod_count: 1,
        spatial_grid: &grid,
    };
    assert_eq!(pick_radar_surface_node(tf.center_px, vp, &cam, &radar, &hidden, cfg), None);

    let zero_lod = PickBodyRef {
        visible_lod_count: 0,
        ..hidden
    };
    assert_eq!(pick_radar_surface_node(tf.center_px, vp, &cam, &radar, &zero_lod, cfg), None);

    let zero_radius = PickBodyRef {
        radius_km: 0.0,
        visible_lod_count: 2,
        ..hidden
    };
    assert_eq!(pick_radar_surface_node(tf.center_px, vp, &cam, &radar, &zero_radius, cfg), None);

    let visible = PickBodyRef {
        visible_lod_count: 2,
        ..hidden
    };
    assert_eq!(
        pick_radar_surface_node(tf.center_px, vp, &cam, &radar, &visible, cfg),
        Some(PickTarget::SurfaceNode(SurfaceNodeId {
            body_id: EARTH_ID,
            node_index: 1,
        }))
    );
}

#[test]
fn nearest_surface_node_matches_brute_force_on_dense_and_tiny_lattices() {
    let probes = [
        DVec3::X,
        -DVec3::X,
        DVec3::Z,
        -DVec3::Z,
        DVec3::new(1.0, 1.0, 1.0).normalize(),
        DVec3::new(-0.4, 0.8, -0.45).normalize(),
    ];

    let dense = TestLattice::new(DENSE_NODES);
    for dir in probes {
        let expected = brute_force_nearest(&dense.pts, dir);
        let actual = nearest_surface_node(dir, &dense.grid, DENSE_NODES).expect("dense hit");
        assert_eq!(
            actual.0,
            expected.0,
            "dir={dir:?} actual=({}, dot={:.16}, pos={:?}) expected=({}, dot={:.16}, pos={:?})",
            actual.0,
            actual.1.dot(dir),
            actual.1,
            expected.0,
            expected.1.dot(dir),
            expected.1,
        );
        assert!((actual.1 - expected.1).length() < 1.0e-12);
    }

    let phobos = TestLattice::new(PHOBOS_NODES);
    for dir in probes {
        let expected = brute_force_nearest(&phobos.pts, dir);
        let actual = nearest_surface_node(dir, &phobos.grid, PHOBOS_NODES).expect("phobos hit");
        assert_eq!(actual.0, expected.0);
        assert!((actual.1 - expected.1).length() < 1.0e-12);
    }

    assert_eq!(nearest_surface_node(DVec3::ZERO, &dense.grid, DENSE_NODES), None);
    assert_eq!(nearest_surface_node(DVec3::NAN, &dense.grid, DENSE_NODES), None);
    assert_eq!(nearest_surface_node(DVec3::X, &dense.grid, 0), None);
}

#[test]
fn nearest_surface_node_matches_brute_force_at_all_eight_cube_corners() {
    let dense = TestLattice::new(DENSE_NODES);
    for sx in [-1.0_f64, 1.0] {
        for sy in [-1.0_f64, 1.0] {
            for sz in [-1.0_f64, 1.0] {
                let dir = DVec3::new(sx, sy, sz).normalize();
                let expected = brute_force_nearest(&dense.pts, dir);
                let actual =
                    nearest_surface_node(dir, &dense.grid, DENSE_NODES).expect("corner hit");
                assert_eq!(actual.0, expected.0, "mismatch at corner ({sx}, {sy}, {sz})");
                assert!((actual.1 - expected.1).length() < 1.0e-12);
            }
        }
    }
}

#[test]
fn select_initial_radar_center_prioritizes_same_body_selection_and_handles_rotation() {
    let body = make_body_cache(EARTH_ID, 2_000);
    let orientation = body_orientation(0.41, 1.35);
    let heliocentric_km = DVec3::new(1.5e8, -2.0e7, 5.0e5);
    let snap = BodySnapshot {
        id: EARTH_ID,
        heliocentric_km,
        velocity_km_s: DVec3::ZERO,
        spin_angle_rad: 1.35,
        orientation,
        visible_lod_count: 2_000,
    };
    let eye_km = heliocentric_km + DVec3::new(18_000.0, 9_000.0, -6_000.0);

    // Same-body selected node overrides the sub-camera side.
    let chosen_idx = 42_u32;
    let same_body = PickTarget::SurfaceNode(SurfaceNodeId {
        body_id: EARTH_ID,
        node_index: chosen_idx,
    });
    let (idx_sel, unit_sel) = select_initial_radar_center(Some(same_body), &body, &snap, eye_km);
    assert_eq!(idx_sel, Some(chosen_idx));
    assert!((unit_sel - body.unit_positions[chosen_idx as usize].normalize()).length() < 1.0e-12);

    // Expected sub-camera fallback under rotated orientation.
    let sub_cam_local = (orientation.conjugate() * (eye_km - heliocentric_km)).normalize();
    let expected = brute_force_nearest(&body.unit_positions, sub_cam_local);

    // Different-body selection falls back to sub-camera direction.
    let other_body = PickTarget::SurfaceNode(SurfaceNodeId {
        body_id: MARS_ID,
        node_index: chosen_idx,
    });
    let (idx_other, unit_other) =
        select_initial_radar_center(Some(other_body), &body, &snap, eye_km);
    assert_eq!(idx_other, Some(expected.0));
    assert!((unit_other - expected.1).length() < 1.0e-12);

    // None selection also falls back to rotated sub-camera direction.
    let (idx_none, unit_none) = select_initial_radar_center(None, &body, &snap, eye_km);
    assert_eq!(idx_none, Some(expected.0));
    assert!((unit_none - expected.1).length() < 1.0e-12);

    // Degenerate eye == body center falls back to +X local direction.
    let expected_x = brute_force_nearest(&body.unit_positions, DVec3::X);
    let (idx_deg, unit_deg) = select_initial_radar_center(None, &body, &snap, heliocentric_km);
    assert_eq!(idx_deg, Some(expected_x.0));
    assert!((unit_deg - expected_x.1).length() < 1.0e-12);
}
