use std::f64::consts::PI;

use sim_core::{
    AU_KM, AdminStatus, AstroNodeId, OrganisationId, SurfaceDomain, SurfaceNodeId,
    compute_local_solar_hour, compute_solar_irradiance, unit_pos_to_lat_lon_deg,
};
use sim_data::EARTH_ID;

use crate::lenses::{CountryLabel, NOMINAL_SOLAR_CONSTANT_W_M2};
use crate::logistics_fmt::{
    format_chokepoint_line, format_corridor_counts_line, format_logistics_line,
    format_stalled_cargo_line, format_stockpile_line,
};
use crate::picking::PickTarget;
use crate::scene::SceneState;
use crate::society_fmt::format_node_cohort_lines;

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

    append_earth_seed_lines(scene, id, &mut lines);
    append_earth_socio_lines(scene, id, &mut lines);
    append_earth_cohort_lines(scene, id, &mut lines);
    append_solar_and_utility_lines(scene, idx, id, unit_pos, &mut lines);
    append_earth_logistics_lines(scene, id, &mut lines);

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

fn append_earth_seed_lines(scene: &SceneState, id: SurfaceNodeId, lines: &mut Vec<String>) {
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
}

fn append_earth_socio_lines(scene: &SceneState, id: SurfaceNodeId, lines: &mut Vec<String>) {
    if id.body_id != EARTH_ID {
        return;
    }
    let Some(meta) = scene.earth_telemetry.node_meta.get(id.node_index as usize) else {
        return;
    };
    if !scene.earth_telemetry.hydrated && meta.sovereign_org_id.is_none() && meta.population == 0 {
        return;
    }
    let label = meta
        .sovereign_org_id
        .and_then(|org| scene.earth_telemetry.country_labels.get(&org));
    lines.push(format_sovereignty_line(
        meta.sovereign_org_id,
        label,
        meta.admin_status,
    ));
    lines.push(format!("POP  {}", format_population(meta.population)));
}

fn append_earth_cohort_lines(scene: &SceneState, id: SurfaceNodeId, lines: &mut Vec<String>) {
    if id.body_id != EARTH_ID {
        return;
    }
    if let Some(cohort) = scene.earth_telemetry.node_cohorts.get(id.node_index as usize) {
        lines.extend(format_node_cohort_lines(cohort));
    }
}

fn append_solar_and_utility_lines(
    scene: &SceneState,
    body_idx: usize,
    id: SurfaceNodeId,
    unit_pos: glam::DVec3,
    lines: &mut Vec<String>,
) {
    let solar_frame = scene.body_solar_frame(body_idx);
    if !solar_frame.is_star {
        let insol = if id.body_id == EARTH_ID {
            scene
                .earth_telemetry
                .node_meta
                .get(id.node_index as usize)
                .map_or(1.0, |m| f64::from(m.local_insolation_factor))
        } else {
            1.0
        };
        let (irrad, cos_z) = compute_solar_irradiance(
            unit_pos,
            solar_frame.sun_local_dir,
            solar_frame.r_au,
            insol,
            solar_frame.eclipse_factor,
            NOMINAL_SOLAR_CONSTANT_W_M2,
        );
        let solar_hr = compute_local_solar_hour(unit_pos, solar_frame.sun_local_dir);
        lines.push(format_solar_line(irrad as f32, solar_hr as f32, cos_z as f32));
    }

    if id.body_id == EARTH_ID
        && let Some(util) = scene
            .earth_telemetry
            .utility_snapshots
            .get(id.node_index as usize)
    {
        lines.push(format_power_line(
            util.power_gen_gw,
            util.power_load_gw,
            util.power_fulfillment,
            util.grid_id,
        ));
        lines.push(format_compute_line(
            util.compute_gen,
            util.compute_load,
            util.compute_fulfillment,
            util.dominant_comms_layer,
        ));
    }
}

fn append_earth_logistics_lines(scene: &SceneState, id: SurfaceNodeId, lines: &mut Vec<String>) {
    if id.body_id != EARTH_ID {
        return;
    }
    let Some(snap) = scene.earth_telemetry.node_logistics.get(id.node_index as usize) else {
        return;
    };
    if !snap.has_telemetry() {
        return;
    }
    lines.push(format_logistics_line(
        snap.local_logistics_throughput,
        snap.life_support_fulfillment,
        snap.consumer_fulfillment,
    ));
    lines.push(format_corridor_counts_line(snap.corridor_counts));
    for cell in &snap.top_stockpiles {
        lines.push(format_stockpile_line(cell));
    }
    if let Some((slug, status)) = &snap.chokepoint {
        lines.push(format_chokepoint_line(slug, *status));
    }
    if snap.stalled_cargo_kt > 1.0e-6 {
        lines.push(format_stalled_cargo_line(snap.stalled_cargo_kt));
    }
}

fn domain_tag(domain: SurfaceDomain) -> &'static str {
    match domain {
        SurfaceDomain::Lithic => "LITHIC",
        SurfaceDomain::Hydrospheric => "HYDRO",
        SurfaceDomain::Cryospheric => "CRYO",
        SurfaceDomain::Aerostatic => "AERO",
    }
}

pub fn admin_status_tag(status: AdminStatus) -> &'static str {
    match status {
        AdminStatus::Core => "CORE",
        AdminStatus::Territory => "TERR",
        AdminStatus::Occupied => "OCC",
        AdminStatus::Autonomous => "AUTO",
        AdminStatus::CorporateEnclave => "CORP",
    }
}

pub fn comms_layer_tag(layer: u8) -> &'static str {
    match layer {
        0 => "PUBLIC",
        1 => "PRIVATE",
        2 => "AIRGAP",
        _ => "UNKNOWN",
    }
}

pub fn format_population(pop: u64) -> String {
    let digits = pop.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub fn format_sovereignty_line(
    org_id: Option<OrganisationId>,
    label: Option<&CountryLabel>,
    admin: AdminStatus,
) -> String {
    let status = admin_status_tag(admin);
    match (org_id, label) {
        (Some(_), Some(country)) => {
            let short = truncate_ascii(&country.name, 14);
            format!("SOV  {} {short} [{status}]", country.iso_a3)
        }
        (Some(id), None) => format!("SOV  ORG#{} [{status}]", id.0),
        (None, _) => "SOV  UNCLAIMED".to_owned(),
    }
}

pub fn format_solar_line(irradiance_w_m2: f32, local_solar_hour: f32, cos_zenith: f32) -> String {
    let phase = if cos_zenith > 0.0 { "DAY" } else { "NIGHT" };
    let hour = local_solar_hour.rem_euclid(24.0);
    format!(
        "SOL  {:>4.0} W/m^2 {:>4.1}h {phase}",
        irradiance_w_m2.max(0.0),
        hour
    )
}

pub fn format_power_line(gen_gw: f32, load_gw: f32, fulfillment: f32, grid_id: u32) -> String {
    let pct = fulfillment.clamp(0.0, 1.0) * 100.0;
    format!("PWR  {gen_gw:.2}/{load_gw:.2} GW {pct:>3.0}% G#{grid_id}")
}

pub fn format_compute_line(
    compute_gen: f32,
    compute_load: f32,
    fulfillment: f32,
    layer: u8,
) -> String {
    let pct = fulfillment.clamp(0.0, 1.0) * 100.0;
    format!(
        "CMP  {compute_gen:.1}/{compute_load:.1} {pct:>3.0}% {}",
        comms_layer_tag(layer)
    )
}

fn truncate_ascii(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}
