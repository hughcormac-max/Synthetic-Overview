use glam::{DQuat, DVec3, Vec2};
use sim_core::{
    AstroNodeId, SurfaceNodeId, compute_progressive_lod_order, generate_fibonacci_lattice,
};

use crate::camera::RteCamera;
use crate::picking::{PickBodyRef, PickConfig, PickTarget, pick_scene};
use crate::spatial_grid::BodySpatialGrid;

fn test_camera_looking_along_neg_x(distance_km: f64) -> RteCamera {
    let mut cam = RteCamera::for_body(AstroNodeId(1), distance_km);
    cam.focus_pos_km = DVec3::ZERO;
    cam.yaw_rad = 0.0;
    cam.pitch_rad = 0.0;
    cam
}

#[test]
fn front_to_back_occlusion_blocks_background_body() {
    let cam = test_camera_looking_along_neg_x(20_000.0);
    let viewport = Vec2::new(1280.0, 720.0);

    // Front body has 1 node far off at +Z pole so center ray hits empty surface on front body.
    let front_grid = BodySpatialGrid::from_lod_order(&[DVec3::Z], &[0]);
    // Back body sits directly behind front body along -X with a node right on +X facing camera.
    let back_grid = BodySpatialGrid::from_lod_order(&[DVec3::X], &[0]);

    let bodies = [
        PickBodyRef {
            id: AstroNodeId(2),
            center_km: DVec3::new(-30_000.0, 0.0, 0.0),
            radius_km: 4_000.0,
            orientation: DQuat::IDENTITY,
            visible_lod_count: 1,
            spatial_grid: &back_grid,
        },
        PickBodyRef {
            id: AstroNodeId(1),
            center_km: DVec3::ZERO,
            radius_km: 5_000.0,
            orientation: DQuat::IDENTITY,
            visible_lod_count: 1,
            spatial_grid: &front_grid,
        },
    ];

    let hit = pick_scene(
        Vec2::new(640.0, 360.0),
        viewport,
        &cam,
        &bodies,
        PickConfig::default(),
    );
    assert_eq!(hit, None);
}

#[test]
fn front_to_back_occlusion_blocks_background_beacon() {
    let cam = test_camera_looking_along_neg_x(20_000.0);
    let viewport = Vec2::new(1280.0, 720.0);

    let front_grid = BodySpatialGrid::from_lod_order(&[DVec3::Z], &[0]);
    let far_grid = BodySpatialGrid::from_lod_order(&[DVec3::X], &[0]);

    let bodies = [
        PickBodyRef {
            id: AstroNodeId(1),
            center_km: DVec3::ZERO,
            radius_km: 5_000.0,
            orientation: DQuat::IDENTITY,
            visible_lod_count: 1,
            spatial_grid: &front_grid,
        },
        PickBodyRef {
            id: AstroNodeId(9),
            center_km: DVec3::new(-5.0e7, 0.0, 0.0),
            radius_km: 2_000.0,
            orientation: DQuat::IDENTITY,
            visible_lod_count: 0,
            spatial_grid: &far_grid,
        },
    ];

    // Background beacon sits directly behind foreground planet sphere -> must stay occluded.
    let hit = pick_scene(
        Vec2::new(640.0, 360.0),
        viewport,
        &cam,
        &bodies,
        PickConfig::default(),
    );
    assert_eq!(hit, None);
}

#[test]
fn backface_nodes_are_rejected_while_frontface_nodes_pick() {
    let cam = test_camera_looking_along_neg_x(20_000.0);
    let viewport = Vec2::new(1280.0, 720.0);

    let back_only = BodySpatialGrid::from_lod_order(&[DVec3::NEG_X], &[0]);
    let body_back = [PickBodyRef {
        id: AstroNodeId(3),
        center_km: DVec3::ZERO,
        radius_km: 6_371.0,
        orientation: DQuat::IDENTITY,
        visible_lod_count: 1,
        spatial_grid: &back_only,
    }];
    let miss = pick_scene(
        Vec2::new(640.0, 360.0),
        viewport,
        &cam,
        &body_back,
        PickConfig::default(),
    );
    assert_eq!(miss, None);

    let both = BodySpatialGrid::from_lod_order(&[DVec3::NEG_X, DVec3::X], &[0, 1]);
    let body_both = [PickBodyRef {
        id: AstroNodeId(3),
        center_km: DVec3::ZERO,
        radius_km: 6_371.0,
        orientation: DQuat::IDENTITY,
        visible_lod_count: 2,
        spatial_grid: &both,
    }];
    let hit = pick_scene(
        Vec2::new(640.0, 360.0),
        viewport,
        &cam,
        &body_both,
        PickConfig::default(),
    );
    assert_eq!(
        hit,
        Some(PickTarget::SurfaceNode(SurfaceNodeId {
            body_id: AstroNodeId(3),
            node_index: 1,
        }))
    );
}

#[test]
fn lod_visibility_filter_ignores_nodes_beyond_k() {
    let cam = test_camera_looking_along_neg_x(25_000.0);
    let viewport = Vec2::new(1280.0, 720.0);

    let pts = vec![DVec3::Z, DVec3::X];
    let grid = BodySpatialGrid::from_lod_order(&pts, &[0, 1]);

    let hidden = [PickBodyRef {
        id: AstroNodeId(3),
        center_km: DVec3::ZERO,
        radius_km: 6_371.0,
        orientation: DQuat::IDENTITY,
        visible_lod_count: 1,
        spatial_grid: &grid,
    }];
    assert_eq!(
        pick_scene(
            Vec2::new(640.0, 360.0),
            viewport,
            &cam,
            &hidden,
            PickConfig::default()
        ),
        None
    );

    let visible = [PickBodyRef {
        visible_lod_count: 2,
        ..hidden[0]
    }];
    assert_eq!(
        pick_scene(
            Vec2::new(640.0, 360.0),
            viewport,
            &cam,
            &visible,
            PickConfig::default()
        ),
        Some(PickTarget::SurfaceNode(SurfaceNodeId {
            body_id: AstroNodeId(3),
            node_index: 1,
        }))
    );
}

#[test]
fn limb_picking_succeeds_just_outside_sphere_silhouette() {
    let cam = test_camera_looking_along_neg_x(25_000.0);
    let viewport = Vec2::new(1280.0, 720.0);
    let radius: f64 = 6_371.0;

    let cos_horizon = radius / 25_000.0;
    let sin_horizon = (1.0 - cos_horizon * cos_horizon).sqrt();
    let limb_dir = DVec3::new(cos_horizon + 0.02, 0.0, sin_horizon).normalize();
    let grid = BodySpatialGrid::from_lod_order(&[limb_dir], &[0]);

    let limb_world = limb_dir * radius;
    let limb_px = cam
        .project_world_to_screen_px(limb_world, viewport)
        .expect("limb projects");
    let cursor_outside = Vec2::new(limb_px.x, limb_px.y - 2.5);

    let body = [PickBodyRef {
        id: AstroNodeId(3),
        center_km: DVec3::ZERO,
        radius_km: radius,
        orientation: DQuat::IDENTITY,
        visible_lod_count: 1,
        spatial_grid: &grid,
    }];

    let hit = pick_scene(cursor_outside, viewport, &cam, &body, PickConfig::default());
    assert_eq!(
        hit,
        Some(PickTarget::SurfaceNode(SurfaceNodeId {
            body_id: AstroNodeId(3),
            node_index: 0,
        }))
    );
}

#[test]
fn beacon_fallback_picks_far_body_when_lod_is_zero() {
    let cam = test_camera_looking_along_neg_x(1.5e8);
    let viewport = Vec2::new(1280.0, 720.0);

    let pts = generate_fibonacci_lattice(64);
    let lod = compute_progressive_lod_order(&pts);
    let grid = BodySpatialGrid::from_lod_order(&pts, &lod);

    let body = [PickBodyRef {
        id: AstroNodeId(5),
        center_km: DVec3::ZERO,
        radius_km: 3_389.5,
        orientation: DQuat::IDENTITY,
        visible_lod_count: 0,
        spatial_grid: &grid,
    }];

    let hit = pick_scene(
        Vec2::new(646.0, 360.0),
        viewport,
        &cam,
        &body,
        PickConfig::default(),
    );
    assert_eq!(hit, Some(PickTarget::AstroBeacon(AstroNodeId(5))));

    let miss = pick_scene(
        Vec2::new(670.0, 360.0),
        viewport,
        &cam,
        &body,
        PickConfig::default(),
    );
    assert_eq!(miss, None);
}

#[test]
fn dense_cube_grid_picks_target_node_accurately() {
    let cam = test_camera_looking_along_neg_x(18_000.0);
    let viewport = Vec2::new(1280.0, 720.0);

    let pts = generate_fibonacci_lattice(4_000);
    let lod = compute_progressive_lod_order(&pts);
    let grid = BodySpatialGrid::from_lod_order(&pts, &lod);

    // Pick a front-facing node near the +X/+Y/+Z cube corner seam.
    let target_dir = DVec3::new(1.0, 0.85, 0.75).normalize();
    let (target_idx, &target_unit) = pts
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.dot(target_dir).total_cmp(&b.dot(target_dir)))
        .expect("non-empty lattice");
    let target_px = cam
        .project_world_to_screen_px(target_unit * 6_371.0, viewport)
        .expect("target projects");

    let body = [PickBodyRef {
        id: AstroNodeId(3),
        center_km: DVec3::ZERO,
        radius_km: 6_371.0,
        orientation: DQuat::IDENTITY,
        visible_lod_count: 4_000,
        spatial_grid: &grid,
    }];

    let hit = pick_scene(target_px, viewport, &cam, &body, PickConfig::default());
    assert_eq!(
        hit,
        Some(PickTarget::SurfaceNode(SurfaceNodeId {
            body_id: AstroNodeId(3),
            node_index: target_idx as u32,
        }))
    );
}
