use glam::Vec2;
use sim_core::{SurfaceNodeId, TelemetryLens};

use crate::camera::RteCamera;
use crate::picking::PickTarget;
use crate::renderer::{ICON_KIND_HOVER, ICON_KIND_SELECTED};
use crate::scene::SceneState;
use crate::scene_render::{BONE_WHITE_RGB, build_draw_lists};

#[test]
fn draw_lists_switch_lens_colors_and_emit_passes() {
    let mut scene = SceneState::new();
    let focus_id = scene.bodies.last().expect("at least one body").node.id;
    let (focus_pos, focus_radius) = scene
        .body_pos_and_radius(focus_id)
        .expect("focus body exists");

    let mut cam = RteCamera::for_body(focus_id, focus_radius * 3.5);
    cam.focus_pos_km = focus_pos;
    let viewport = Vec2::new(1280.0, 720.0);
    scene.update_lod_counts(&cam, viewport);

    let hovered = Some(PickTarget::SurfaceNode(SurfaceNodeId {
        body_id: focus_id,
        node_index: 0,
    }));
    let selected = Some(PickTarget::AstroBeacon(focus_id));

    let bone = build_draw_lists(
        &scene,
        &cam,
        viewport,
        TelemetryLens::BoneWhite,
        hovered,
        selected,
    );
    let geo = build_draw_lists(
        &scene,
        &cam,
        viewport,
        TelemetryLens::Geography,
        hovered,
        selected,
    );

    assert!(!bone.occluders.is_empty());
    assert!(bone.icons.iter().any(|i| i.kind == ICON_KIND_HOVER));
    assert!(bone.icons.iter().any(|i| i.kind == ICON_KIND_SELECTED));

    // Surface nodes carry unit-length world normals, whereas orbit/grid/drop dots have zero normal.
    let bone_surface = bone
        .points
        .iter()
        .find(|p| {
            p.normal_world[0]
                .hypot(p.normal_world[1])
                .hypot(p.normal_world[2])
                > 0.5
        })
        .expect("at least one visible surface node");
    let geo_surface = geo
        .points
        .iter()
        .find(|p| {
            p.normal_world[0]
                .hypot(p.normal_world[1])
                .hypot(p.normal_world[2])
                > 0.5
        })
        .expect("at least one visible surface node");

    for (actual, expected) in bone_surface.color_rgba.iter().zip(BONE_WHITE_RGB.iter()) {
        assert!((actual - expected).abs() < 1.0e-5);
    }
    let geo_diff: f32 = (0..3)
        .map(|ch| (bone_surface.color_rgba[ch] - geo_surface.color_rgba[ch]).abs())
        .sum();
    assert!(
        geo_diff > 0.05,
        "geography lens should differ from bone white"
    );
}
