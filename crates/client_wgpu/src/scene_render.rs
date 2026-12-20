use std::f64::consts::PI;

use glam::{DVec3, Mat3, Vec2};
use sim_core::{BodyKind, SurfaceNodeId, TelemetryLens};
use sim_data::EARTH_ID;

use crate::camera::RteCamera;
pub use crate::corridors::OverlayVisibility;
use crate::corridors::{
    append_earth_chokepoint_and_stalled_icons_radar, append_earth_overlay_context_radar,
    project_precomputed_idle_dots_radar,
};
use crate::flow_chain::{ChainIsolationMask, compute_chain_isolation_mask};
use crate::flow_dashes::{append_earth_flow_dashes_radar, project_precomputed_dashes_radar};
pub use crate::lenses::BONE_WHITE_RGB;
use crate::lenses::{
    BodySolarFrame, apply_power_grid_node_accent, apply_terminator_overlay,
    evaluate_composed_node_color,
};
use crate::overlay_render_cache::OverlayRenderCache;
use crate::overlay_state::OverlayState;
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

/// Minimum screen-space diameter in pixels for planetary/stellar `SurfaceNode` dots.
pub const SURFACE_NODE_DOT_SIZE_PX: f32 = 2.0;

/// Maximum screen-space diameter in pixels when zoomed tightly to a body's surface.
pub const SURFACE_NODE_MAX_DOT_SIZE_PX: f32 = 7.5;

const DOT_RAMP_START_SPACING_PX: f64 = 7.5;
const DOT_RAMP_SLOPE: f64 = 0.28;
const DOT_SPACING_CAP_FRACTION: f64 = 0.45;
const ISOLATION_NODE_DIM_MULT: f32 = 0.30;
const NODE_HORIZON_CULL_MARGIN: f64 = 0.025;

/// Computes zoom-responsive `SurfaceNode` dot diameter (px), preserving crisp dark gaps.
pub fn compute_surface_dot_size_px(
    radius_km: f64,
    distance_km: f64,
    viewport_height_px: f32,
    fov_y_rad: f32,
    visible_lod_count: u32,
    radar_morph: f64,
) -> f32 {
    if radius_km <= 0.0
        || distance_km <= 0.0
        || viewport_height_px <= 0.0
        || visible_lod_count == 0
    {
        return SURFACE_NODE_DOT_SIZE_PX;
    }
    let half_tan = f64::from((fov_y_rad * 0.5).tan()).max(1.0e-6);
    let r_px = (radius_km / distance_km) * (f64::from(viewport_height_px) / (2.0 * half_tan));
    let k = f64::from(visible_lod_count.max(1));
    // 3D hemisphere sees ~2*PI*r_px^2 area; full AEQD disc sees PI*(PI*R)^2 ~= PI^3*r_px^2.
    let area_3d = 2.0 * PI * r_px * r_px;
    let area_radar = PI * PI * PI * r_px * r_px;
    let effective_area = area_3d + (area_radar - area_3d) * radar_morph.clamp(0.0, 1.0);
    let node_spacing_px = (effective_area / k).sqrt();
    if node_spacing_px <= DOT_RAMP_START_SPACING_PX {
        return SURFACE_NODE_DOT_SIZE_PX;
    }
    let ramp = f64::from(SURFACE_NODE_DOT_SIZE_PX)
        + (node_spacing_px - DOT_RAMP_START_SPACING_PX) * DOT_RAMP_SLOPE;
    let cap = (node_spacing_px * DOT_SPACING_CAP_FRACTION).min(f64::from(SURFACE_NODE_MAX_DOT_SIZE_PX));
    ramp.min(cap).max(f64::from(SURFACE_NODE_DOT_SIZE_PX)) as f32
}

/// Builds per-frame GPU draw lists for Passes 1-4 from the live `SceneState`.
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
    let state = OverlayState {
        show_logistics: overlays.show_corridors,
        show_chokepoints: overlays.show_chokepoints,
        ..OverlayState::default()
    };
    build_draw_lists_with_radar(scene, camera, viewport_px, lens, &state, hovered, selected, None)
}

/// Builds per-frame GPU draw lists, blending onto the AEQD radar plane when `radar` is engaged.
#[allow(clippy::too_many_arguments)]
pub fn build_draw_lists_with_radar(
    scene: &SceneState,
    camera: &RteCamera,
    viewport_px: Vec2,
    lens: TelemetryLens,
    overlays: &OverlayState,
    hovered: Option<PickTarget>,
    selected: Option<PickTarget>,
    radar: Option<&RadarViewState>,
) -> FrameDrawLists {
    let mut lists = FrameDrawLists::default();
    fill_draw_lists_with_radar_cached(
        &mut lists, None, scene, camera, viewport_px, lens, overlays, hovered, selected, radar,
    );
    lists
}

/// Fills reusable `FrameDrawLists`, optionally leveraging a dirty-keyed `OverlayRenderCache`.
#[allow(clippy::too_many_arguments)]
pub fn fill_draw_lists_with_radar_cached(
    lists: &mut FrameDrawLists,
    cache: Option<&mut OverlayRenderCache>,
    scene: &SceneState,
    camera: &RteCamera,
    viewport_px: Vec2,
    lens: TelemetryLens,
    overlays: &OverlayState,
    hovered: Option<PickTarget>,
    selected: Option<PickTarget>,
    radar: Option<&RadarViewState>,
) {
    lists.occluders.clear();
    lists.points.clear();
    lists.dashes.clear();
    lists.icons.clear();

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

    lists.camera_uniform = CameraUniform {
        view_proj: camera
            .view_proj_rte(viewport_px, focus_radius)
            .to_cols_array_2d(),
        viewport_px: viewport_px.to_array(),
        _pad: [0.0; 2],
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

    let selected_earth_node = match selected {
        Some(PickTarget::SurfaceNode(SurfaceNodeId { body_id, node_index }))
            if body_id == EARTH_ID =>
        {
            Some(node_index)
        }
        _ => None,
    };
    let owned_isolation;
    let (isolation, cached_view): (&ChainIsolationMask, Option<&OverlayRenderCache>) =
        if let Some(c) = cache {
            c.ensure_synced(scene, lens, overlays, selected_earth_node);
            (&c.chain_mask, Some(&*c))
        } else {
            owned_isolation = compute_chain_isolation_mask(
                selected_earth_node,
                overlays,
                &scene.earth_telemetry.logistics,
                &scene.earth_telemetry.power,
                &scene.earth_telemetry.recipes,
            );
            (&owned_isolation, None)
        };

    let half_tan = f64::from((camera.fov_y_rad * 0.5).tan());
    for (body_idx, (body, snap)) in scene.bodies.iter().zip(scene.snapshots.iter()).enumerate() {
        let solar_frame = scene.body_solar_frame(body_idx);
        append_body_passes(
            scene,
            lists,
            body,
            snap,
            &solar_frame,
            camera,
            eye_km,
            viewport_px.y,
            half_tan,
            lens,
            overlays,
            isolation,
            cached_view,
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
    overlays: &OverlayState,
    isolation: &ChainIsolationMask,
    overlay_cache: Option<&OverlayRenderCache>,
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
    let radar_morph = body_radar.map_or(0.0, |ctx| ctx.morph);
    let dot_size_px = compute_surface_dot_size_px(
        body.node.radius_km,
        dist_km,
        viewport_h,
        camera.fov_y_rad,
        snap.visible_lod_count,
        radar_morph,
    );
    let cached_earth_rgb = overlay_cache.map(|c| c.earth_lod_base_rgb.as_slice());
    append_body_surface_nodes(
        scene,
        &mut lists.points,
        body,
        snap,
        solar_frame,
        eye_km,
        lens,
        overlays,
        isolation,
        cached_earth_rgb,
        dot_size_px,
        body_radar,
    );
    if let Some(ctx) = body_radar {
        append_radar_range_rings(&mut lists.points, ctx, body.node.id, body.node.radius_km);
    }
    if body.node.id == EARTH_ID && snap.visible_lod_count > 0 {
        append_earth_overlays(
            scene, lists, body, snap, eye_km, overlays, isolation, overlay_cache, body_radar,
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

#[allow(clippy::too_many_arguments)]
fn append_earth_overlays(
    scene: &SceneState,
    lists: &mut FrameDrawLists,
    body: &BodyCache,
    snap: &BodySnapshot,
    eye_km: DVec3,
    overlays: &OverlayState,
    isolation: &ChainIsolationMask,
    overlay_cache: Option<&OverlayRenderCache>,
    body_radar: Option<&RadarRenderContext<'_>>,
) {
    if let Some(c) = overlay_cache {
        let active_radar = body_radar.filter(|ctx| ctx.morph > 0.0);
        project_precomputed_idle_dots_radar(
            &mut lists.points, &c.idle_dots_local, snap.heliocentric_km, body.node.radius_km,
            snap.orientation, eye_km, active_radar,
        );
        if overlays.show_chokepoints {
            append_earth_chokepoint_and_stalled_icons_radar(
                &mut lists.icons, &scene.earth_telemetry.logistics, &body.unit_positions,
                snap.heliocentric_km, body.node.radius_km, snap.orientation, eye_km, body_radar,
            );
        }
        project_precomputed_dashes_radar(
            &mut lists.dashes, &c.dashes_local, snap.heliocentric_km, body.node.radius_km,
            snap.orientation, eye_km, body_radar,
        );
    } else {
        append_earth_overlay_context_radar(
            &mut lists.points, &mut lists.icons, &scene.earth_telemetry.logistics,
            &scene.earth_telemetry.power, isolation, &body.unit_positions, snap.heliocentric_km,
            body.node.radius_km, snap.orientation, eye_km, overlays, body_radar,
        );
        append_earth_flow_dashes_radar(
            &mut lists.dashes, overlays, &scene.earth_telemetry.logistics,
            &scene.earth_telemetry.power, isolation, &body.unit_positions, snap.heliocentric_km,
            body.node.radius_km, snap.orientation, eye_km, body_radar,
        );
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
    overlays: &OverlayState,
    isolation: &ChainIsolationMask,
    cached_earth_rgb: Option<&[[f32; 3]]>,
    dot_size_px: f32,
    radar_ctx: Option<&RadarRenderContext<'_>>,
) {
    let count = (snap.visible_lod_count as usize).min(body.lod_unit_positions.len());
    if count == 0 {
        return;
    }

    let radius_km = body.node.radius_km;
    let radius_f32 = radius_km as f32;
    let center_km = snap.heliocentric_km;
    let center_rte = (center_km - eye_km).as_vec3();
    let orient = snap.orientation;
    let orient_mat = Mat3::from_quat(orient.as_quat());
    let is_earth = body.node.id == EARTH_ID;
    let use_cached_rgb = is_earth
        && cached_earth_rgb.is_some_and(|table| table.len() >= count);

    let (eye_local_dir, cull_3d, horizon_cos) = if radar_ctx.is_none() {
        let rel_eye_local = orient.conjugate() * (eye_km - center_km);
        let dist_km = rel_eye_local.length().max(1.0);
        let cull = dist_km > radius_km * 1.02;
        let h_cos = ((radius_km / dist_km).min(1.0) - NODE_HORIZON_CULL_MARGIN) as f32;
        ((rel_eye_local / dist_km).as_vec3(), cull, h_cos)
    } else {
        (glam::Vec3::ZERO, false, -2.0)
    };

    out.reserve(if cull_3d { count / 2 + 16 } else { count });
    for rank in 0..count {
        let unit_f32 = body.lod_unit_positions_f32[rank];
        if cull_3d && unit_f32.dot(eye_local_dir) < horizon_cos {
            continue;
        }
        let node_index = body.lod_node_indices[rank];
        let (pos_rte, normal_world) = if let Some(ctx) = radar_ctx {
            let unit_pos = body.lod_unit_positions[rank];
            let (pos, _) = ctx.morph_surface_pos_rte(unit_pos, center_km, radius_km, 1.0, orient);
            (pos, [0.0, 0.0, 0.0])
        } else {
            let n_w = orient_mat * unit_f32;
            (center_rte + n_w * radius_f32, n_w.to_array())
        };

        let mut rgb = if use_cached_rgb {
            let mut base = cached_earth_rgb.expect("checked len")[rank];
            if overlays.show_terminator {
                let insol = scene
                    .earth_telemetry
                    .node_meta
                    .get(node_index as usize)
                    .map_or(1.0, |m| m.local_insolation_factor);
                base = apply_terminator_overlay(
                    base, body.lod_unit_positions[rank], solar_frame, insol,
                );
            }
            if overlays.show_power
                && let Some(u) = scene.earth_telemetry.utility_snapshots.get(node_index as usize)
            {
                base = apply_power_grid_node_accent(base, u);
            }
            base
        } else {
            let meta = is_earth
                .then(|| scene.earth_telemetry.node_meta.get(node_index as usize))
                .flatten();
            let utility = is_earth
                .then(|| scene.earth_telemetry.utility_snapshots.get(node_index as usize))
                .flatten();
            let potential_ratio = if is_earth && lens == TelemetryLens::Potential {
                scene.earth_telemetry.potentials.evaluate_node_ratio(
                    node_index as usize,
                    overlays.potential_metric,
                    &overlays.resource_enabled,
                    overlays.tier_filter,
                )
            } else {
                None
            };
            evaluate_composed_node_color(
                lens,
                body.lod_geo_rgb[rank],
                body.lod_unit_positions[rank],
                solar_frame,
                meta,
                utility,
                potential_ratio,
                overlays,
            )
        };
        if is_earth && isolation.active && !isolation.node_highlighted(node_index) {
            rgb = [
                rgb[0] * ISOLATION_NODE_DIM_MULT,
                rgb[1] * ISOLATION_NODE_DIM_MULT,
                rgb[2] * ISOLATION_NODE_DIM_MULT,
            ];
        }

        out.push(PointInstance {
            pos_rte: pos_rte.to_array(),
            size_px: dot_size_px,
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
