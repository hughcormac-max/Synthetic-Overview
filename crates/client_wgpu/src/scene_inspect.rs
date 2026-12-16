use std::f64::consts::PI;

use sim_core::{AstroNodeId, SurfaceDomain, SurfaceNodeId, unit_pos_to_lat_lon_deg};
use sim_data::EARTH_ID;

use crate::picking::PickTarget;
use crate::scene::SceneState;

const AU_KM: f64 = 149_597_870.7;

/// Inspector telemetry payload for a hovered or selected `PickTarget`.
#[derive(Debug, Clone)]
pub struct TargetTelemetry {
    pub title: String,
    pub subtitle: String,
    pub lines: Vec<String>,
}

/// Formats concise telemetry lines for the bottom-right HUD inspector.
pub fn inspect_target(scene: &SceneState, target: PickTarget) -> Option<TargetTelemetry> {
    match target {
        PickTarget::AstroBeacon(id) => inspect_body(scene, id),
        PickTarget::SurfaceNode(node_id) => inspect_surface_node(scene, node_id),
    }
}

fn inspect_body(scene: &SceneState, id: AstroNodeId) -> Option<TargetTelemetry> {
    let idx = scene.index_of(id)?;
    let body = &scene.bodies[idx].node;
    let snap = &scene.snapshots[idx];
    Some(TargetTelemetry {
        title: body.name.to_uppercase(),
        subtitle: format!("{:?} // ID {}", body.kind, body.id.0),
        lines: vec![
            format!("RAD  {:>10.1} km", body.radius_km),
            format!("DIST {:>10.4} AU", snap.heliocentric_km.length() / AU_KM),
            format!("VEL  {:>10.2} km/s", snap.velocity_km_s.length()),
            format!(
                "LOD  {:>5} / {} nodes",
                snap.visible_lod_count, body.node_count
            ),
        ],
    })
}

fn inspect_surface_node(scene: &SceneState, id: SurfaceNodeId) -> Option<TargetTelemetry> {
    let idx = scene.index_of(id.body_id)?;
    let cache = &scene.bodies[idx];
    let unit_pos = *cache.unit_positions.get(id.node_index as usize)?;
    let (lat_deg, lon_deg) = unit_pos_to_lat_lon_deg(unit_pos);
    let area_km2 = 4.0 * PI * cache.node.radius_km * cache.node.radius_km
        / f64::from(cache.node.node_count.max(1));

    let mut lines = vec![
        format!("LAT  {lat_deg:>+8.2} deg"),
        format!("LON  {lon_deg:>+8.2} deg"),
        format!("AREA {area_km2:>8.0} km^2"),
    ];

    if id.body_id == EARTH_ID
        && let Some(seed) = &scene.earth_seed
        && let Some(rec) = seed.records.get(id.node_index as usize)
    {
        lines.push(format!(
            "ELEV {:>+8.0} m  RUG {:.2}",
            rec.elevation_m, rec.ruggedness
        ));
        lines.push(format!(
            "DOM  {}  LAND {:>3.0}%",
            domain_tag(rec.substrate),
            rec.land_fraction * 100.0
        ));
    }

    Some(TargetTelemetry {
        title: format!(
            "{} // NODE #{}",
            cache.node.name.to_uppercase(),
            id.node_index
        ),
        subtitle: format!("SURFACE NODE // BODY {}", id.body_id.0),
        lines,
    })
}

fn domain_tag(domain: SurfaceDomain) -> &'static str {
    match domain {
        SurfaceDomain::Lithic => "LITHIC",
        SurfaceDomain::Hydrospheric => "HYDRO",
        SurfaceDomain::Cryospheric => "CRYO",
        SurfaceDomain::Aerostatic => "AERO",
    }
}
