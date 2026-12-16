use glam::{DVec3, Vec2, Vec4};
use sim_core::AstroNodeId;

use crate::camera::{MAX_CAMERA_DISTANCE_KM, RteCamera, compute_surface_lod_count};

#[test]
fn lod_collapses_smoothly_to_zero_at_interplanetary_distance() {
    let near =
        compute_surface_lod_count(6_371.0, 18_000.0, 1080.0, 45.0_f32.to_radians(), 6.0, 8_000);
    let mid = compute_surface_lod_count(
        6_371.0,
        120_000.0,
        1080.0,
        45.0_f32.to_radians(),
        6.0,
        8_000,
    );
    let far = compute_surface_lod_count(
        6_371.0,
        50_000_000.0,
        1080.0,
        45.0_f32.to_radians(),
        6.0,
        8_000,
    );

    assert_eq!(near, 8_000);
    assert!(mid > 0 && mid < near);
    assert_eq!(far, 0);
}

#[test]
fn screen_to_ray64_and_projection_are_inverses() {
    let mut cam = RteCamera::for_body(AstroNodeId(3), 24_000.0);
    cam.focus_pos_km = DVec3::new(149_597_870.7, -12_000_000.0, 4_200.0);
    cam.yaw_rad = 1.1;
    cam.pitch_rad = 0.42;

    let viewport = Vec2::new(1600.0, 900.0);
    for cursor in [
        Vec2::new(800.0, 450.0),
        Vec2::new(240.0, 180.0),
        Vec2::new(1420.0, 790.0),
    ] {
        let ray = cam.screen_to_ray64(cursor, viewport);
        let target = ray.origin_km + ray.dir * 50_000.0;
        let projected = cam
            .project_world_to_screen_px(target, viewport)
            .expect("point in front of camera projects");
        assert!(
            (projected - cursor).length() < 1.0e-3,
            "expected {cursor:?}, got {projected:?}"
        );
    }
}

#[test]
fn reverse_z_view_proj_orders_near_greater_than_far() {
    let cam = RteCamera::for_body(AstroNodeId(3), 30_000.0);
    let viewport = Vec2::new(1280.0, 720.0);
    let vp = cam.view_proj_rte(viewport, 6_371.0);
    let forward = cam.basis().forward.as_vec3();

    let near_clip = vp * Vec4::from((forward * 10_000.0, 1.0));
    let far_clip = vp * Vec4::from((forward * 5.0e8, 1.0));

    let near_ndc_z = near_clip.z / near_clip.w;
    let far_ndc_z = far_clip.z / far_clip.w;

    assert!(near_ndc_z > far_ndc_z);
    assert!(near_ndc_z > 0.0 && near_ndc_z <= 1.0);
    assert!(far_ndc_z > 0.0 && far_ndc_z < near_ndc_z);
}

#[test]
fn zoom_log_clamps_to_surface_and_solar_system_bounds() {
    let mut cam = RteCamera::for_body(AstroNodeId(3), 24_000.0);
    for _ in 0..200 {
        cam.zoom_log(5.0, 6_371.0);
    }
    assert!(cam.distance_km >= 6_371.0 * 1.18 - 1.0e-6);

    for _ in 0..400 {
        cam.zoom_log(-5.0, 6_371.0);
    }
    assert!((cam.distance_km - MAX_CAMERA_DISTANCE_KM).abs() < 1.0);
}
