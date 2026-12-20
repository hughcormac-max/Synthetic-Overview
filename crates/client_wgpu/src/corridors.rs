//! Layer 2 Earth corridor dot-chain geometry and diegetic chokepoint / stalled-cargo SDF icons.

use std::f64::consts::PI;

use glam::{DQuat, DVec3, Mat3, Vec3};
use sim_core::{ChokepointStatus, TransportMode};

use crate::flow_chain::ChainIsolationMask;
use crate::logistics_cache::{CachedCorridor, LogisticsOverlayCache};
use crate::overlay_caches::PowerOverlayCache;
use crate::overlay_state::OverlayState;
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

/// Dim idle connector alpha for background geographic context.
const IDLE_CONNECTOR_ALPHA: f32 = 0.18;
const IDLE_CONNECTOR_DIMMED_ALPHA: f32 = 0.10;
const POWER_IDLE_RGB: [f32; 3] = [0.44, 0.58, 0.68];
const POWER_IDLE_ALPHA: f32 = 0.15;
const POWER_IDLE_DIMMED_ALPHA: f32 = 0.08;
const POWER_SHORT_EDGE_KM: f64 = 220.0;
const IDLE_HORIZON_CULL_MARGIN: f64 = 0.04;

/// Body-local precomputed idle corridor / power connector dot cached across camera frames.
#[derive(Debug, Clone, Copy)]
pub struct PrecomputedIdleDotLocal {
    pub unit_pos: Vec3,
    pub lift_factor: f32,
    pub lift_radius_km: f32,
    pub size_px: f32,
    pub color_rgba: [f32; 4],
}

/// Rebuilds body-local idle logistics and lean power connector dots into `out` (reusing capacity).
pub fn build_earth_idle_dots_local(
    out: &mut Vec<PrecomputedIdleDotLocal>,
    logistics: &LogisticsOverlayCache,
    power: &PowerOverlayCache,
    isolation: &ChainIsolationMask,
    unit_positions: &[DVec3],
    radius_km: f64,
    overlays: &OverlayState,
) {
    out.clear();
    if overlays.show_logistics {
        for corridor in &logistics.corridors {
            let Some(style) = corridor_mode_style(corridor.mode) else {
                continue;
            };
            if corridor.path_nodes.len() < 2 {
                continue;
            }
            let alpha = if isolation.corridor_highlighted(corridor.id) {
                IDLE_CONNECTOR_ALPHA
            } else {
                IDLE_CONNECTOR_DIMMED_ALPHA
            };
            let color = [style.color_rgba[0], style.color_rgba[1], style.color_rgba[2], alpha];
            if corridor.mode == TransportMode::AirCargo {
                append_air_cargo_arc_local(out, corridor, unit_positions, radius_km, style, color);
            } else {
                append_surface_corridor_chain_local(
                    out, corridor, unit_positions, radius_km, style, color,
                );
            }
        }
    }
    if overlays.show_power {
        append_power_idle_dots_local(out, power, isolation, unit_positions, radius_km);
    }
}

/// Projects cached body-local idle connector dots into `PointInstance` records.
pub fn project_precomputed_idle_dots_radar(
    out: &mut Vec<PointInstance>,
    dots: &[PrecomputedIdleDotLocal],
    center_km: DVec3,
    radius_km: f64,
    orient: DQuat,
    eye_km: DVec3,
    radar_ctx: Option<&RadarRenderContext<'_>>,
) {
    if dots.is_empty() {
        return;
    }
    if let Some(ctx) = radar_ctx {
        let fade_cutoff = RADAR_CORRIDOR_FADE_END_DEG.to_radians();
        let fully_unwrapped = ctx.morph >= RADAR_FULLY_UNWRAPPED_EPS;
        let morph_f32 = ctx.morph as f32;
        out.reserve(dots.len());
        for d in dots {
            let (pos_rte, theta_rad) = ctx.morph_surface_pos_rte(
                d.unit_pos.as_dvec3(), center_km, radius_km, f64::from(d.lift_factor), orient,
            );
            if fully_unwrapped && theta_rad >= fade_cutoff {
                continue;
            }
            let fade = 1.0 - (1.0 - radar_corridor_antipodal_alpha(theta_rad)) * morph_f32;
            let faded_alpha = d.color_rgba[3] * fade;
            if faded_alpha < 0.01 {
                continue;
            }
            out.push(PointInstance {
                pos_rte: pos_rte.to_array(),
                size_px: d.size_px,
                normal_world: [0.0, 0.0, 0.0],
                node_id: 0,
                color_rgba: [d.color_rgba[0], d.color_rgba[1], d.color_rgba[2], faded_alpha],
            });
        }
        return;
    }

    let rel_eye_local = orient.conjugate() * (eye_km - center_km);
    let dist_km = rel_eye_local.length().max(1.0);
    let eye_local_dir = (rel_eye_local / dist_km).as_vec3();
    let cull_3d = dist_km > radius_km * 1.02;
    let horizon_cos =
        (((radius_km * AIR_CORRIDOR_LIFT) / dist_km).min(1.0) - IDLE_HORIZON_CULL_MARGIN) as f32;
    let orient_mat = Mat3::from_quat(orient.as_quat());
    let center_rte = (center_km - eye_km).as_vec3();

    out.reserve(dots.len() / 2 + 16);
    for d in dots {
        if cull_3d && d.unit_pos.dot(eye_local_dir) < horizon_cos {
            continue;
        }
        let n_w = orient_mat * d.unit_pos;
        let pos_rte = center_rte + n_w * d.lift_radius_km;
        out.push(PointInstance {
            pos_rte: pos_rte.to_array(),
            size_px: d.size_px,
            normal_world: n_w.to_array(),
            node_id: 0,
            color_rgba: d.color_rgba,
        });
    }
}

fn append_power_idle_dots_local(
    out: &mut Vec<PrecomputedIdleDotLocal>,
    power: &PowerOverlayCache,
    isolation: &ChainIsolationMask,
    unit_positions: &[DVec3],
    radius_km: f64,
) {
    let short_cos = (POWER_SHORT_EDGE_KM / radius_km.max(1.0)).cos();
    let lift_f32 = SURFACE_CORRIDOR_LIFT as f32;
    let lift_r = (radius_km * SURFACE_CORRIDOR_LIFT) as f32;
    out.reserve(power.edges.len());
    for pe in &power.edges {
        let (Some(&u_a), Some(&u_b)) = (
            unit_positions.get(pe.node_a as usize),
            unit_positions.get(pe.node_b as usize),
        ) else {
            continue;
        };
        let alpha = if !pe.operational {
            POWER_IDLE_DIMMED_ALPHA * 0.7
        } else if isolation.power_edge_highlighted(pe.corridor_id) {
            POWER_IDLE_ALPHA
        } else {
            POWER_IDLE_DIMMED_ALPHA
        };
        let color = [POWER_IDLE_RGB[0], POWER_IDLE_RGB[1], POWER_IDLE_RGB[2], alpha];
        let dot = u_a.dot(u_b).clamp(-1.0, 1.0);
        if dot >= short_cos {
            let mid = (u_a + u_b).normalize_or_zero();
            if mid.length_squared() > 1.0e-12 {
                out.push(PrecomputedIdleDotLocal {
                    unit_pos: mid.as_vec3(),
                    lift_factor: lift_f32,
                    lift_radius_km: lift_r,
                    size_px: 1.35,
                    color_rgba: color,
                });
            }
            continue;
        }
        let arc_km = dot.acos() * radius_km;
        let steps = ((arc_km / 110.0).round() as usize).clamp(2, 10);
        for s in 1..steps {
            let t = s as f64 / steps as f64;
            let u = slerp_unit(u_a, u_b, t);
            out.push(PrecomputedIdleDotLocal {
                unit_pos: u.as_vec3(),
                lift_factor: lift_f32,
                lift_radius_km: lift_r,
                size_px: 1.35,
                color_rgba: color,
            });
        }
    }
}

fn append_air_cargo_arc_local(
    out: &mut Vec<PrecomputedIdleDotLocal>,
    corridor: &CachedCorridor,
    unit_positions: &[DVec3],
    radius_km: f64,
    style: CorridorVisualStyle,
    color_rgba: [f32; 4],
) {
    let lift_span = style.lift_factor - SURFACE_CORRIDOR_LIFT;
    let seg_count = corridor.path_nodes.len().saturating_sub(1);
    if seg_count == 0 {
        return;
    }
    for (seg_idx, pair) in corridor.path_nodes.windows(2).enumerate() {
        let Some(&u_a) = unit_positions.get(pair[0] as usize) else {
            continue;
        };
        let Some(&u_b) = unit_positions.get(pair[1] as usize) else {
            continue;
        };
        let arc_km = u_a.dot(u_b).clamp(-1.0, 1.0).acos() * radius_km;
        let max_steps = if seg_count == 1 { MAX_AIR_ARC_DOTS } else { MAX_SURFACE_SEGMENT_DOTS };
        let steps = ((arc_km / style.dot_spacing_km).ceil() as usize).clamp(1, max_steps);
        let end_step = if seg_idx + 1 == seg_count { steps + 1 } else { steps };
        for s in 0..end_step {
            let local_t = s as f64 / steps as f64;
            let global_t = (seg_idx as f64 + local_t) / seg_count as f64;
            let u = slerp_unit(u_a, u_b, local_t);
            let lift = SURFACE_CORRIDOR_LIFT + lift_span * (PI * global_t).sin();
            out.push(PrecomputedIdleDotLocal {
                unit_pos: u.as_vec3(),
                lift_factor: lift as f32,
                lift_radius_km: (radius_km * lift) as f32,
                size_px: style.size_px,
                color_rgba,
            });
        }
    }
}

fn append_surface_corridor_chain_local(
    out: &mut Vec<PrecomputedIdleDotLocal>,
    corridor: &CachedCorridor,
    unit_positions: &[DVec3],
    radius_km: f64,
    style: CorridorVisualStyle,
    color_rgba: [f32; 4],
) {
    let seg_count = corridor.path_nodes.len() - 1;
    let lift_f32 = style.lift_factor as f32;
    let lift_r = (radius_km * style.lift_factor) as f32;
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
            out.push(PrecomputedIdleDotLocal {
                unit_pos: u.as_vec3(),
                lift_factor: lift_f32,
                lift_radius_km: lift_r,
                size_px: style.size_px,
                color_rgba,
            });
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

/// Appends dim idle logistics/power connectors and chokepoint/stalled-cargo icons.
#[allow(clippy::too_many_arguments)]
pub fn append_earth_overlay_context_radar(
    points: &mut Vec<PointInstance>,
    icons: &mut Vec<IconInstance>,
    logistics: &LogisticsOverlayCache,
    power: &PowerOverlayCache,
    isolation: &ChainIsolationMask,
    unit_positions: &[DVec3],
    center_km: DVec3,
    radius_km: f64,
    orient: DQuat,
    eye_km: DVec3,
    overlays: &OverlayState,
    radar_ctx: Option<&RadarRenderContext<'_>>,
) {
    let active_radar = radar_ctx.filter(|ctx| ctx.morph > 0.0);
    if overlays.show_logistics || overlays.show_power {
        let mut local_dots = Vec::new();
        build_earth_idle_dots_local(
            &mut local_dots, logistics, power, isolation, unit_positions, radius_km, overlays,
        );
        project_precomputed_idle_dots_radar(
            points, &local_dots, center_km, radius_km, orient, eye_km, active_radar,
        );
    }
    if overlays.show_chokepoints {
        append_earth_chokepoint_and_stalled_icons_radar(
            icons, logistics, unit_positions, center_km, radius_km, orient, eye_km, radar_ctx,
        );
    }
}

/// Appends horizon-culled corridor dot-chains for all cached Layer 2 Earth corridors.
#[cfg(test)]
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
#[cfg(test)]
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
    let lift_span = style.lift_factor - SURFACE_CORRIDOR_LIFT;
    let seg_count = corridor.path_nodes.len().saturating_sub(1);
    if seg_count == 0 {
        return;
    }
    for (seg_idx, pair) in corridor.path_nodes.windows(2).enumerate() {
        let Some(&u_a) = unit_positions.get(pair[0] as usize) else {
            continue;
        };
        let Some(&u_b) = unit_positions.get(pair[1] as usize) else {
            continue;
        };
        let arc_km = u_a.dot(u_b).clamp(-1.0, 1.0).acos() * radius_km;
        let max_steps = if seg_count == 1 {
            MAX_AIR_ARC_DOTS
        } else {
            MAX_SURFACE_SEGMENT_DOTS
        };
        let steps = ((arc_km / style.dot_spacing_km).ceil() as usize).clamp(1, max_steps);
        let end_step = if seg_idx + 1 == seg_count { steps + 1 } else { steps };
        for s in 0..end_step {
            let local_t = s as f64 / steps as f64;
            let global_t = (seg_idx as f64 + local_t) / seg_count as f64;
            let u = slerp_unit(u_a, u_b, local_t);
            let lift = SURFACE_CORRIDOR_LIFT + lift_span * (PI * global_t).sin();
            emit_corridor_dot(
                out, u, center_km, radius_km, lift, orient, eye_km, style.size_px, color_rgba,
                radar_ctx,
            );
        }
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
