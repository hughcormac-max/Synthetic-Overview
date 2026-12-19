//! Projection -> pick round-trip probes for 3D spherical and AEQD radar modes.

use client_wgpu::ClientApp;
use client_wgpu::picking::{PickConfig, PickTarget, pick_scene};
use client_wgpu::radar::RadarScreenTransform;
use client_wgpu::radar_picking::pick_radar_surface_node;
use glam::{DVec3, Vec2};
use serde::{Deserialize, Serialize};
use sim_core::AstroNodeId;
use sim_data::EARTH_ID;

use crate::scenario::{NodeSelector, PickProbeKind};

/// Structured outcome of a single projection -> pick round-trip verification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PickProbeResult {
    pub kind_label: String,
    pub mode: String,
    pub projected_px: Option<[f32; 2]>,
    pub expected: String,
    pub actual: String,
    pub matched: bool,
}

/// Resolves a body name (case-insensitive) to its `AstroNodeId` in `app.scene`.
pub fn resolve_body_id(app: &ClientApp, name: &str) -> Option<AstroNodeId> {
    app.scene
        .bodies
        .iter()
        .find(|b| b.node.name.eq_ignore_ascii_case(name))
        .map(|b| b.node.id)
}

/// Resolves a `NodeSelector` to a concrete `node_index` on `body_id`.
pub fn resolve_node_index(
    app: &ClientApp,
    body_id: AstroNodeId,
    selector: &NodeSelector,
) -> Result<u32, String> {
    match selector {
        NodeSelector::Index(idx) => Ok(*idx),
        NodeSelector::NearestLatLon { lat_deg, lon_deg } => {
            let b_idx = app
                .scene
                .index_of(body_id)
                .ok_or_else(|| format!("unknown body id {}", body_id.0))?;
            let target = lat_lon_to_unit(*lat_deg, *lon_deg);
            let mut best: Option<(u32, f64)> = None;
            for (i, pos) in app.scene.bodies[b_idx].unit_positions.iter().enumerate() {
                let d = pos.dot(target);
                if best.is_none_or(|(_, bd)| d > bd) {
                    best = Some((i as u32, d));
                }
            }
            best.map(|(i, _)| i)
                .ok_or_else(|| format!("body {} has no surface nodes", body_id.0))
        }
        NodeSelector::ChokepointSlug(slug) => {
            if body_id != EARTH_ID {
                return Err("chokepoint selectors are Earth-only".to_string());
            }
            let cp = app
                .scene
                .earth_telemetry
                .logistics
                .chokepoints
                .iter()
                .find(|c| c.slug.eq_ignore_ascii_case(slug))
                .ok_or_else(|| format!("unknown chokepoint slug '{slug}'"))?;
            Ok(cp.resolved_edge.0)
        }
    }
}

/// Executes a projection -> screen-pixel pick round-trip check for `kind`.
pub fn run_pick_probe(
    app: &ClientApp,
    kind: &PickProbeKind,
    viewport_px: Vec2,
) -> PickProbeResult {
    let radar_mode = app.radar.unwrap_t >= 0.5;
    let mode = if radar_mode { "radar" } else { "3d" }.to_string();
    match kind {
        PickProbeKind::SurfaceNode { body, node_index } => {
            let Some(body_id) = resolve_body_id(app, body) else {
                return miss(format!("SurfaceNode({body}:{node_index})"), mode, "unknown body");
            };
            let idx_val = if radar_mode {
                pick_visible_radar_node(app, body_id, *node_index)
            } else {
                *node_index
            };
            probe_surface_node(app, body_id, idx_val, viewport_px, radar_mode)
        }
        PickProbeKind::Chokepoint { slug } => {
            let Some(cp) = app
                .scene
                .earth_telemetry
                .logistics
                .chokepoints
                .iter()
                .find(|c| c.slug.eq_ignore_ascii_case(slug))
            else {
                return miss(format!("Chokepoint({slug})"), mode, "unknown slug");
            };
            probe_chokepoint(app, slug, cp.unit_pos, cp.resolved_edge, viewport_px, radar_mode)
        }
        PickProbeKind::AstroBeacon { body } => {
            let Some(body_id) = resolve_body_id(app, body) else {
                return miss(format!("AstroBeacon({body})"), mode, "unknown body");
            };
            probe_beacon(app, body_id, viewport_px)
        }
    }
}

fn pick_visible_radar_node(app: &ClientApp, body_id: AstroNodeId, requested: u32) -> u32 {
    if requested > 0 {
        return requested;
    }
    app.scene
        .index_of(body_id)
        .and_then(|idx| app.scene.bodies[idx].lod_node_indices.first().copied())
        .unwrap_or(requested)
}

fn probe_surface_node(
    app: &ClientApp,
    body_id: AstroNodeId,
    node_index: u32,
    viewport_px: Vec2,
    radar_mode: bool,
) -> PickProbeResult {
    let label = format!("SurfaceNode({}:{})", body_id.0, node_index);
    let mode = if radar_mode { "radar" } else { "3d" }.to_string();
    let Some(b_idx) = app.scene.index_of(body_id) else {
        return miss(label, mode, "body missing");
    };
    let body = &app.scene.bodies[b_idx];
    let snap = &app.scene.snapshots[b_idx];
    let Some(&unit_pos) = body.unit_positions.get(node_index as usize) else {
        return miss(label, mode, "node_index out of range");
    };

    let (projected, actual) = if radar_mode {
        let Some(body_ref) = app.current_pick_body_ref(body_id) else {
            return miss(label, mode, "no body_ref");
        };
        let transform =
            RadarScreenTransform::from_camera(&app.camera, viewport_px, body.node.radius_km);
        let aeqd = app.radar.forward_aeqd(unit_pos, body.node.radius_km);
        let px = transform.disc_km_to_screen_px(aeqd.x_km, aeqd.y_km);
        let hit = pick_radar_surface_node(
            px,
            viewport_px,
            &app.camera,
            &app.radar,
            &body_ref,
            PickConfig::default(),
        );
        (Some(px), hit)
    } else {
        let world_pos = snap.heliocentric_km + (snap.orientation * unit_pos) * body.node.radius_km;
        let px = app
            .camera
            .project_world_to_screen_px(world_pos, viewport_px);
        let bodies = app.scene.pick_body_refs();
        let hit = px.and_then(|p| {
            pick_scene(p, viewport_px, &app.camera, &bodies, PickConfig::default())
        });
        (px, hit)
    };

    let expected = format!("SurfaceNode({}:{})", body_id.0, node_index);
    let matched = matches!(
        actual,
        Some(PickTarget::SurfaceNode(id)) if id.body_id == body_id && id.node_index == node_index
    );
    PickProbeResult {
        kind_label: label,
        mode,
        projected_px: projected.map(|p| p.to_array()),
        expected,
        actual: format!("{actual:?}"),
        matched,
    }
}

fn probe_chokepoint(
    app: &ClientApp,
    slug: &str,
    unit_pos: DVec3,
    resolved_edge: (u32, u32),
    viewport_px: Vec2,
    radar_mode: bool,
) -> PickProbeResult {
    let label = format!("Chokepoint({slug})");
    let mode = if radar_mode { "radar" } else { "3d" }.to_string();
    let Some(b_idx) = app.scene.index_of(EARTH_ID) else {
        return miss(label, mode, "Earth missing");
    };
    let body = &app.scene.bodies[b_idx];
    let snap = &app.scene.snapshots[b_idx];

    let (projected, actual) = if radar_mode {
        let Some(body_ref) = app.current_pick_body_ref(EARTH_ID) else {
            return miss(label, mode, "no Earth body_ref");
        };
        let transform =
            RadarScreenTransform::from_camera(&app.camera, viewport_px, body.node.radius_km);
        let aeqd = app.radar.forward_aeqd(unit_pos, body.node.radius_km);
        let px = transform.disc_km_to_screen_px(aeqd.x_km, aeqd.y_km);
        let hit = pick_radar_surface_node(
            px,
            viewport_px,
            &app.camera,
            &app.radar,
            &body_ref,
            PickConfig::default(),
        );
        (Some(px), hit)
    } else {
        let world_pos = snap.heliocentric_km + (snap.orientation * unit_pos) * body.node.radius_km;
        let px = app
            .camera
            .project_world_to_screen_px(world_pos, viewport_px);
        let bodies = app.scene.pick_body_refs();
        let hit = px.and_then(|p| {
            pick_scene(p, viewport_px, &app.camera, &bodies, PickConfig::default())
        });
        (px, hit)
    };

    let matched = matches!(actual, Some(PickTarget::SurfaceNode(id)) if id.body_id == EARTH_ID);
    PickProbeResult {
        kind_label: label,
        mode,
        projected_px: projected.map(|p| p.to_array()),
        expected: format!(
            "Earth SurfaceNode (edge {}-{})",
            resolved_edge.0, resolved_edge.1
        ),
        actual: format!("{actual:?}"),
        matched,
    }
}

fn probe_beacon(app: &ClientApp, body_id: AstroNodeId, viewport_px: Vec2) -> PickProbeResult {
    let label = format!("AstroBeacon({})", body_id.0);
    let Some(b_idx) = app.scene.index_of(body_id) else {
        return miss(label, "3d".into(), "body missing");
    };
    let snap = &app.scene.snapshots[b_idx];
    let px = app
        .camera
        .project_world_to_screen_px(snap.heliocentric_km, viewport_px);
    let bodies = app.scene.pick_body_refs();
    let hit = px.and_then(|p| {
        pick_scene(p, viewport_px, &app.camera, &bodies, PickConfig::default())
    });
    let matched = matches!(hit, Some(PickTarget::AstroBeacon(id)) if id == body_id);
    PickProbeResult {
        kind_label: label,
        mode: "3d".into(),
        projected_px: px.map(|p| p.to_array()),
        expected: format!("AstroBeacon({})", body_id.0),
        actual: format!("{hit:?}"),
        matched,
    }
}

fn lat_lon_to_unit(lat_deg: f64, lon_deg: f64) -> DVec3 {
    let lat = lat_deg.to_radians();
    let lon = lon_deg.to_radians();
    let cos_lat = lat.cos();
    DVec3::new(cos_lat * lon.cos(), cos_lat * lon.sin(), lat.sin()).normalize()
}

fn miss(kind_label: String, mode: String, reason: &str) -> PickProbeResult {
    PickProbeResult {
        kind_label,
        mode,
        projected_px: None,
        expected: "hit".into(),
        actual: reason.into(),
        matched: false,
    }
}
