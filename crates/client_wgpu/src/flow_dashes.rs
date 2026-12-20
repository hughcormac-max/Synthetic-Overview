//! Static uniform-thickness blunt vector flow dashes for logistics and power overlays.

use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

use glam::{DQuat, DVec3, Mat3, Vec3};
use sim_core::{RESOURCE_CATEGORY_COUNT, ResourceCategory, TransportMode};

use crate::flow_chain::ChainIsolationMask;
use crate::logistics_cache::LogisticsOverlayCache;
use crate::overlay_caches::PowerOverlayCache;
use crate::overlay_state::{
    COMBINED_FLOW_RGB, COMBINED_TRUNK_RGB, OverlayState, POWER_CONGESTED_RGB, POWER_FLOW_RGB,
    POWER_SHED_RGB, resource_category_rgb,
};
use crate::radar::{
    RADAR_CORRIDOR_FADE_END_DEG, RADAR_FULLY_UNWRAPPED_EPS, radar_corridor_antipodal_alpha,
};
use crate::radar_render::RadarRenderContext;
use crate::renderer::DashInstance;

/// Constant screen-space stroke width in pixels for all vector flow dashes.
pub const FLOW_DASH_WIDTH_PX: f32 = 1.8;

/// Angular threshold below which multi-resource dashes at the same node shift into parallel lanes.
pub const CO_DIRECTIONAL_THRESHOLD_RAD: f64 = 11.0 * PI / 180.0;

/// Center-to-center pixel pitch separating co-directional multi-resource lanes.
pub const CO_DIRECTIONAL_LANE_SPACING_PX: f32 = 2.2;

/// Base radial lift factor above the occlusion sphere for surface flow dashes.
pub const FLOW_DASH_LIFT: f64 = 1.003;

/// Peak radial lift factor for Fibonacci-snapped `AirCargo` vector dashes.
pub const AIR_DASH_PEAK_LIFT: f64 = 1.013;

const ISOLATION_DIM_FACTOR: f32 = 0.16;
const TRUNK_ALPHA: f32 = 0.94;
const FEEDER_ALPHA: f32 = 0.68;
const POWER_ALPHA: f32 = 0.88;
const FEEDER_RGB_SCALE: f32 = 0.82;
const MIN_POWER_FLOW_GW: f32 = 1.0e-3;
const POWER_REF_GW: f64 = 50.0;
const HORIZON_CULL_MARGIN: f64 = 0.06;

/// Body-local precomputed vector flow dash geometry cached across camera/idle frames.
#[derive(Debug, Clone, Copy)]
pub struct PrecomputedDashLocal {
    pub unit_a: Vec3,
    pub unit_tip: Vec3,
    pub lift_factor: f32,
    pub lift_radius_km: f32,
    pub width_px: f32,
    pub min_length_px: f32,
    pub perp_offset_px: f32,
    pub color_rgba: [f32; 4],
}

/// One aggregated directional flux vector anchored at a `SurfaceNode`.
#[derive(Debug, Clone, Copy)]
pub struct NodeFlowVector {
    pub node_index: u32,
    pub category: ResourceCategory,
    pub tangent_vec: DVec3,
    pub mass_kt: f64,
    pub lift_factor: f64,
    pub is_trunk: bool,
    pub highlighted: bool,
}

#[derive(Debug, Clone, Copy, Default)]
struct VectorAccum {
    tangent_sum: DVec3,
    mass_kt: f64,
    weighted_lift: f64,
    is_trunk: bool,
    highlighted: bool,
}

impl VectorAccum {
    fn add(&mut self, dir: DVec3, mass_kt: f64, lift: f64, is_trunk: bool, highlighted: bool) {
        if mass_kt <= 0.0 || !mass_kt.is_finite() {
            return;
        }
        let d = dir.normalize_or_zero();
        if d.length_squared() <= 1.0e-12 {
            return;
        }
        self.tangent_sum += d * mass_kt;
        self.mass_kt += mass_kt;
        self.weighted_lift += lift * mass_kt;
        self.is_trunk |= is_trunk;
        self.highlighted |= highlighted;
    }
}

/// Rebuilds body-local precomputed logistics & power flow dashes into `out` (reusing capacity).
pub fn build_earth_flow_dashes_local(
    out: &mut Vec<PrecomputedDashLocal>,
    overlays: &OverlayState,
    logistics: &LogisticsOverlayCache,
    power: &PowerOverlayCache,
    isolation: &ChainIsolationMask,
    unit_positions: &[DVec3],
    radius_km: f64,
) {
    out.clear();
    if overlays.show_logistics && overlays.any_resource_enabled() {
        build_logistics_dashes_local(out, overlays, logistics, isolation, unit_positions, radius_km);
    }
    if overlays.show_power {
        build_power_dashes_local(out, power, isolation, unit_positions, radius_km);
    }
}

/// Projects cached body-local flow dashes into screen/RTE `DashInstance` records.
pub fn project_precomputed_dashes_radar(
    out: &mut Vec<DashInstance>,
    local_dashes: &[PrecomputedDashLocal],
    center_km: DVec3,
    radius_km: f64,
    orient: DQuat,
    eye_km: DVec3,
    radar_ctx: Option<&RadarRenderContext<'_>>,
) {
    if local_dashes.is_empty() {
        return;
    }
    if let Some(ctx) = radar_ctx {
        let fade_cutoff = RADAR_CORRIDOR_FADE_END_DEG.to_radians();
        let fully_unwrapped = ctx.morph >= RADAR_FULLY_UNWRAPPED_EPS;
        let morph_f32 = ctx.morph as f32;
        out.reserve(local_dashes.len());
        for d in local_dashes {
            let lift = f64::from(d.lift_factor);
            let (a_rte, theta_a) =
                ctx.morph_surface_pos_rte(d.unit_a.as_dvec3(), center_km, radius_km, lift, orient);
            if fully_unwrapped && theta_a >= fade_cutoff {
                continue;
            }
            let (b_rte, _) = ctx.morph_surface_pos_rte(
                d.unit_tip.as_dvec3(), center_km, radius_km, lift, orient,
            );
            let fade = 1.0 - (1.0 - radar_corridor_antipodal_alpha(theta_a)) * morph_f32;
            let alpha = d.color_rgba[3] * fade;
            if alpha < 0.01 {
                continue;
            }
            let tip_offset = b_rte - a_rte;
            if tip_offset.length_squared() <= 1.0e-10 {
                continue;
            }
            out.push(DashInstance {
                anchor_rte: a_rte.to_array(),
                width_px: d.width_px,
                tip_offset_rte: tip_offset.to_array(),
                min_length_px: d.min_length_px,
                normal_world: [0.0, 0.0, 0.0],
                perp_offset_px: d.perp_offset_px,
                color_rgba: [d.color_rgba[0], d.color_rgba[1], d.color_rgba[2], alpha],
            });
        }
        return;
    }

    let rel_eye_local = orient.conjugate() * (eye_km - center_km);
    let dist_km = rel_eye_local.length().max(1.0);
    let eye_local_dir = (rel_eye_local / dist_km).as_vec3();
    let cull_3d = dist_km > radius_km * 1.02;
    let horizon_cos = (((radius_km * AIR_DASH_PEAK_LIFT) / dist_km).min(1.0) - HORIZON_CULL_MARGIN) as f32;
    let orient_mat = Mat3::from_quat(orient.as_quat());
    let center_rte = (center_km - eye_km).as_vec3();

    out.reserve(local_dashes.len() / 2 + 16);
    for d in local_dashes {
        if cull_3d && d.unit_a.dot(eye_local_dir) < horizon_cos {
            continue;
        }
        let n_w = orient_mat * d.unit_a;
        let tip_w = orient_mat * d.unit_tip;
        let tip_offset_rte = (tip_w - n_w) * d.lift_radius_km;
        if tip_offset_rte.length_squared() <= 1.0e-10 {
            continue;
        }
        let anchor_rte = center_rte + n_w * d.lift_radius_km;
        out.push(DashInstance {
            anchor_rte: anchor_rte.to_array(),
            width_px: d.width_px,
            tip_offset_rte: tip_offset_rte.to_array(),
            min_length_px: d.min_length_px,
            normal_world: n_w.to_array(),
            perp_offset_px: d.perp_offset_px,
            color_rgba: d.color_rgba,
        });
    }
}

/// Appends static uniform-thickness logistics & power vector flow dashes for Earth.
#[allow(clippy::too_many_arguments)]
pub fn append_earth_flow_dashes_radar(
    out: &mut Vec<DashInstance>,
    overlays: &OverlayState,
    logistics: &LogisticsOverlayCache,
    power: &PowerOverlayCache,
    isolation: &ChainIsolationMask,
    unit_positions: &[DVec3],
    center_km: DVec3,
    radius_km: f64,
    orient: DQuat,
    eye_km: DVec3,
    radar_ctx: Option<&RadarRenderContext<'_>>,
) {
    let mut local = Vec::new();
    build_earth_flow_dashes_local(
        &mut local, overlays, logistics, power, isolation, unit_positions, radius_km,
    );
    project_precomputed_dashes_radar(out, &local, center_km, radius_km, orient, eye_km, radar_ctx);
}

/// Mean Fibonacci node spacing in kilometers on a body of `radius_km` with `node_count` nodes.
pub fn approx_node_spacing_km(radius_km: f64, node_count: usize) -> f64 {
    if node_count == 0 || radius_km <= 0.0 {
        return 126.0;
    }
    (4.0 * PI * radius_km * radius_km / node_count as f64).sqrt()
}

/// Projects two points along a sphere's tangent direction into a `DashInstance`.
#[allow(clippy::too_many_arguments)]
pub fn project_dash_instance(
    unit_a: DVec3,
    tangent_dir: DVec3,
    arc_len_km: f64,
    lift_factor: f64,
    width_px: f32,
    min_length_px: f32,
    perp_offset_px: f32,
    color_rgba: [f32; 4],
    center_km: DVec3,
    radius_km: f64,
    orient: DQuat,
    eye_km: DVec3,
    radar_ctx: Option<&RadarRenderContext<'_>>,
) -> Option<DashInstance> {
    let local = make_local_dash(
        unit_a, tangent_dir, arc_len_km, lift_factor, radius_km, width_px, min_length_px,
        perp_offset_px, color_rgba,
    )?;
    let mut tmp = Vec::with_capacity(1);
    project_precomputed_dashes_radar(&mut tmp, &[local], center_km, radius_km, orient, eye_km, radar_ctx);
    tmp.pop()
}

/// Computes body-local tangent azimuth angle in radians (`0..TAU`) around `unit_pos`.
pub fn tangent_azimuth_rad(unit_pos: DVec3, tangent_dir: DVec3) -> f64 {
    let up_ref = if unit_pos.z.abs() < 0.9 { DVec3::Z } else { DVec3::X };
    let east = up_ref.cross(unit_pos).normalize_or_zero();
    let north = unit_pos.cross(east).normalize_or_zero();
    let x = tangent_dir.dot(east);
    let y = tangent_dir.dot(north);
    y.atan2(x).rem_euclid(TAU)
}

/// Assigns centered perpendicular pixel lane offsets ONLY to co-directional vectors (`<= 11 deg`).
///
/// Vectors fanned out at distinct bearings stay strictly anchored to the node center (`0.0 px`).
pub fn assign_codirectional_lane_offsets(
    azimuths_rad: &[f64],
    threshold_rad: f64,
    lane_spacing_px: f32,
) -> Vec<f32> {
    let mut offsets = Vec::new();
    let mut order = Vec::new();
    let mut ranges = Vec::new();
    assign_codirectional_lane_offsets_into(
        azimuths_rad,
        threshold_rad,
        lane_spacing_px,
        &mut offsets,
        &mut order,
        &mut ranges,
    );
    offsets
}

fn assign_codirectional_lane_offsets_into(
    azimuths_rad: &[f64],
    threshold_rad: f64,
    lane_spacing_px: f32,
    offsets: &mut Vec<f32>,
    order: &mut Vec<(usize, f64)>,
    ranges: &mut Vec<(usize, usize)>,
) {
    let n = azimuths_rad.len();
    offsets.clear();
    offsets.resize(n, 0.0);
    if n < 2 {
        return;
    }
    order.clear();
    order.extend(azimuths_rad.iter().copied().enumerate());
    order.sort_by(|a, b| a.1.total_cmp(&b.1));

    ranges.clear();
    let mut start = 0usize;
    for i in 1..n {
        if (order[i].1 - order[i - 1].1).abs() > threshold_rad {
            ranges.push((start, i));
            start = i;
        }
    }
    ranges.push((start, n));

    // Handle 0 / TAU circular wrap-around merge between last and first cluster.
    if ranges.len() >= 2 {
        let first_az = order[ranges[0].0].1;
        let last_az = order[ranges[ranges.len() - 1].1 - 1].1;
        if (TAU - last_az + first_az) <= threshold_rad {
            let tail = ranges.pop().expect("len >= 2");
            let head = ranges.remove(0);
            let total = (head.1 - head.0) + (tail.1 - tail.0);
            let half = 0.5 * (total - 1) as f32;
            for (lane, &(orig_idx, _)) in order[head.0..head.1]
                .iter()
                .chain(order[tail.0..tail.1].iter())
                .enumerate()
            {
                offsets[orig_idx] = (lane as f32 - half) * lane_spacing_px;
            }
        }
    }

    for &(s, e) in ranges.iter() {
        let len = e - s;
        if len < 2 {
            continue;
        }
        let half = 0.5 * (len - 1) as f32;
        for (lane, &(orig_idx, _)) in order[s..e].iter().enumerate() {
            offsets[orig_idx] = (lane as f32 - half) * lane_spacing_px;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn make_local_dash(
    unit_a: DVec3,
    tangent_dir: DVec3,
    arc_len_km: f64,
    lift_factor: f64,
    radius_km: f64,
    width_px: f32,
    min_length_px: f32,
    perp_offset_px: f32,
    color_rgba: [f32; 4],
) -> Option<PrecomputedDashLocal> {
    let dir = tangent_dir.normalize_or_zero();
    if dir.length_squared() <= 1.0e-12 || arc_len_km <= 0.0 || radius_km <= 0.0 {
        return None;
    }
    let ang = (arc_len_km / radius_km).clamp(1.0e-5, 0.25);
    let unit_tip = (unit_a * ang.cos() + dir * ang.sin()).normalize_or_zero();
    let ua_f32 = unit_a.as_vec3();
    let tip_f32 = unit_tip.as_vec3();
    if (tip_f32 - ua_f32).length_squared() <= 1.0e-12 {
        return None;
    }
    Some(PrecomputedDashLocal {
        unit_a: ua_f32,
        unit_tip: tip_f32,
        lift_factor: lift_factor as f32,
        lift_radius_km: (radius_km * lift_factor) as f32,
        width_px,
        min_length_px,
        perp_offset_px,
        color_rgba,
    })
}

fn build_logistics_dashes_local(
    out: &mut Vec<PrecomputedDashLocal>,
    overlays: &OverlayState,
    logistics: &LogisticsOverlayCache,
    isolation: &ChainIsolationMask,
    unit_positions: &[DVec3],
    radius_km: f64,
) {
    if !overlays.any_resource_enabled() {
        return;
    }
    let mut accums = accumulate_logistics_vectors(overlays, logistics, isolation, unit_positions);
    if accums.is_empty() {
        return;
    }
    let spacing_km = approx_node_spacing_km(radius_km, unit_positions.len());

    if overlays.combine_resources {
        emit_combined_dashes_local(out, &mut accums, unit_positions, spacing_km, radius_km);
    } else {
        emit_separate_resource_dashes_local(out, &accums, unit_positions, spacing_km, radius_km);
    }
}

fn accumulate_logistics_vectors(
    overlays: &OverlayState,
    logistics: &LogisticsOverlayCache,
    isolation: &ChainIsolationMask,
    unit_positions: &[DVec3],
) -> HashMap<(u32, u8), VectorAccum> {
    let mut accums: HashMap<(u32, u8), VectorAccum> = HashMap::new();
    for corr in &logistics.corridors {
        if corr.path_nodes.len() < 2 {
            continue;
        }
        let highlighted = isolation.corridor_highlighted(corr.id);
        let is_air = corr.mode == TransportMode::AirCargo;
        let seg_count = (corr.path_nodes.len() - 1) as f64;
        for f in &corr.flows {
            let cat = f.commodity.category;
            if !overlays.is_resource_enabled(cat) || !overlays.tier_filter.matches(f.commodity.tier) {
                continue;
            }
            for (seg_idx, pair) in corr.path_nodes.windows(2).enumerate() {
                let (Some(&ua), Some(&ub)) = (
                    unit_positions.get(pair[0] as usize),
                    unit_positions.get(pair[1] as usize),
                ) else {
                    continue;
                };
                let s_frac = seg_idx as f64 / seg_count;
                let lift = if is_air {
                    FLOW_DASH_LIFT + (AIR_DASH_PEAK_LIFT - FLOW_DASH_LIFT) * (PI * s_frac).sin()
                } else {
                    FLOW_DASH_LIFT
                };
                if f.forward_kt > 0.0 {
                    let tan = tangent_toward(ua, ub);
                    accums
                        .entry((pair[0], cat as u8))
                        .or_default()
                        .add(tan, f.forward_kt, lift, true, highlighted);
                }
                if f.reverse_kt > 0.0 {
                    let tan = tangent_toward(ub, ua);
                    accums
                        .entry((pair[1], cat as u8))
                        .or_default()
                        .add(tan, f.reverse_kt, lift, true, highlighted);
                }
            }
        }
    }

    for ff in &logistics.feeder_flows {
        let cat = ff.commodity.category;
        if ff.mass_kt <= 0.0
            || !overlays.is_resource_enabled(cat)
            || !overlays.tier_filter.matches(ff.commodity.tier)
        {
            continue;
        }
        let (Some(&ua), Some(&ub)) = (
            unit_positions.get(ff.origin as usize),
            unit_positions.get(ff.dest as usize),
        ) else {
            continue;
        };
        let highlighted = isolation.feeder_highlighted(ff.origin, ff.dest);
        let tan = tangent_toward(ua, ub);
        accums
            .entry((ff.origin, cat as u8))
            .or_default()
            .add(tan, ff.mass_kt, FLOW_DASH_LIFT, false, highlighted);
    }

    accums
}

fn emit_combined_dashes_local(
    out: &mut Vec<PrecomputedDashLocal>,
    accums: &mut HashMap<(u32, u8), VectorAccum>,
    unit_positions: &[DVec3],
    spacing_km: f64,
    radius_km: f64,
) {
    let mut combined: HashMap<u32, VectorAccum> = HashMap::with_capacity(accums.len());
    for ((node_idx, _), acc) in accums.drain() {
        let slot = combined.entry(node_idx).or_default();
        slot.tangent_sum += acc.tangent_sum;
        slot.mass_kt += acc.mass_kt;
        slot.weighted_lift += acc.weighted_lift;
        slot.is_trunk |= acc.is_trunk;
        slot.highlighted |= acc.highlighted;
    }
    let ref_mass = combined
        .values()
        .map(|a| a.mass_kt)
        .fold(10.0_f64, f64::max);
    let ln_ref = (1.0 + ref_mass).ln();

    let mut keys: Vec<u32> = combined.keys().copied().collect();
    keys.sort_unstable();
    out.reserve(keys.len());
    for node_idx in keys {
        let Some(&unit_a) = unit_positions.get(node_idx as usize) else {
            continue;
        };
        let acc = combined[&node_idx];
        let dir = acc.tangent_sum.normalize_or_zero();
        if dir.length_squared() <= 1.0e-12 || acc.mass_kt <= 0.0 {
            continue;
        }
        let lift = (acc.weighted_lift / acc.mass_kt).clamp(FLOW_DASH_LIFT, AIR_DASH_PEAK_LIFT);
        let mag_t = ((1.0 + acc.mass_kt).ln() / ln_ref).clamp(0.18, 1.0);
        let arc_km = spacing_km * (0.28 + 0.56 * mag_t);
        let min_px = (2.5 + 3.0 * mag_t) as f32;
        let (rgb, base_a) = if acc.is_trunk {
            (COMBINED_TRUNK_RGB, TRUNK_ALPHA)
        } else {
            (COMBINED_FLOW_RGB, FEEDER_ALPHA)
        };
        let alpha = if acc.highlighted { base_a } else { base_a * ISOLATION_DIM_FACTOR };
        if let Some(local) = make_local_dash(
            unit_a, dir, arc_km, lift, radius_km, FLOW_DASH_WIDTH_PX, min_px, 0.0,
            [rgb[0], rgb[1], rgb[2], alpha],
        ) {
            out.push(local);
        }
    }
}

fn emit_separate_resource_dashes_local(
    out: &mut Vec<PrecomputedDashLocal>,
    accums: &HashMap<(u32, u8), VectorAccum>,
    unit_positions: &[DVec3],
    spacing_km: f64,
    radius_km: f64,
) {
    let mut flat: Vec<NodeFlowVector> = Vec::with_capacity(accums.len());
    let mut ref_mass = 10.0_f64;
    for (&(node_idx, cat_u8), &acc) in accums {
        if acc.mass_kt <= 0.0 {
            continue;
        }
        let dir = acc.tangent_sum.normalize_or_zero();
        if dir.length_squared() <= 1.0e-12 {
            continue;
        }
        ref_mass = ref_mass.max(acc.mass_kt);
        let category = ResourceCategory::ALL[(cat_u8 as usize).min(RESOURCE_CATEGORY_COUNT - 1)];
        let lift = (acc.weighted_lift / acc.mass_kt).clamp(FLOW_DASH_LIFT, AIR_DASH_PEAK_LIFT);
        flat.push(NodeFlowVector {
            node_index: node_idx,
            category,
            tangent_vec: dir,
            mass_kt: acc.mass_kt,
            lift_factor: lift,
            is_trunk: acc.is_trunk,
            highlighted: acc.highlighted,
        });
    }
    flat.sort_unstable_by_key(|v| (v.node_index, v.category));
    let ln_ref = (1.0 + ref_mass).ln();

    let mut azimuths = Vec::with_capacity(RESOURCE_CATEGORY_COUNT);
    let mut offsets = Vec::with_capacity(RESOURCE_CATEGORY_COUNT);
    let mut order = Vec::with_capacity(RESOURCE_CATEGORY_COUNT);
    let mut ranges = Vec::with_capacity(RESOURCE_CATEGORY_COUNT);

    out.reserve(flat.len());
    let mut idx = 0usize;
    while idx < flat.len() {
        let node_idx = flat[idx].node_index;
        let mut end = idx + 1;
        while end < flat.len() && flat[end].node_index == node_idx {
            end += 1;
        }
        let slice = &flat[idx..end];
        idx = end;

        let Some(&unit_a) = unit_positions.get(node_idx as usize) else {
            continue;
        };
        azimuths.clear();
        azimuths.extend(slice.iter().map(|v| tangent_azimuth_rad(unit_a, v.tangent_vec)));
        // Tighter lane pitch when many resources overlap at one node so Radar stays crisp.
        let lane_pitch = if slice.len() > 6 {
            (CO_DIRECTIONAL_LANE_SPACING_PX * 6.0 / slice.len() as f32).max(1.0)
        } else {
            CO_DIRECTIONAL_LANE_SPACING_PX
        };
        assign_codirectional_lane_offsets_into(
            &azimuths, CO_DIRECTIONAL_THRESHOLD_RAD, lane_pitch,
            &mut offsets, &mut order, &mut ranges,
        );
        for (vec, &perp_px) in slice.iter().zip(offsets.iter()) {
            let mag_t = ((1.0 + vec.mass_kt).ln() / ln_ref).clamp(0.18, 1.0);
            let arc_km = spacing_km * (0.28 + 0.56 * mag_t);
            let min_px = (2.5 + 3.0 * mag_t) as f32;
            let raw_rgb = resource_category_rgb(vec.category);
            let (rgb, base_a) = if vec.is_trunk {
                (raw_rgb, TRUNK_ALPHA)
            } else {
                (
                    [
                        raw_rgb[0] * FEEDER_RGB_SCALE,
                        raw_rgb[1] * FEEDER_RGB_SCALE,
                        raw_rgb[2] * FEEDER_RGB_SCALE,
                    ],
                    FEEDER_ALPHA,
                )
            };
            let alpha = if vec.highlighted { base_a } else { base_a * ISOLATION_DIM_FACTOR };
            if let Some(local) = make_local_dash(
                unit_a, vec.tangent_vec, arc_km, vec.lift_factor, radius_km,
                FLOW_DASH_WIDTH_PX, min_px, perp_px, [rgb[0], rgb[1], rgb[2], alpha],
            ) {
                out.push(local);
            }
        }
    }
}

fn build_power_dashes_local(
    out: &mut Vec<PrecomputedDashLocal>,
    power: &PowerOverlayCache,
    isolation: &ChainIsolationMask,
    unit_positions: &[DVec3],
    radius_km: f64,
) {
    let spacing_km = approx_node_spacing_km(radius_km, unit_positions.len());
    let ref_gw = power
        .edges
        .iter()
        .filter(|e| e.operational)
        .map(|e| f64::from(e.flow_gw.abs()))
        .fold(POWER_REF_GW, f64::max);
    let ln_ref = (1.0 + ref_gw).ln();

    out.reserve(power.edges.len());
    for pe in &power.edges {
        if !pe.operational || pe.flow_gw.abs() < MIN_POWER_FLOW_GW {
            continue;
        }
        let (src, dst) = if pe.flow_gw >= 0.0 {
            (pe.node_a, pe.node_b)
        } else {
            (pe.node_b, pe.node_a)
        };
        let (Some(&ua), Some(&ub)) = (
            unit_positions.get(src as usize),
            unit_positions.get(dst as usize),
        ) else {
            continue;
        };
        let dir = tangent_toward(ua, ub);
        let mag = f64::from(pe.flow_gw.abs());
        let mag_t = ((1.0 + mag).ln() / ln_ref).clamp(0.20, 1.0);
        let arc_km = spacing_km * (0.26 + 0.54 * mag_t);
        let min_px = (2.5 + 3.0 * mag_t) as f32;
        let util = if pe.capacity_gw > 0.0 {
            pe.flow_gw.abs() / pe.capacity_gw
        } else {
            0.0
        };
        let rgb = if util >= 0.98 {
            POWER_SHED_RGB
        } else if util >= 0.80 {
            POWER_CONGESTED_RGB
        } else {
            POWER_FLOW_RGB
        };
        let alpha = if isolation.power_edge_highlighted(pe.corridor_id) {
            POWER_ALPHA
        } else {
            POWER_ALPHA * ISOLATION_DIM_FACTOR
        };
        if let Some(local) = make_local_dash(
            ua, dir, arc_km, FLOW_DASH_LIFT, radius_km, FLOW_DASH_WIDTH_PX, min_px, 0.0,
            [rgb[0], rgb[1], rgb[2], alpha],
        ) {
            out.push(local);
        }
    }
}

#[inline]
fn tangent_toward(unit_a: DVec3, unit_b: DVec3) -> DVec3 {
    (unit_b - unit_a * unit_a.dot(unit_b)).normalize_or_zero()
}
