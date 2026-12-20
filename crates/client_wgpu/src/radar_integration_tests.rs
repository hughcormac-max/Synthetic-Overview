//! Phase 3 integration tests verifying Radar Mode parity, draw-list invariants,
//! multi-body scaling, inverse-AEQD picking round-trips, and `ClientApp` controls.

use std::f64::consts::PI;

use glam::{DQuat, DVec3, Vec2, Vec3};
use sim_core::{
    ChokepointId, ChokepointKind, ChokepointStatus, CorridorId, SurfaceNodeId, TelemetryLens,
    TransportMode,
};
use sim_data::{EARTH_ID, MARS_ID, PHOBOS_ID};
use winit::keyboard::KeyCode;

use crate::app::ClientApp;
use crate::camera::RteCamera;
use crate::hud::HudActions;
use crate::logistics_cache::{CachedChokepoint, CachedCorridor};
use crate::picking::{PickBodyRef, PickConfig, PickTarget};
use crate::radar::{
    CompassNorth, RADAR_CORRIDOR_FADE_END_DEG, RADAR_CORRIDOR_FADE_START_DEG,
    RADAR_MORPH_DURATION_SEC, RADAR_NORTH_SLERP_DURATION_SEC, RadarScreenTransform,
    RadarViewState, compute_radar_lod_count, radar_range_ring_radii_km,
};
use crate::radar_picking::pick_radar_surface_node;
use crate::radar_render::append_radar_range_rings;
use crate::renderer::{
    FrameDrawLists, ICON_KIND_CHOKEPOINT, ICON_KIND_MOON, ICON_KIND_PLANET, ICON_KIND_STAR,
    IconInstance, PointInstance,
};
use crate::overlay_state::OverlayState;
use crate::scene::SceneState;
use crate::scene_render::{OverlayVisibility, build_draw_lists, build_draw_lists_with_radar};

const ALL_LENSES: [TelemetryLens; 3] = [
    TelemetryLens::Geography,
    TelemetryLens::Potential,
    TelemetryLens::DarkNeutral,
];

const TEST_VP: Vec2 = Vec2::new(1440.0, 900.0);

fn assert_points_eq(a: &[PointInstance], b: &[PointInstance]) {
    assert_eq!(a.len(), b.len(), "point instance count mismatch");
    for (i, (pa, pb)) in a.iter().zip(b.iter()).enumerate() {
        assert_eq!(pa.node_id, pb.node_id, "point[{i}] node_id mismatch");
        assert_eq!(
            pa.size_px.to_bits(),
            pb.size_px.to_bits(),
            "point[{i}] size_px mismatch"
        );
        for k in 0..3 {
            assert_eq!(
                pa.pos_rte[k].to_bits(),
                pb.pos_rte[k].to_bits(),
                "point[{i}] pos_rte[{k}] mismatch"
            );
            assert_eq!(
                pa.normal_world[k].to_bits(),
                pb.normal_world[k].to_bits(),
                "point[{i}] normal_world[{k}] mismatch"
            );
        }
        for k in 0..4 {
            assert_eq!(
                pa.color_rgba[k].to_bits(),
                pb.color_rgba[k].to_bits(),
                "point[{i}] color_rgba[{k}] mismatch"
            );
        }
    }
}

#[allow(clippy::used_underscore_binding)]
fn assert_icons_eq(a: &[IconInstance], b: &[IconInstance]) {
    assert_eq!(a.len(), b.len(), "icon instance count mismatch");
    for (i, (ia, ib)) in a.iter().zip(b.iter()).enumerate() {
        assert_eq!(ia.kind, ib.kind, "icon[{i}] kind mismatch");
        assert_eq!(ia.flags, ib.flags, "icon[{i}] flags mismatch");
        assert_eq!(ia._pad, ib._pad, "icon[{i}] _pad mismatch");
        assert_eq!(
            ia.size_px.to_bits(),
            ib.size_px.to_bits(),
            "icon[{i}] size_px mismatch"
        );
        for k in 0..3 {
            assert_eq!(
                ia.pos_rte[k].to_bits(),
                ib.pos_rte[k].to_bits(),
                "icon[{i}] pos_rte[{k}] mismatch"
            );
        }
        for k in 0..4 {
            assert_eq!(
                ia.color_rgba[k].to_bits(),
                ib.color_rgba[k].to_bits(),
                "icon[{i}] color_rgba[{k}] mismatch"
            );
        }
    }
}

fn assert_draw_lists_bit_exact(a: &FrameDrawLists, b: &FrameDrawLists) {
    assert_eq!(a.occluders.len(), b.occluders.len(), "occluder count mismatch");
    for (i, (oa, ob)) in a.occluders.iter().zip(b.occluders.iter()).enumerate() {
        assert_eq!(
            oa.radius_km.to_bits(),
            ob.radius_km.to_bits(),
            "occluder[{i}] radius_km mismatch"
        );
        for k in 0..3 {
            assert_eq!(
                oa.center_rte[k].to_bits(),
                ob.center_rte[k].to_bits(),
                "occluder[{i}] center_rte[{k}] mismatch"
            );
        }
    }
    for col in 0..4 {
        for row in 0..4 {
            assert_eq!(
                a.camera_uniform.view_proj[col][row].to_bits(),
                b.camera_uniform.view_proj[col][row].to_bits(),
                "camera_uniform.view_proj[{col}][{row}] mismatch"
            );
        }
    }
    assert_eq!(
        a.camera_uniform.viewport_px[0].to_bits(),
        b.camera_uniform.viewport_px[0].to_bits()
    );
    assert_eq!(
        a.camera_uniform.viewport_px[1].to_bits(),
        b.camera_uniform.viewport_px[1].to_bits()
    );
    assert_points_eq(&a.points, &b.points);
    assert_icons_eq(&a.icons, &b.icons);
}

fn make_full_radar(body_id: sim_core::AstroNodeId, radius_km: f64, center: DVec3) -> RadarViewState {
    let mut radar = RadarViewState::new(body_id, radius_km);
    radar.enter(body_id, radius_km, Some(0), center, radius_km * 3.5);
    radar.unwrap_t = 1.0;
    radar
}

fn expected_range_ring_count(body_id: sim_core::AstroNodeId, radius_km: f64) -> usize {
    let mut pts = Vec::new();
    let cam = RteCamera::for_body(body_id, radius_km * 4.0);
    let radar = make_full_radar(body_id, radius_km, DVec3::X);
    let ctx = crate::radar_render::RadarRenderContext {
        radar: &radar,
        morph: 1.0,
        basis: cam.basis(),
        focus_pos_km: cam.focus_pos_km,
        eye_km: cam.eye_pos_km(),
    };
    append_radar_range_rings(&mut pts, &ctx, body_id, radius_km);
    pts.len()
}

fn mean_abs_rgb_diff(a: &[PointInstance], b: &[PointInstance]) -> f64 {
    assert_eq!(a.len(), b.len());
    let mut sum = 0.0_f64;
    let mut n = 0usize;
    for (pa, pb) in a.iter().zip(b.iter()) {
        for k in 0..3 {
            sum += f64::from((pa.color_rgba[k] - pb.color_rgba[k]).abs());
            n += 1;
        }
    }
    if n == 0 { 0.0 } else { sum / n as f64 }
}

fn step_until(app: &mut ClientApp, total_sec: f64) {
    let steps = (total_sec / 0.02).ceil() as usize;
    let dt = total_sec / steps as f64;
    for _ in 0..steps {
        app.step_radar(dt);
    }
}

fn disc_radius_from_rte(pos_rte: [f32; 3], focus_pos_km: DVec3, eye_km: DVec3) -> f64 {
    let world_offset = (Vec3::from(pos_rte).as_dvec3() + eye_km) - focus_pos_km;
    world_offset.length()
}

fn assert_all_finite_and_flat_normals(lists: &FrameDrawLists) {
    for (i, p) in lists.points.iter().enumerate() {
        assert!(p.pos_rte.iter().all(|v| v.is_finite()), "non-finite point[{i}]");
        let n_len = Vec3::from(p.normal_world).length();
        assert!(n_len < 0.5, "point[{i}] retains 3D normal length {n_len}");
    }
    for (i, icon) in lists.icons.iter().enumerate() {
        assert!(icon.pos_rte.iter().all(|v| v.is_finite()), "non-finite icon[{i}]");
    }
}

#[test]
fn disengaged_radar_matches_3d_draw_lists_bit_for_bit_across_all_lenses() {
    let mut scene = SceneState::new();
    let (earth_pos, earth_r) = scene.body_pos_and_radius(EARTH_ID).expect("earth");
    let mut cam = RteCamera::for_body(EARTH_ID, RteCamera::default_distance_for_radius(earth_r));
    cam.focus_pos_km = earth_pos;
    let inactive_radar = RadarViewState::new(EARTH_ID, earth_r);
    assert!(!inactive_radar.is_engaged());
    assert_eq!(inactive_radar.unwrap_t.to_bits(), 0.0_f64.to_bits());

    scene.update_lod_counts(&cam, TEST_VP);
    let baseline_lods: Vec<u32> = scene.snapshots.iter().map(|s| s.visible_lod_count).collect();
    scene.update_lod_counts_with_radar(&cam, TEST_VP, Some(&inactive_radar));
    let radar_lods: Vec<u32> = scene.snapshots.iter().map(|s| s.visible_lod_count).collect();
    assert_eq!(baseline_lods, radar_lods);

    let selected = Some(PickTarget::SurfaceNode(SurfaceNodeId {
        body_id: EARTH_ID,
        node_index: 0,
    }));
    let overlays = OverlayVisibility::default();
    let overlay_state = OverlayState::default();
    for lens in ALL_LENSES {
        let base = build_draw_lists(&scene, &cam, TEST_VP, lens, overlays, None, selected);
        let with_radar = build_draw_lists_with_radar(
            &scene,
            &cam,
            TEST_VP,
            lens,
            &overlay_state,
            None,
            selected,
            Some(&inactive_radar),
        );
        assert_draw_lists_bit_exact(&base, &with_radar);
    }
}

#[test]
fn full_radar_invariants_occluders_normals_lenses_rings_and_isolation() {
    let mut scene = SceneState::new();
    let earth_idx = scene.index_of(EARTH_ID).expect("earth");
    let (earth_pos, earth_r) = scene.body_pos_and_radius(EARTH_ID).expect("earth");
    let radar = make_full_radar(EARTH_ID, earth_r, scene.bodies[earth_idx].unit_positions[0]);
    let mut cam = RteCamera::for_body(EARTH_ID, radar.radar_distance_km(TEST_VP, 0.75));
    cam.focus_pos_km = earth_pos;
    cam.distance_km = radar.radar_distance_km(TEST_VP, cam.fov_y_rad);
    scene.update_lod_counts_with_radar(&cam, TEST_VP, Some(&radar));
    let earth_lod = scene.snapshots[earth_idx].visible_lod_count as usize;
    assert!(earth_lod > 0);

    let no_overlays = OverlayState {
        show_logistics: false,
        show_chokepoints: false,
        ..OverlayState::default()
    };
    let mut lens_lists = Vec::new();
    for lens in ALL_LENSES {
        let lists = build_draw_lists_with_radar(
            &scene, &cam, TEST_VP, lens, &no_overlays, None, None, Some(&radar),
        );
        assert!(lists.occluders.is_empty(), "Pass 1 occluders must be empty in radar");
        assert_all_finite_and_flat_normals(&lists);
        assert!(
            lists.icons.iter().all(|i| {
                !matches!(i.kind, ICON_KIND_STAR | ICON_KIND_PLANET | ICON_KIND_MOON)
            }),
            "distant solar system beacons must be omitted when fully unwrapped"
        );
        let ring_count = expected_range_ring_count(EARTH_ID, earth_r);
        assert_eq!(
            lists.points.len(),
            earth_lod + ring_count,
            "fully unwrapped draw list must contain only focused surface nodes and 4 range rings"
        );
        let ring_radii = radar_range_ring_radii_km(EARTH_ID, earth_r);
        let ring_pts = &lists.points[earth_lod..];
        let eye_km = cam.eye_pos_km();
        let mut ring_hits = [0usize; 4];
        for pt in ring_pts {
            let r_km = disc_radius_from_rte(pt.pos_rte, earth_pos, eye_km);
            let matched = ring_radii
                .iter()
                .position(|&expected| (r_km - expected).abs() < 25.0)
                .expect("ring dot must lie on one of the 4 expected radii");
            ring_hits[matched] += 1;
        }
        assert!(
            ring_hits.iter().all(|&c| c >= 120),
            "expected all 4 concentric range rings, got counts {ring_hits:?}"
        );
        lens_lists.push(lists);
    }

    for i in 0..ALL_LENSES.len() {
        for j in (i + 1)..ALL_LENSES.len() {
            let diff = mean_abs_rgb_diff(
                &lens_lists[i].points[..earth_lod],
                &lens_lists[j].points[..earth_lod],
            );
            assert!(
                diff > 0.025,
                "lenses {:?} and {:?} must be distinct (mean diff {diff:.4})",
                ALL_LENSES[i],
                ALL_LENSES[j]
            );
        }
    }
}

#[test]
fn full_radar_fades_antipodal_corridors_and_culls_past_176_deg() {
    let mut scene = SceneState::new();
    let earth_idx = scene.index_of(EARTH_ID).expect("earth");
    let (earth_pos, earth_r) = scene.body_pos_and_radius(EARTH_ID).expect("earth");
    let radar = make_full_radar(EARTH_ID, earth_r, DVec3::X);
    let mut cam = RteCamera::for_body(EARTH_ID, radar.radar_distance_km(TEST_VP, 0.75));
    cam.focus_pos_km = earth_pos;
    cam.yaw_rad = 0.0;
    cam.pitch_rad = 0.0;
    cam.distance_km = radar.radar_distance_km(TEST_VP, cam.fov_y_rad);
    scene.update_lod_counts_with_radar(&cam, TEST_VP, Some(&radar));

    let base_idx = scene.bodies[earth_idx].unit_positions.len() as u32;
    for deg in [169.0_f64, 173.0, 175.0, 177.0, 180.0] {
        let a = deg.to_radians();
        scene.bodies[earth_idx]
            .unit_positions
            .push(DVec3::new(a.cos(), a.sin(), 0.0).normalize());
    }
    scene.earth_telemetry.logistics.corridors = vec![CachedCorridor {
        id: CorridorId(9_999),
        mode: TransportMode::Rail,
        origin_node: base_idx,
        dest_node: base_idx + 4,
        path_nodes: vec![base_idx, base_idx + 1, base_idx + 2, base_idx + 3, base_idx + 4],
        distance_km: 1_200.0,
        delay_days: 0,
        in_transit_kt: 10.0,
        flows: Vec::new(),
    }];
    let no_ov = OverlayState {
        show_logistics: false,
        show_chokepoints: false,
        ..OverlayState::default()
    };
    let corr_only = OverlayState {
        show_logistics: true,
        show_chokepoints: false,
        ..OverlayState::default()
    };
    let base_radar = build_draw_lists_with_radar(
        &scene, &cam, TEST_VP, TelemetryLens::Geography, &no_ov, None, None, Some(&radar),
    );
    let with_corr = build_draw_lists_with_radar(
        &scene, &cam, TEST_VP, TelemetryLens::Geography, &corr_only, None, None, Some(&radar),
    );
    let corr_dots = &with_corr.points[base_radar.points.len()..];
    assert!(!corr_dots.is_empty(), "corridor dots before 176 deg must render");
    assert!(corr_dots.iter().all(|p| Vec3::from(p.normal_world).length() < 0.5));
    let eye_km = cam.eye_pos_km();
    let fade_start_r = earth_r * RADAR_CORRIDOR_FADE_START_DEG.to_radians();
    let fade_end_r = earth_r * RADAR_CORRIDOR_FADE_END_DEG.to_radians();
    let mut saw_mid_fade = false;
    let mut full_alpha = 0.0_f32;
    for pt in corr_dots {
        let r_km = disc_radius_from_rte(pt.pos_rte, earth_pos, eye_km);
        assert!(
            r_km < fade_end_r,
            "corridor dot at radius {r_km:.1} km must be culled beyond {fade_end_r:.1} km"
        );
        if r_km < fade_start_r {
            full_alpha = full_alpha.max(pt.color_rgba[3]);
        } else {
            saw_mid_fade = true;
        }
    }
    assert!(saw_mid_fade, "corridor dots in 172..176 deg fade band should be emitted");
    assert!(
        corr_dots
            .iter()
            .filter(|pt| disc_radius_from_rte(pt.pos_rte, earth_pos, eye_km) > fade_start_r)
            .all(|pt| pt.color_rgba[3] < full_alpha),
        "fade-band corridor dots must attenuate below full alpha"
    );
}

#[test]
fn full_radar_reveals_back_hemisphere_chokepoint_culled_in_3d() {
    let mut scene = SceneState::new();
    let earth_idx = scene.index_of(EARTH_ID).expect("earth");
    let (earth_pos, earth_r) = scene.body_pos_and_radius(EARTH_ID).expect("earth");
    let radar = make_full_radar(EARTH_ID, earth_r, DVec3::X);
    let mut cam = RteCamera::for_body(EARTH_ID, radar.radar_distance_km(TEST_VP, 0.75));
    cam.focus_pos_km = earth_pos;
    cam.yaw_rad = 0.0;
    cam.pitch_rad = 0.0;
    cam.distance_km = radar.radar_distance_km(TEST_VP, cam.fov_y_rad);
    scene.update_lod_counts_with_radar(&cam, TEST_VP, Some(&radar));

    let eye_km = cam.eye_pos_km();
    let anti_local = (scene.snapshots[earth_idx].orientation.conjugate()
        * (earth_pos - eye_km).normalize())
    .normalize();
    // Place firmly on the back hemisphere (~150 deg from eye) rather than the exact 180 deg antipode.
    let ref_axis = if anti_local.z.abs() < 0.9 { DVec3::Z } else { DVec3::Y };
    let back_local = (DQuat::from_axis_angle(ref_axis, 0.52) * anti_local).normalize();
    let n_world = scene.snapshots[earth_idx].orientation * back_local;
    let world_pos = earth_pos + n_world * (earth_r * 1.006);
    assert!(n_world.dot(eye_km - world_pos) < 0.0, "chokepoint must be on back hemisphere");
    scene.earth_telemetry.logistics.chokepoints = vec![CachedChokepoint {
        id: ChokepointId(9_999),
        slug: "far_side_test".to_owned(),
        anchor_lat_deg: 0.0,
        anchor_lon_deg: 180.0,
        unit_pos: back_local,
        kind: ChokepointKind::Strait,
        status: ChokepointStatus::Open,
        sovereign_orgs: Vec::new(),
        resolved_edge: (0, 1),
    }];
    scene.earth_telemetry.logistics.stalled_cargo.clear();

    let choke_only = OverlayVisibility {
        show_corridors: false,
        show_chokepoints: true,
    };
    let choke_only_state = OverlayState {
        show_logistics: false,
        show_chokepoints: true,
        ..OverlayState::default()
    };
    let choke_3d = build_draw_lists(
        &scene, &cam, TEST_VP, TelemetryLens::Geography, choke_only, None, None,
    );
    assert_eq!(
        choke_3d.icons.iter().filter(|i| i.kind == ICON_KIND_CHOKEPOINT).count(),
        0,
        "back-hemisphere chokepoint must be culled in 3D mode"
    );
    let choke_radar = build_draw_lists_with_radar(
        &scene, &cam, TEST_VP, TelemetryLens::Geography, &choke_only_state, None, None, Some(&radar),
    );
    assert_eq!(
        choke_radar.icons.iter().filter(|i| i.kind == ICON_KIND_CHOKEPOINT).count(),
        1,
        "back-hemisphere chokepoint must be visible in Radar Mode"
    );
}

#[test]
fn multi_body_generality_earth_mars_and_phobos() {
    let mut app = ClientApp::new();
    app.enter_radar();
    step_until(&mut app, RADAR_MORPH_DURATION_SEC + 0.05);

    for (body_id, expected_nodes) in [(EARTH_ID, 32_000_u32), (MARS_ID, 12_000), (PHOBOS_ID, 7)] {
        app.focus_body(body_id, true);
        let idx = app.scene.index_of(body_id).expect("body exists");
        let body_r = app.scene.bodies[idx].node.radius_km;
        assert_eq!(app.radar.body_id, body_id);
        assert_eq!(app.radar.body_radius_km.to_bits(), body_r.to_bits());
        assert_eq!(app.scene.bodies[idx].node.node_count, expected_nodes);

        let radii = radar_range_ring_radii_km(body_id, body_r);
        let disc_r = PI * body_r;
        if body_id == EARTH_ID {
            assert_eq!(radii[0].to_bits(), 5_000.0_f64.to_bits());
            assert_eq!(radii[1].to_bits(), 10_000.0_f64.to_bits());
            assert_eq!(radii[2].to_bits(), 15_000.0_f64.to_bits());
            assert!((radii[3] - disc_r).abs() < 1.0e-6);
        } else {
            assert!((radii[0] - 0.25 * disc_r).abs() < 1.0e-6);
            assert!((radii[1] - 0.50 * disc_r).abs() < 1.0e-6);
            assert!((radii[2] - 0.75 * disc_r).abs() < 1.0e-6);
            assert!((radii[3] - disc_r).abs() < 1.0e-6);
        }

        // Verify valid positive LOD even when camera_distance_km < body_radius_km.
        let close_lod = compute_radar_lod_count(
            body_r,
            body_r * 0.5,
            TEST_VP.y,
            app.camera.fov_y_rad,
            crate::camera::DEFAULT_MIN_SPACING_PX,
            expected_nodes,
        );
        assert!(close_lod > 0 && close_lod <= expected_nodes);

        app.scene
            .update_lod_counts_with_radar(&app.camera, TEST_VP, Some(&app.radar));
        assert!(app.scene.snapshots[idx].visible_lod_count > 0);

        let default_ov = OverlayState::default();
        let lists = build_draw_lists_with_radar(
            &app.scene,
            &app.camera,
            TEST_VP,
            TelemetryLens::Geography,
            &default_ov,
            None,
            None,
            Some(&app.radar),
        );
        assert!(lists.occluders.is_empty());
        assert_all_finite_and_flat_normals(&lists);
    }
}

#[test]
fn inverse_aeqd_picking_round_trip_front_far_and_zoomed_in() {
    let mut app = ClientApp::new();
    let earth_idx = app.scene.index_of(EARTH_ID).expect("earth");
    app.enter_radar();
    step_until(&mut app, RADAR_MORPH_DURATION_SEC + 0.05);
    let earth_r = app.scene.bodies[earth_idx].node.radius_km;
    let center_unit = app.radar.center_unit();
    let eye_dir = (app.camera.eye_pos_km() - app.scene.snapshots[earth_idx].heliocentric_km)
        .normalize();
    let body_orient = app.scene.snapshots[earth_idx].orientation;

    app.scene
        .update_lod_counts_with_radar(&app.camera, TEST_VP, Some(&app.radar));
    let vis_count = app.scene.snapshots[earth_idx].visible_lod_count;
    let body = &app.scene.bodies[earth_idx];
    let snap = &app.scene.snapshots[earth_idx];

    let front_rank = (0..vis_count as usize)
        .find(|&r| {
            let u = body.lod_unit_positions[r];
            u.dot(center_unit) > 0.7 && (body_orient * u).dot(eye_dir) > 0.3
        })
        .expect("front hemisphere node");
    let far_rank = (0..vis_count as usize)
        .find(|&r| {
            let u = body.lod_unit_positions[r];
            u.dot(center_unit) < -0.5 && (body_orient * u).dot(eye_dir) < -0.3
        })
        .expect("far hemisphere node");

    let tf = RadarScreenTransform::from_camera(&app.camera, TEST_VP, earth_r);
    let body_ref = PickBodyRef {
        id: snap.id,
        center_km: snap.heliocentric_km,
        radius_km: earth_r,
        orientation: snap.orientation,
        visible_lod_count: vis_count,
        spatial_grid: &body.spatial_grid,
    };

    for rank in [front_rank, far_rank] {
        let node_idx = body.lod_node_indices[rank];
        let aeqd = app.radar.forward_aeqd(body.unit_positions[node_idx as usize], earth_r);
        let px = tf.disc_km_to_screen_px(aeqd.x_km, aeqd.y_km);
        let picked = pick_radar_surface_node(px, TEST_VP, &app.camera, &app.radar, &body_ref, PickConfig::default());
        assert_eq!(
            picked,
            Some(PickTarget::SurfaceNode(SurfaceNodeId {
                body_id: EARTH_ID,
                node_index: node_idx,
            }))
        );
    }

    // Zoomed-in pick centered on front_rank node.
    let zoom_node_idx = body.lod_node_indices[front_rank];
    let zoom_unit = body.unit_positions[zoom_node_idx as usize];
    app.radar
        .recenter_body(EARTH_ID, earth_r, Some(zoom_node_idx), zoom_unit);
    app.radar.zoom_log(8.0);
    app.step_radar(0.016);
    app.scene
        .update_lod_counts_with_radar(&app.camera, TEST_VP, Some(&app.radar));
    let zoom_snap = &app.scene.snapshots[earth_idx];
    let zoom_ref = PickBodyRef {
        id: zoom_snap.id,
        center_km: zoom_snap.heliocentric_km,
        radius_km: earth_r,
        orientation: zoom_snap.orientation,
        visible_lod_count: zoom_snap.visible_lod_count,
        spatial_grid: &app.scene.bodies[earth_idx].spatial_grid,
    };
    let zoom_tf = RadarScreenTransform::from_camera(&app.camera, TEST_VP, earth_r);
    let picked_zoom = pick_radar_surface_node(
        zoom_tf.center_px,
        TEST_VP,
        &app.camera,
        &app.radar,
        &zoom_ref,
        PickConfig::default(),
    );
    assert_eq!(
        picked_zoom,
        Some(PickTarget::SurfaceNode(SurfaceNodeId {
            body_id: EARTH_ID,
            node_index: zoom_node_idx,
        }))
    );
}

#[test]
fn client_app_hotkeys_hud_actions_and_mid_exit_reentry_preserve_saved_distance() {
    let mut app = ClientApp::new();
    let initial_3d_dist = app.camera.distance_km;
    let initial_body = app.camera.focus_body;

    // KeyU enters radar and saves exact 3D distance.
    app.handle_key_code(KeyCode::KeyU);
    assert!(app.radar.active);
    assert_eq!(app.radar.saved_3d_distance_km.to_bits(), initial_3d_dist.to_bits());
    step_until(&mut app, RADAR_MORPH_DURATION_SEC + 0.05);
    assert_eq!(app.radar.unwrap_t.to_bits(), 1.0_f64.to_bits());
    assert!((app.camera.distance_km - app.radar.radar_distance_km(TEST_VP, app.camera.fov_y_rad)).abs() < 1.0e-6);

    // Tab cycles to next body while keeping radar active and updating radius.
    app.handle_key_code(KeyCode::Tab);
    assert!(app.radar.active);
    assert_ne!(app.camera.focus_body, initial_body);
    let next_idx = app.scene.index_of(app.camera.focus_body).expect("next body");
    assert_eq!(
        app.radar.body_radius_km.to_bits(),
        app.scene.bodies[next_idx].node.radius_km.to_bits()
    );

    // Twist frame away from North-up, then KeyN slerps back to North-up.
    app.radar.frame_q =
        (DQuat::from_axis_angle(app.radar.center_unit(), 0.9) * app.radar.frame_q).normalize();
    app.handle_key_code(KeyCode::KeyN);
    step_until(&mut app, RADAR_NORTH_SLERP_DURATION_SEC + 0.05);
    if let CompassNorth::Bearing { dir_x, dir_y } = app.radar.compass_north() {
        assert!(dir_x.abs() < 1.0e-3 && (dir_y - 1.0).abs() < 1.0e-3);
    }

    // Zoom in, twist again, then KeyR resets zoom and aligns North.
    let default_extent = app.radar.view_half_extent_km;
    app.radar.zoom_log(4.0);
    assert!(app.radar.view_half_extent_km < default_extent);
    app.radar.frame_q =
        (DQuat::from_axis_angle(app.radar.center_unit(), -0.7) * app.radar.frame_q).normalize();
    app.handle_key_code(KeyCode::KeyR);
    assert!((app.radar.view_half_extent_km - default_extent).abs() < 1.0e-6);
    step_until(&mut app, RADAR_NORTH_SLERP_DURATION_SEC + 0.05);
    if let CompassNorth::Bearing { dir_x, dir_y } = app.radar.compass_north() {
        assert!(dir_x.abs() < 1.0e-3 && (dir_y - 1.0).abs() < 1.0e-3);
    }

    // Escape exits radar; re-enter mid-exit preserves original saved_3d_distance_km.
    app.handle_key_code(KeyCode::Escape);
    assert!(!app.radar.active);
    app.step_radar(RADAR_MORPH_DURATION_SEC * 0.5);
    assert!(app.radar.unwrap_t > 0.0 && app.radar.unwrap_t < 1.0);
    let mid_exit_dist = app.camera.distance_km;
    assert!((mid_exit_dist - initial_3d_dist).abs() > 1.0);

    app.handle_key_code(KeyCode::KeyU);
    assert!(app.radar.active);
    assert_eq!(app.radar.saved_3d_distance_km.to_bits(), initial_3d_dist.to_bits());
    step_until(&mut app, RADAR_MORPH_DURATION_SEC + 0.05);
    assert_eq!(app.radar.unwrap_t.to_bits(), 1.0_f64.to_bits());

    // HudActions focus Mars, align North, and toggle radar off.
    app.apply_hud_actions(HudActions {
        focus_body: Some(MARS_ID),
        ..HudActions::default()
    });
    assert!(app.radar.active);
    assert_eq!(app.radar.body_id, MARS_ID);
    let mars_idx = app.scene.index_of(MARS_ID).expect("mars");
    assert_eq!(
        app.radar.body_radius_km.to_bits(),
        app.scene.bodies[mars_idx].node.radius_km.to_bits()
    );

    app.radar.frame_q =
        (DQuat::from_axis_angle(app.radar.center_unit(), 0.6) * app.radar.frame_q).normalize();
    app.apply_hud_actions(HudActions {
        align_north: true,
        ..HudActions::default()
    });
    step_until(&mut app, RADAR_NORTH_SLERP_DURATION_SEC + 0.05);
    if let CompassNorth::Bearing { dir_x, dir_y } = app.radar.compass_north() {
        assert!(dir_x.abs() < 1.0e-3 && (dir_y - 1.0).abs() < 1.0e-3);
    }

    app.apply_hud_actions(HudActions {
        toggle_radar: true,
        ..HudActions::default()
    });
    assert!(!app.radar.active);
    step_until(&mut app, RADAR_MORPH_DURATION_SEC + 0.05);
    assert_eq!(app.radar.unwrap_t.to_bits(), 0.0_f64.to_bits());
    assert_eq!(app.camera.distance_km.to_bits(), initial_3d_dist.to_bits());

    let mut fresh = ClientApp::new();
    let saved = fresh.camera.distance_km;
    fresh.apply_hud_actions(HudActions {
        toggle_radar: true,
        ..HudActions::default()
    });
    assert!(fresh.radar.active);
    assert_eq!(fresh.radar.saved_3d_distance_km.to_bits(), saved.to_bits());
}
