#![allow(dead_code)]

//! Radar Mode inverse-AEQD hover/click picking, nearest-node lookup, and center selection.

use std::f64::consts::PI;

use glam::{DVec3, Vec2};
use sim_core::SurfaceNodeId;

use crate::camera::RteCamera;
use crate::picking::{PickBodyRef, PickConfig, PickTarget};
use crate::radar::{RadarScreenTransform, RadarViewState};
use crate::scene::{BodyCache, BodySnapshot};
use crate::spatial_grid::BodySpatialGrid;

/// Geodesic angle (radians) above which rim padding widens the spatial grid query.
const RIM_PAD_THRESHOLD_RAD: f64 = 2.6;
/// Extra angular query padding (radians) applied near the antipodal rim.
const RIM_PAD_RAD: f64 = 0.12;
/// Angular search radius (radians) used by `nearest_surface_node`.
const NEAREST_NODE_QUERY_RAD: f64 = 0.45;
/// Minimum squared length for a direction vector to be treated as non-degenerate.
const MIN_UNIT_LEN_SQ: f64 = 0.5;

/// Picks the closest visible `SurfaceNode` on `body` in full-sphere AEQD Radar Mode.
///
/// Unprojects `cursor_px` through the inverse AEQD transform without front-hemisphere culling,
/// then verifies candidates by projecting back into screen pixels against `config.pick_radius_px`.
pub fn pick_radar_surface_node(
    cursor_px: Vec2,
    viewport_px: Vec2,
    camera: &RteCamera,
    radar: &RadarViewState,
    body: &PickBodyRef<'_>,
    config: PickConfig,
) -> Option<PickTarget> {
    if body.visible_lod_count == 0
        || !body.radius_km.is_finite()
        || body.radius_km <= 0.0
        || !cursor_px.x.is_finite()
        || !cursor_px.y.is_finite()
        || !config.pick_radius_px.is_finite()
        || config.pick_radius_px < 0.0
    {
        return None;
    }

    let safe_radius_km = body.radius_km.max(1.0);
    let limb_margin_px = if config.limb_margin_px.is_finite() {
        config.limb_margin_px.max(0.0)
    } else {
        0.0
    };
    let transform = RadarScreenTransform::from_camera(camera, viewport_px, body.radius_km);
    let (x_km, y_km) = transform.screen_px_to_disc_km(cursor_px);
    let limb_margin_rad =
        transform.km_per_px * f64::from(config.pick_radius_px + limb_margin_px) / safe_radius_km;
    let hit_dir_local = radar.inverse_aeqd(x_km, y_km, body.radius_km, limb_margin_rad)?;

    let theta = (x_km.hypot(y_km) / safe_radius_km).min(PI);
    let base_ang = (transform.km_per_px * f64::from(config.pick_radius_px)) / safe_radius_km;
    let rim_pad = if theta > RIM_PAD_THRESHOLD_RAD {
        RIM_PAD_RAD
    } else {
        0.0
    };
    let angular_rad = (base_ang + rim_pad).clamp(0.06, 0.9);

    let mut best: Option<(u32, f32)> = None;
    body.spatial_grid.query_visible(
        hit_dir_local,
        angular_rad,
        body.visible_lod_count,
        |entry| {
            let aeqd = radar.forward_aeqd(entry.unit_pos, body.radius_km);
            let screen_px = transform.disc_km_to_screen_px(aeqd.x_km, aeqd.y_km);
            let px_dist = (screen_px - cursor_px).length();
            if px_dist <= config.pick_radius_px && best.is_none_or(|(_, d)| px_dist < d) {
                best = Some((entry.node_index, px_dist));
            }
        },
    );

    best.map(|(node_index, _)| {
        PickTarget::SurfaceNode(SurfaceNodeId {
            body_id: body.id,
            node_index,
        })
    })
}

/// Returns the `(node_index, unit_pos)` nearest to body-local direction `dir_local`.
///
/// Small bodies (`total_nodes <= 128`) scan all entries via `BodySpatialGrid::query_visible`;
/// dense lattices query a `0.45 rad` angular patch covering neighboring Voronoi cells.
pub fn nearest_surface_node(
    dir_local: DVec3,
    spatial_grid: &BodySpatialGrid,
    total_nodes: u32,
) -> Option<(u32, DVec3)> {
    if total_nodes == 0 {
        return None;
    }
    let dir = dir_local.normalize_or_zero();
    if !dir.is_finite() || dir.length_squared() < MIN_UNIT_LEN_SQ {
        return None;
    }

    let mut best: Option<(u32, DVec3, f64)> = None;
    spatial_grid.query_visible(dir, NEAREST_NODE_QUERY_RAD, total_nodes, |entry| {
        let dot = entry.unit_pos.dot(dir);
        if dot.is_finite() && best.is_none_or(|(_, _, best_dot)| dot > best_dot) {
            best = Some((entry.node_index, entry.unit_pos, dot));
        }
    });

    best.map(|(node_index, unit_pos, _)| (node_index, unit_pos))
}

/// Selects the initial Radar Mode center `(node_index, unit_pos_local)` for `body`.
///
/// Honors `selected` when it references a valid `SurfaceNode` on `body`; otherwise resolves
/// the node closest to the body-local sub-camera direction (falling back to `+X` if degenerate).
pub fn select_initial_radar_center(
    selected: Option<PickTarget>,
    body: &BodyCache,
    snap: &BodySnapshot,
    eye_km: DVec3,
) -> (Option<u32>, DVec3) {
    if let Some(PickTarget::SurfaceNode(SurfaceNodeId {
        body_id,
        node_index,
    })) = selected
        && body_id == body.node.id
        && let Some(&unit_pos) = body.unit_positions.get(node_index as usize)
    {
        let unit = unit_pos.normalize_or_zero();
        if unit.is_finite() && unit.length_squared() >= MIN_UNIT_LEN_SQ {
            return (Some(node_index), unit);
        }
    }

    let sub_cam_world = (eye_km - snap.heliocentric_km).normalize_or_zero();
    let sub_cam_local = (snap.orientation.conjugate() * sub_cam_world).normalize_or_zero();
    let fallback_dir = if sub_cam_local.is_finite() && sub_cam_local.length_squared() >= MIN_UNIT_LEN_SQ {
        sub_cam_local
    } else {
        DVec3::X
    };

    match nearest_surface_node(fallback_dir, &body.spatial_grid, body.node.node_count) {
        Some((idx, unit)) => (Some(idx), unit),
        None => (None, fallback_dir),
    }
}

#[cfg(test)]
#[path = "radar_picking_tests.rs"]
mod tests;
