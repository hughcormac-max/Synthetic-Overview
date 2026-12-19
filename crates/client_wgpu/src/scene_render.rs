use glam::{DVec3, Vec2};
use sim_core::{BodyKind, SurfaceNodeId, TelemetryLens};
use sim_data::EARTH_ID;

use crate::camera::RteCamera;
pub use crate::corridors::OverlayVisibility;
use crate::corridors::append_earth_logistics_overlays_radar;
pub use crate::lenses::BONE_WHITE_RGB;
use crate::lenses::{BodySolarFrame, evaluate_node_lens_color};
use crate::picking::PickTarget;
use crate::radar::RadarViewState;
use crate::radar_render::{RadarRenderContext, append_radar_range_rings};
use crate::renderer::geometry::{
    OccluderInstance, append_drop_line_dots, append_ecliptic_grid_dots,
};
use crate::renderer::{
    CameraUniform, FrameDrawLists, ICON_FLAG_FOCUSED, ICON_KIND_HOVER, ICON_KIND_MOON,
    ICON_KIND_PLANET, ICON_KIND_SELECTED, ICON_KIND_STAR, IconInstance, PointInstance,
};
use crate::scene::{BodyCache, BodySnapshot, SceneState};

/// Canonical screen-space diameter in pixels for planetary/stellar `SurfaceNode` dots.
pub const SURFACE_NODE_DOT_SIZE_PX: f32 = 2.0;

/// Builds per-frame GPU draw lists for Passes 1, 2, and 3 from the live `SceneState`.
#[cfg(test)]
pub fn build_draw_lists(
    scene: &SceneState,
    camera: &RteCamera,
    viewport_px: Vec2,
    lens: TelemetryLens,
    overlays: OverlayVisibility,
    hovered: Option<PickTarget>,
    selected: Option<PickTarget>,
) -> FrameDrawLists {
    build_draw_lists_with_radar(scene, camera, viewport_px, lens, overlays, hovered, selected, None)
}

/// Builds per-frame GPU draw lists, blending onto the AEQD radar plane when `radar` is engaged.
#[allow(clippy::too_many_arguments)]
pub fn build_draw_lists_with_radar(
    scene: &SceneState,
    camera: &RteCamera,
    viewport_px: Vec2,
    lens: TelemetryLens,
    overlays: OverlayVisibility,
    hovered: Option<PickTarget>,
    selected: Option<PickTarget>,
    radar: Option<&RadarViewState>,
) -> FrameDrawLists {
    let eye_km = camera.eye_pos_km();
    let focus_radius = scene
        .body_pos_and_radius(camera.focus_body)
        .map_or(6_371.0, |(_, r)| r);
    let radar_ctx = radar.filter(|r| r.is_engaged()).map(|r| RadarRenderContext {
        radar: r,
        morph: r.eased_unwrap_t(),
        basis: camera.basis(),
        focus_pos_km: camera.focus_pos_km,
        eye_km,
    });
    let fully_unwrapped = radar_ctx.is_some_and(|ctx| ctx.radar.is_fully_unwrapped());
    let fade_out = radar_ctx.map_or(1.0, |ctx| (1.0 - ctx.morph).clamp(0.0, 1.0) as f32);

    let mut lists = FrameDrawLists {
        camera_uniform: CameraUniform {
            view_proj: camera
                .view_proj_rte(viewport_px, focus_radius)
                .to_cols_array_2d(),
            viewport_px: viewport_px.to_array(),
            _pad: [0.0; 2],
        },
        ..FrameDrawLists::default()
    };

    if !fully_unwrapped {
        let grid_start = lists.points.len();
        append_ecliptic_grid_dots(
            &mut lists.points,
            camera.focus_pos_km,
            eye_km,
            camera.distance_km,
        );
        if radar_ctx.is_some() {
            scale_point_alphas(&mut lists.points[grid_start..], fade_out);
        }
    }

    let half_tan = f64::from((camera.fov_y_rad * 0.5).tan());
    for (body_idx, (body, snap)) in scene.bodies.iter().zip(scene.snapshots.iter()).enumerate() {
        let solar_frame = scene.body_solar_frame(body_idx);
        append_body_passes(
            scene,
            &mut lists,
            body,
            snap,
            &solar_frame,
            camera,
            eye_km,
            viewport_px.y,
            half_tan,
            lens,
            overlays,
            radar_ctx.as_ref(),
        );
    }

    if let Some(target) = hovered {
        append_target_icon(
            scene, &mut lists.icons, target, eye_km, camera.focus_body, ICON_KIND_HOVER, 0.88,
            radar_ctx.as_ref(),
        );
    }
    if let Some(target) = selected {
        append_target_icon(
            scene, &mut lists.icons, target, eye_km, camera.focus_body, ICON_KIND_SELECTED, 1.0,
            radar_ctx.as_ref(),
        );
    }

    lists
}

fn scale_point_alphas(points: &mut [PointInstance], factor: f32) {
    for pt in points {
        pt.color_rgba[3] *= factor;
    }
}

fn scale_icon_alphas(icons: &mut [IconInstance], factor: f32) {
    for icon in icons {
        icon.color_rgba[3] *= factor;
    }
}

#[allow(clippy::too_many_arguments)]
fn append_body_passes(
    scene: &SceneState,
    lists: &mut FrameDrawLists,
    body: &BodyCache,
    snap: &BodySnapshot,
    solar_frame: &BodySolarFrame,
    camera: &RteCamera,
    eye_km: DVec3,
    viewport_h: f32,
    half_tan: f64,
    lens: TelemetryLens,
    overlays: OverlayVisibility,
    radar_ctx: Option<&RadarRenderContext<'_>>,
) {
    let is_focused = body.node.id == camera.focus_body;
    let fully_unwrapped = radar_ctx.is_some_and(|ctx| ctx.radar.is_fully_unwrapped());
    let fade_out = radar_ctx.map_or(1.0, |ctx| (1.0 - ctx.morph).clamp(0.0, 1.0) as f32);
    if radar_ctx.is_some() && !is_focused && fully_unwrapped {
        return;
    }

    let center_rte = camera.world_to_rte(snap.heliocentric_km);
    let dist_km = (snap.heliocentric_km - eye_km).length();

    // Pass 1: Invisible depth-only occlusion sphere per body (omitted whenever Radar is engaged).
    if radar_ctx.is_none() && dist_km > body.node.radius_km {
        lists.occluders.push(OccluderInstance {
            center_rte: center_rte.to_array(),
            radius_km: body.node.radius_km as f32,
        });
    }

    let body_pt_start = lists.points.len();
    let body_icon_start = lists.icons.len();

    // Pass 2: Orbit dot chain, vertical drop-line, surface nodes, range rings, and Earth overlays.
    if !fully_unwrapped {
        append_orbit_dots(scene, &mut lists.points, body, eye_km, viewport_h, half_tan);
        append_drop_line_dots(
            &mut lists.points,
            snap.heliocentric_km,
            eye_km,
            14,
            [0.64, 0.66, 0.69, 0.32],
        );
        if is_focused && radar_ctx.is_some() {
            scale_point_alphas(&mut lists.points[body_pt_start..], fade_out);
        }
    }

    let body_radar = radar_ctx.filter(|_| is_focused);
    append_body_surface_nodes(
        scene, &mut lists.points, body, snap, solar_frame, eye_km, lens, body_radar,
    );
    if let Some(ctx) = body_radar {
        append_radar_range_rings(&mut lists.points, ctx, body.node.id, body.node.radius_km);
    }
    if body.node.id == EARTH_ID && snap.visible_lod_count > 0 {
        append_earth_logistics_overlays_radar(
            &mut lists.points,
            &mut lists.icons,
            &scene.earth_telemetry.logistics,
            &body.unit_positions,
            snap.heliocentric_km,
            body.node.radius_km,
            snap.orientation,
            eye_km,
            overlays,
            body_radar,
        );
    }

    // Pass 3: Central AstroNode SDF beacon pulled forward of body's own occlusion sphere.
    if !fully_unwrapped {
        append_body_beacon(&mut lists.icons, body, snap, center_rte, is_focused, fade_out);
    }

    if radar_ctx.is_some() && !is_focused {
        scale_point_alphas(&mut lists.points[body_pt_start..], fade_out);
        scale_icon_alphas(&mut lists.icons[body_icon_start..], fade_out);
    }
}

fn append_body_beacon(
    icons: &mut Vec<IconInstance>,
    body: &BodyCache,
    snap: &BodySnapshot,
    center_rte: glam::Vec3,
    is_focused: bool,
    alpha_scale: f32,
) {
    let pull_dir = center_rte.normalize_or_zero();
    let beacon_pos = center_rte - pull_dir * (body.node.radius_km as f32 * 1.015);
    let beacon_alpha = match (snap.visible_lod_count == 0, is_focused) {
        (true, _) => 0.92,
        (false, true) => 0.28,
        (false, false) => 0.20,
    };
    let (kind, size_px) = match body.node.kind {
        BodyKind::Star => (ICON_KIND_STAR, 18.0),
        BodyKind::Planet => (ICON_KIND_PLANET, 14.0),
        BodyKind::Moon => (ICON_KIND_MOON, 10.0),
    };
    let [r, g, b] = BONE_WHITE_RGB;
    icons.push(IconInstance {
        pos_rte: beacon_pos.to_array(),
        size_px,
        color_rgba: [r, g, b, beacon_alpha * alpha_scale],
        kind,
        flags: u32::from(is_focused) * ICON_FLAG_FOCUSED,
        _pad: [0, 0],
    });
}

fn append_orbit_dots(
    scene: &SceneState,
    out: &mut Vec<PointInstance>,
    body: &BodyCache,
    eye_km: DVec3,
    viewport_h: f32,
    half_tan: f64,
) {
    if body.orbit_points_rel_km.is_empty() {
        return;
    }
    let parent_pos = body
        .node
        .parent_id
        .and_then(|pid| scene.index_of(pid))
        .map_or(DVec3::ZERO, |idx| scene.snapshots[idx].heliocentric_km);

    let alpha = if body.node.kind == BodyKind::Moon {
        let orbit_r = body.node.orbit.map_or(1.0, |orb| orb.semi_major_axis_km);
        let dist = (parent_pos - eye_km).length().max(1.0);
        let r_px = (orbit_r / dist) * (f64::from(viewport_h) / (2.0 * half_tan));
        if r_px < 10.0 {
            return;
        }
        ((r_px - 10.0) / 30.0).clamp(0.0, 1.0) as f32 * 0.42
    } else {
        0.34
    };

    for &rel_pt in &body.orbit_points_rel_km {
        let pos_rte = (parent_pos + rel_pt - eye_km).as_vec3();
        out.push(PointInstance {
            pos_rte: pos_rte.to_array(),
            size_px: 1.9,
            normal_world: [0.0, 0.0, 0.0],
            node_id: 0,
            color_rgba: [
                BONE_WHITE_RGB[0],
                BONE_WHITE_RGB[1],
                BONE_WHITE_RGB[2],
                alpha,
            ],
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn append_body_surface_nodes(
    scene: &SceneState,
    out: &mut Vec<PointInstance>,
    body: &BodyCache,
    snap: &BodySnapshot,
    solar_frame: &BodySolarFrame,
    eye_km: DVec3,
    lens: TelemetryLens,
    radar_ctx: Option<&RadarRenderContext<'_>>,
) {
    let count = (snap.visible_lod_count as usize).min(body.lod_unit_positions.len());
    if count == 0 {
        return;
    }

    let radius_km = body.node.radius_km;
    let center_km = snap.heliocentric_km;
    let orient = snap.orientation;
    let is_earth = body.node.id == EARTH_ID;

    out.reserve(count);
    for rank in 0..count {
        let unit_pos = body.lod_unit_positions[rank];
        let node_index = body.lod_node_indices[rank];
        let (pos_rte, normal_world) = if let Some(ctx) = radar_ctx {
            let (pos, _) = ctx.morph_surface_pos_rte(unit_pos, center_km, radius_km, 1.0, orient);
            (pos, [0.0, 0.0, 0.0])
        } else {
            let n_world = orient * unit_pos;
            let pos = (center_km + n_world * radius_km - eye_km).as_vec3();
            (pos, n_world.as_vec3().to_array())
        };

        let meta = is_earth
            .then(|| scene.earth_telemetry.node_meta.get(node_index as usize))
            .flatten();
        let utility = is_earth
            .then(|| scene.earth_telemetry.utility_snapshots.get(node_index as usize))
            .flatten();
        let rgb = evaluate_node_lens_color(
            lens,
            body.lod_geo_rgb[rank],
            unit_pos,
            solar_frame,
            meta,
            utility,
        );

        out.push(PointInstance {
            pos_rte: pos_rte.to_array(),
            size_px: SURFACE_NODE_DOT_SIZE_PX,
            normal_world,
            node_id: node_index,
            color_rgba: [rgb[0], rgb[1], rgb[2], 0.96],
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn append_target_icon(
    scene: &SceneState,
    icons: &mut Vec<IconInstance>,
    target: PickTarget,
    eye_km: DVec3,
    focus_body: sim_core::AstroNodeId,
    kind: u32,
    alpha: f32,
    radar_ctx: Option<&RadarRenderContext<'_>>,
) {
    let fully_unwrapped = radar_ctx.is_some_and(|ctx| ctx.radar.is_fully_unwrapped());
    let fade_out = radar_ctx.map_or(1.0, |ctx| (1.0 - ctx.morph).clamp(0.0, 1.0) as f32);
    let (pos_rte, size_px, final_alpha) = match target {
        PickTarget::AstroBeacon(id) => {
            if fully_unwrapped {
                return;
            }
            let Some(idx) = scene.index_of(id) else {
                return;
            };
            let center_rte = (scene.snapshots[idx].heliocentric_km - eye_km).as_vec3();
            let pull =
                center_rte.normalize_or_zero() * (scene.bodies[idx].node.radius_km as f32 * 1.03);
            let size = if kind == ICON_KIND_SELECTED { 28.0 } else { 24.0 };
            (center_rte - pull, size, alpha * fade_out)
        }
        PickTarget::SurfaceNode(SurfaceNodeId { body_id, node_index }) => {
            let is_focus = body_id == focus_body;
            if radar_ctx.is_some() && !is_focus && fully_unwrapped {
                return;
            }
            let Some(idx) = scene.index_of(body_id) else {
                return;
            };
            let cache = &scene.bodies[idx];
            let snap = &scene.snapshots[idx];
            let Some(&unit_pos) = cache.unit_positions.get(node_index as usize) else {
                return;
            };
            let n_world = snap.orientation * unit_pos;
            let world_pos = snap.heliocentric_km + n_world * cache.node.radius_km;
            let pos_3d_rte = (world_pos - eye_km).as_vec3() * 0.994;
            let size = if kind == ICON_KIND_SELECTED { 20.0 } else { 16.0 };
            if let Some(ctx) = radar_ctx.filter(|_| is_focus) {
                let aeqd = ctx.radar.forward_aeqd(unit_pos, cache.node.radius_km);
                let pos_2d_rte = ctx.aeqd_disc_pos_rte(aeqd.x_km, aeqd.y_km);
                (pos_3d_rte.lerp(pos_2d_rte, ctx.morph as f32), size, alpha)
            } else {
                (pos_3d_rte, size, alpha * fade_out)
            }
        }
    };

    icons.push(IconInstance {
        pos_rte: pos_rte.to_array(),
        size_px,
        color_rgba: [0.96, 0.95, 0.90, final_alpha],
        kind,
        flags: ICON_FLAG_FOCUSED,
        _pad: [0, 0],
    });
}

#[cfg(test)]
#[path = "scene_tests.rs"]
mod tests;
