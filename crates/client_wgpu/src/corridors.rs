//! Layer 2 Earth corridor dot-chain geometry and diegetic chokepoint / stalled-cargo SDF icons.

use std::f64::consts::PI;

use glam::{DQuat, DVec3, Vec3};
use sim_core::{ChokepointStatus, TransportMode};

use crate::logistics_cache::{CachedCorridor, LogisticsOverlayCache};
use crate::radar::{
    RADAR_CORRIDOR_FADE_END_DEG, RADAR_FULLY_UNWRAPPED_EPS, radar_corridor_antipodal_alpha,
    radar_icon_antipodal_alpha,
};
use crate::radar_render::RadarRenderContext;
use crate::renderer::{
    ICON_FLAG_FOCUSED, ICON_KIND_CHOKEPOINT, ICON_KIND_STALLED_CARGO, IconInstance, PointInstance,
};

/// Radial lift factor (`1.002 * R`) for surface corridor dot-chains above the sphere occluder.
pub const SURFACE_CORRIDOR_LIFT: f64 = 1.002;

/// Peak radial lift factor (`1.012 * R`) for great-circle `AirCargo` arc corridors.
pub const AIR_CORRIDOR_LIFT: f64 = 1.012;

/// Radial lift factor (`1.006 * R`) for front-hemisphere maritime chokepoint SDF icons.
pub const CHOKEPOINT_ICON_LIFT: f64 = 1.006;

/// Radial lift factor (`1.008 * R`) for front-hemisphere stalled-cargo SDF icons.
pub const STALLED_ICON_LIFT: f64 = 1.008;

/// Tactical warning amber-rust color for sparse `StalledCargo` SDF alert icons.
pub const STALLED_CARGO_RGBA: [f32; 4] = [0.88, 0.52, 0.22, 0.94];

const MAX_SURFACE_SEGMENT_DOTS: usize = 96;
const MAX_AIR_ARC_DOTS: usize = 160;

/// Restrained monochrome / low-saturation visual parameters per Layer 2 transport mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CorridorVisualStyle {
    pub color_rgba: [f32; 4],
    pub size_px: f32,
    pub dot_spacing_km: f64,
    pub lift_factor: f64,
}

/// Returns the subtle tactical dot-chain style for Layer 2 modes, filtering out `LocalFeeder`.
pub const fn corridor_mode_style(mode: TransportMode) -> Option<CorridorVisualStyle> {
    match mode {
        TransportMode::Rail => Some(CorridorVisualStyle {
            color_rgba: [0.80, 0.79, 0.75, 0.62],
            size_px: 1.8,
            dot_spacing_km: 55.0,
            lift_factor: SURFACE_CORRIDOR_LIFT,
        }),
        TransportMode::Pipeline => Some(CorridorVisualStyle {
            color_rgba: [0.58, 0.64, 0.68, 0.56],
            size_px: 1.6,
            dot_spacing_km: 45.0,
            lift_factor: SURFACE_CORRIDOR_LIFT,
        }),
        TransportMode::Maritime => Some(CorridorVisualStyle {
            color_rgba: [0.64, 0.70, 0.76, 0.50],
            size_px: 1.9,
            dot_spacing_km: 95.0,
            lift_factor: SURFACE_CORRIDOR_LIFT,
        }),
        TransportMode::AirCargo => Some(CorridorVisualStyle {
            color_rgba: [0.90, 0.88, 0.82, 0.46],
            size_px: 1.5,
            dot_spacing_km: 140.0,
            lift_factor: AIR_CORRIDOR_LIFT,
        }),
        TransportMode::LocalFeeder => None,
    }
}

/// Maps `ChokepointStatus` to its restrained tactical telemetry color.
pub const fn chokepoint_status_rgba(status: ChokepointStatus) -> [f32; 4] {
    match status {
        ChokepointStatus::Open => [0.94, 0.92, 0.87, 0.86],
        ChokepointStatus::Restricted => [0.84, 0.64, 0.26, 0.92],
        ChokepointStatus::Closed => [0.76, 0.32, 0.25, 0.94],
        ChokepointStatus::Blockaded => [0.92, 0.22, 0.20, 0.98],
    }
}

/// Returns `true` when a surface point with outward unit normal faces the camera (`dot >= 0`).
pub fn is_front_hemisphere(world_pos: DVec3, normal_world: DVec3, eye_km: DVec3) -> bool {
    normal_world.dot(eye_km - world_pos) >= 0.0
}

/// Spherical linear interpolation between two unit-sphere directions (`t in [0, 1]`).
pub fn slerp_unit(a: DVec3, b: DVec3, t: f64) -> DVec3 {
    let dot = a.dot(b).clamp(-1.0, 1.0);
    let omega = dot.acos();
    if omega < 1.0e-5 {
        return a.lerp(b, t).normalize_or_zero();
    }
    let sin_omega = omega.sin();
    if sin_omega.abs() < 1.0e-6 {
        let ortho = if a.z.abs() < 0.9 { DVec3::Z } else { DVec3::X };
        let mid = a.cross(ortho).normalize_or_zero();
        let angle = PI * t;
        return (a * angle.cos() + mid * angle.sin()).normalize_or_zero();
    }
    let w_a = ((1.0 - t) * omega).sin() / sin_omega;
    let w_b = (t * omega).sin() / sin_omega;
    (a * w_a + b * w_b).normalize_or_zero()
}

/// Toggle flags controlling Layer 2 logistics corridors and chokepoint/stalled-cargo icons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayVisibility {
    pub show_corridors: bool,
    pub show_chokepoints: bool,
}

impl Default for OverlayVisibility {
    fn default() -> Self {
        Self {
            show_corridors: true,
            show_chokepoints: true,
        }
    }
}

/// Appends enabled Earth Layer 2 corridor dot-chains and chokepoint/stalled-cargo SDF icons.
#[allow(dead_code, clippy::too_many_arguments)]
pub fn append_earth_logistics_overlays(
    points: &mut Vec<PointInstance>,
    icons: &mut Vec<IconInstance>,
    overlay: &LogisticsOverlayCache,
    unit_positions: &[DVec3],
    center_km: DVec3,
    radius_km: f64,
    orient: DQuat,
    eye_km: DVec3,
    visibility: OverlayVisibility,
) {
    append_earth_logistics_overlays_radar(
        points, icons, overlay, unit_positions, center_km, radius_km, orient, eye_km, visibility,
        None,
    );
}

/// Appends enabled Earth Layer 2 overlays, optionally morphing onto the AEQD radar plane.
#[allow(clippy::too_many_arguments)]
pub fn append_earth_logistics_overlays_radar(
    points: &mut Vec<PointInstance>,
    icons: &mut Vec<IconInstance>,
    overlay: &LogisticsOverlayCache,
    unit_positions: &[DVec3],
    center_km: DVec3,
    radius_km: f64,
    orient: DQuat,
    eye_km: DVec3,
    visibility: OverlayVisibility,
    radar_ctx: Option<&RadarRenderContext<'_>>,
) {
    if visibility.show_corridors {
        append_earth_corridor_dots_radar(
            points, overlay, unit_positions, center_km, radius_km, orient, eye_km, radar_ctx,
        );
    }
    if visibility.show_chokepoints {
        append_earth_chokepoint_and_stalled_icons_radar(
            icons, overlay, unit_positions, center_km, radius_km, orient, eye_km, radar_ctx,
        );
    }
}

/// Appends horizon-culled corridor dot-chains for all cached Layer 2 Earth corridors.
#[allow(dead_code)]
pub fn append_earth_corridor_dots(
    out: &mut Vec<PointInstance>,
    overlay: &LogisticsOverlayCache,
    unit_positions: &[DVec3],
    center_km: DVec3,
    radius_km: f64,
    orient: DQuat,
    eye_km: DVec3,
) {
    append_earth_corridor_dots_radar(
        out, overlay, unit_positions, center_km, radius_km, orient, eye_km, None,
    );
}

/// Appends corridor dot-chains, optionally morphing onto the AEQD plane with antipodal fade.
#[allow(clippy::too_many_arguments)]
pub fn append_earth_corridor_dots_radar(
    out: &mut Vec<PointInstance>,
    overlay: &LogisticsOverlayCache,
    unit_positions: &[DVec3],
    center_km: DVec3,
    radius_km: f64,
    orient: DQuat,
    eye_km: DVec3,
    radar_ctx: Option<&RadarRenderContext<'_>>,
) {
    let active_radar = radar_ctx.filter(|ctx| ctx.morph > 0.0);
    for corridor in &overlay.corridors {
        let Some(style) = corridor_mode_style(corridor.mode) else {
            continue;
        };
        if corridor.path_nodes.len() < 2 {
            continue;
        }
        let color = corridor_active_color(style.color_rgba, corridor.in_transit_kt);
        if corridor.mode == TransportMode::AirCargo {
            append_air_cargo_arc(
                out, corridor, unit_positions, center_km, radius_km, orient, eye_km, style, color,
                active_radar,
            );
        } else {
            append_surface_corridor_chain(
                out, corridor, unit_positions, center_km, radius_km, orient, eye_km, style, color,
                active_radar,
            );
        }
    }
}

/// Appends front-hemisphere-culled SDF icons for Earth chokepoints and sparse stalled cargo.
#[allow(dead_code)]
pub fn append_earth_chokepoint_and_stalled_icons(
    icons: &mut Vec<IconInstance>,
    overlay: &LogisticsOverlayCache,
    unit_positions: &[DVec3],
    center_km: DVec3,
    radius_km: f64,
    orient: DQuat,
    eye_km: DVec3,
) {
    append_earth_chokepoint_and_stalled_icons_radar(
        icons, overlay, unit_positions, center_km, radius_km, orient, eye_km, None,
    );
}

/// Appends chokepoint and stalled-cargo SDF icons, optionally morphed onto the AEQD plane.
#[allow(clippy::too_many_arguments)]
pub fn append_earth_chokepoint_and_stalled_icons_radar(
    icons: &mut Vec<IconInstance>,
    overlay: &LogisticsOverlayCache,
    unit_positions: &[DVec3],
    center_km: DVec3,
    radius_km: f64,
    orient: DQuat,
    eye_km: DVec3,
    radar_ctx: Option<&RadarRenderContext<'_>>,
) {
    let active_radar = radar_ctx.filter(|ctx| ctx.morph > 0.0);
    for cp in &overlay.chokepoints {
        let base_rgba = chokepoint_status_rgba(cp.status);
        let Some((pos_rte, color_rgba)) = project_overlay_icon(
            cp.unit_pos, center_km, radius_km, CHOKEPOINT_ICON_LIFT, orient, eye_km, base_rgba,
            active_radar,
        ) else {
            continue;
        };
        let alert = matches!(cp.status, ChokepointStatus::Closed | ChokepointStatus::Blockaded);
        icons.push(IconInstance {
            pos_rte: pos_rte.to_array(),
            size_px: if alert { 15.0 } else { 13.0 },
            color_rgba,
            kind: ICON_KIND_CHOKEPOINT,
            flags: if alert { ICON_FLAG_FOCUSED } else { 0 },
            _pad: [0, 0],
        });
    }
    for stalled in &overlay.stalled_cargo {
        let Some(&unit_pos) = unit_positions.get(stalled.node_index as usize) else {
            continue;
        };
        let Some((pos_rte, color_rgba)) = project_overlay_icon(
            unit_pos, center_km, radius_km, STALLED_ICON_LIFT, orient, eye_km, STALLED_CARGO_RGBA,
            active_radar,
        ) else {
            continue;
        };
        icons.push(IconInstance {
            pos_rte: pos_rte.to_array(),
            size_px: 12.0,
            color_rgba,
            kind: ICON_KIND_STALLED_CARGO,
            flags: ICON_FLAG_FOCUSED,
            _pad: [0, 0],
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn project_overlay_icon(
    unit_pos: DVec3,
    center_km: DVec3,
    radius_km: f64,
    lift_factor: f64,
    orient: DQuat,
    eye_km: DVec3,
    base_rgba: [f32; 4],
    radar_ctx: Option<&RadarRenderContext<'_>>,
) -> Option<(Vec3, [f32; 4])> {
    if let Some(ctx) = radar_ctx {
        let (pos_rte, theta_rad) =
            ctx.morph_surface_pos_rte(unit_pos, center_km, radius_km, lift_factor, orient);
        let fade = 1.0 - (1.0 - radar_icon_antipodal_alpha(theta_rad)) * (ctx.morph as f32);
        let alpha = base_rgba[3] * fade;
        if alpha < 0.01 {
            return None;
        }
        return Some((pos_rte, [base_rgba[0], base_rgba[1], base_rgba[2], alpha]));
    }
    let n_world = (orient * unit_pos).normalize_or_zero();
    let world_pos = center_km + n_world * (radius_km * lift_factor);
    if !is_front_hemisphere(world_pos, n_world, eye_km) {
        return None;
    }
    Some(((world_pos - eye_km).as_vec3(), base_rgba))
}

fn corridor_active_color(base: [f32; 4], in_transit_kt: f64) -> [f32; 4] {
    let alpha = if in_transit_kt > 0.0 { (base[3] + 0.14).min(0.82) } else { base[3] };
    [base[0], base[1], base[2], alpha]
}

#[allow(clippy::too_many_arguments)]
fn append_air_cargo_arc(
    out: &mut Vec<PointInstance>,
    corridor: &CachedCorridor,
    unit_positions: &[DVec3],
    center_km: DVec3,
    radius_km: f64,
    orient: DQuat,
    eye_km: DVec3,
    style: CorridorVisualStyle,
    color_rgba: [f32; 4],
    radar_ctx: Option<&RadarRenderContext<'_>>,
) {
    let Some(&u_start) = unit_positions.get(corridor.path_nodes[0] as usize) else {
        return;
    };
    let Some(&u_end) = unit_positions.get(*corridor.path_nodes.last().unwrap() as usize) else {
        return;
    };
    let arc_km = u_start.dot(u_end).clamp(-1.0, 1.0).acos() * radius_km;
    let steps = ((arc_km / style.dot_spacing_km).ceil() as usize).clamp(2, MAX_AIR_ARC_DOTS);
    let lift_span = style.lift_factor - SURFACE_CORRIDOR_LIFT;
    for s in 0..=steps {
        let t = s as f64 / steps as f64;
        let u = slerp_unit(u_start, u_end, t);
        let lift = SURFACE_CORRIDOR_LIFT + lift_span * (PI * t).sin();
        emit_corridor_dot(
            out, u, center_km, radius_km, lift, orient, eye_km, style.size_px, color_rgba,
            radar_ctx,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn append_surface_corridor_chain(
    out: &mut Vec<PointInstance>,
    corridor: &CachedCorridor,
    unit_positions: &[DVec3],
    center_km: DVec3,
    radius_km: f64,
    orient: DQuat,
    eye_km: DVec3,
    style: CorridorVisualStyle,
    color_rgba: [f32; 4],
    radar_ctx: Option<&RadarRenderContext<'_>>,
) {
    let seg_count = corridor.path_nodes.len() - 1;
    for (seg_idx, pair) in corridor.path_nodes.windows(2).enumerate() {
        let Some(&u_a) = unit_positions.get(pair[0] as usize) else {
            continue;
        };
        let Some(&u_b) = unit_positions.get(pair[1] as usize) else {
            continue;
        };
        let arc_km = u_a.dot(u_b).clamp(-1.0, 1.0).acos() * radius_km;
        let steps = ((arc_km / style.dot_spacing_km).round() as usize)
            .clamp(1, MAX_SURFACE_SEGMENT_DOTS);
        let end_step = if seg_idx + 1 == seg_count { steps + 1 } else { steps };
        for s in 0..end_step {
            let t = s as f64 / steps as f64;
            let u = slerp_unit(u_a, u_b, t);
            emit_corridor_dot(
                out, u, center_km, radius_km, style.lift_factor, orient, eye_km, style.size_px,
                color_rgba, radar_ctx,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_corridor_dot(
    out: &mut Vec<PointInstance>,
    unit_pos: DVec3,
    center_km: DVec3,
    radius_km: f64,
    lift_factor: f64,
    orient: DQuat,
    eye_km: DVec3,
    size_px: f32,
    color_rgba: [f32; 4],
    radar_ctx: Option<&RadarRenderContext<'_>>,
) {
    if let Some(ctx) = radar_ctx {
        let (pos_rte, theta_rad) =
            ctx.morph_surface_pos_rte(unit_pos, center_km, radius_km, lift_factor, orient);
        if ctx.morph >= RADAR_FULLY_UNWRAPPED_EPS
            && theta_rad >= RADAR_CORRIDOR_FADE_END_DEG.to_radians()
        {
            return;
        }
        let fade = 1.0 - (1.0 - radar_corridor_antipodal_alpha(theta_rad)) * (ctx.morph as f32);
        let faded_alpha = color_rgba[3] * fade;
        if faded_alpha < 0.01 {
            return;
        }
        out.push(PointInstance {
            pos_rte: pos_rte.to_array(),
            size_px,
            normal_world: [0.0, 0.0, 0.0],
            node_id: 0,
            color_rgba: [color_rgba[0], color_rgba[1], color_rgba[2], faded_alpha],
        });
        return;
    }
    let n_world = (orient * unit_pos).normalize_or_zero();
    let pos_rte = (center_km + n_world * (radius_km * lift_factor) - eye_km).as_vec3();
    out.push(PointInstance {
        pos_rte: pos_rte.to_array(),
        size_px,
        normal_world: n_world.as_vec3().to_array(),
        node_id: 0,
        color_rgba,
    });
}

#[cfg(test)]
#[path = "corridors_tests.rs"]
mod tests;
