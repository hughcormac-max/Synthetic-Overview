//! Pure surface-node telemetry lens palettes and O(1) per-node telemetry cache types.

use std::collections::HashMap;

use glam::DVec3;
use sim_core::{
    AU_KM, AdminStatus, BodyKind, NodeUtilitySnapshot, OrganisationId, TelemetryLens,
    compute_eclipse_factor, compute_solar_irradiance,
};

use crate::logistics_cache::{LogisticsOverlayCache, NodeLogisticsSnapshot};
use crate::society_cache::{MacroSummarySnapshot, NodeCohortSnapshot, OrgInspectorSnapshot};
use crate::telemetry_detail::{AgentCardSnapshot, GovernanceSummarySnapshot};

/// Uniform bone-white telemetry neutral RGB (`TelemetryLens::BoneWhite`).
pub const BONE_WHITE_RGB: [f32; 3] = [0.92, 0.90, 0.85];

/// High-population / healthy-grid crisp bone-white highlight RGB.
pub const CRISP_BONE_RGB: [f32; 3] = [0.95, 0.93, 0.88];

/// Unclaimed ocean muted dark slate RGB (`TelemetryLens::SovereigntyPop`).
pub const UNCLAIMED_OCEAN_RGB: [f32; 3] = [0.11, 0.14, 0.18];

/// Unclaimed land / non-Earth neutral slate RGB (`TelemetryLens::SovereigntyPop`).
pub const UNCLAIMED_LAND_RGB: [f32; 3] = [0.24, 0.26, 0.29];

/// Nightside base charcoal-slate RGB (`TelemetryLens::SolarPowerGrid`).
pub const NIGHT_CHARCOAL_RGB: [f32; 3] = [0.10, 0.12, 0.16];

/// Terminator twilight slate RGB (`TelemetryLens::SolarPowerGrid`).
pub const TWILIGHT_SLATE_RGB: [f32; 3] = [0.24, 0.26, 0.30];

/// Peak sunlit monochrome bone-slate RGB (`TelemetryLens::SolarPowerGrid`).
pub const DAY_MONOCHROME_RGB: [f32; 3] = [0.85, 0.84, 0.80];

/// Grid brownout accent (`0.50 <= power_fulfillment < 0.95`) amber-ochre RGB.
pub const GRID_BROWNOUT_AMBER_RGB: [f32; 3] = [0.82, 0.62, 0.24];

/// Grid load-shedding accent (`power_fulfillment < 0.50`) muted rust-red RGB.
pub const GRID_SHED_RUST_RGB: [f32; 3] = [0.74, 0.30, 0.24];

/// Nominal Earth top-of-atmosphere solar constant in W/m^2.
pub const NOMINAL_SOLAR_CONSTANT_W_M2: f64 = 1_361.0;

/// Monochrome HUD top-bar buttons in canonical cycle order.
pub const LENS_BUTTONS: [(&str, TelemetryLens); 4] = [
    ("BONE", TelemetryLens::BoneWhite),
    ("GEO", TelemetryLens::Geography),
    ("SOV/POP", TelemetryLens::SovereigntyPop),
    ("SOLAR/PWR", TelemetryLens::SolarPowerGrid),
];

/// Restrained monochrome / muted tactical sovereign base tints (low saturation, calm luminance).
const SOVEREIGN_TACTICAL_PALETTE: [[f32; 3]; 16] = [
    [0.36, 0.40, 0.44], // muted steel slate
    [0.42, 0.41, 0.36], // warm stone grey
    [0.35, 0.41, 0.38], // muted sage slate
    [0.43, 0.38, 0.37], // muted taupe slate
    [0.33, 0.38, 0.44], // cool naval grey
    [0.44, 0.42, 0.34], // muted khaki olive
    [0.39, 0.38, 0.43], // muted pewter violet
    [0.34, 0.42, 0.41], // muted fjord slate
    [0.45, 0.40, 0.35], // muted sand ochre
    [0.38, 0.42, 0.36], // muted lichen grey
    [0.42, 0.37, 0.40], // muted plum slate
    [0.35, 0.40, 0.42], // muted harbor grey
    [0.44, 0.43, 0.39], // pale limestone grey
    [0.37, 0.39, 0.36], // dark olive slate
    [0.41, 0.39, 0.35], // muted bronze grey
    [0.36, 0.37, 0.41], // charcoal indigo slate
];

/// Cached ISO-A3 and display name for a sovereign country organisation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CountryLabel {
    pub iso_a3: String,
    pub name: String,
}

/// Cached per-node Earth socio-political and environmental metadata for O(1) lookup.
#[derive(Debug, Clone, Copy, Default)]
pub struct EarthNodeMeta {
    pub sovereign_org_id: Option<OrganisationId>,
    pub admin_status: AdminStatus,
    pub population: u64,
    pub land_fraction: f32,
    pub local_insolation_factor: f32,
}

/// O(1)-indexed Earth telemetry cache stored on `SceneState` for rendering and inspection.
#[derive(Debug, Clone, Default)]
pub struct EarthTelemetryCache {
    pub hydrated: bool,
    pub node_meta: Vec<EarthNodeMeta>,
    pub utility_snapshots: Vec<NodeUtilitySnapshot>,
    pub country_labels: HashMap<OrganisationId, CountryLabel>,
    pub logistics: LogisticsOverlayCache,
    pub node_logistics: Vec<NodeLogisticsSnapshot>,
    pub node_cohorts: Vec<NodeCohortSnapshot>,
    pub orgs: Vec<OrgInspectorSnapshot>,
    pub macro_summary: Option<MacroSummarySnapshot>,
    pub agents: Vec<AgentCardSnapshot>,
    pub governance_summary: Option<GovernanceSummarySnapshot>,
}

/// Pure scalar inputs for evaluating a single node's `SolarPowerGrid` color.
#[derive(Debug, Clone, Copy, Default)]
pub struct SolarPowerColorInput {
    pub solar_irradiance_w_m2: f32,
    pub cos_zenith: f32,
    pub power_gen_gw: f32,
    pub power_load_gw: f32,
    pub power_fulfillment: f32,
}

/// Per-body live solar frame precomputed once per frame aligned with `AstroPosition`.
#[derive(Debug, Clone, Copy)]
pub struct BodySolarFrame {
    pub sun_local_dir: DVec3,
    pub r_au: f64,
    pub eclipse_factor: f64,
    pub is_star: bool,
}

/// Cycles `TelemetryLens` across all 4 modes on `KeyCode::KeyL`.
pub fn next_lens(lens: TelemetryLens) -> TelemetryLens {
    match lens {
        TelemetryLens::BoneWhite => TelemetryLens::Geography,
        TelemetryLens::Geography => TelemetryLens::SovereigntyPop,
        TelemetryLens::SovereigntyPop => TelemetryLens::SolarPowerGrid,
        TelemetryLens::SolarPowerGrid => TelemetryLens::BoneWhite,
    }
}

/// Computes the body-local solar vector, distance in AU, and parent eclipse factor.
pub fn compute_body_solar_frame(
    kind: BodyKind,
    body_pos_km: DVec3,
    orientation: glam::DQuat,
    sun_pos_km: DVec3,
    parent_occluder: Option<(DVec3, f64)>,
) -> BodySolarFrame {
    let to_sun = sun_pos_km - body_pos_km;
    let dist_km = to_sun.length();
    if kind == BodyKind::Star || dist_km <= 1.0e-6 {
        return BodySolarFrame {
            sun_local_dir: DVec3::Z,
            r_au: 1.0,
            eclipse_factor: 1.0,
            is_star: true,
        };
    }

    let dir_to_sun_world = to_sun / dist_km;
    let sun_local_dir = (orientation.conjugate() * dir_to_sun_world).normalize_or_zero();
    let eclipse_factor = parent_occluder.map_or(1.0, |(occ_pos, occ_rad)| {
        compute_eclipse_factor(body_pos_km, sun_pos_km, occ_pos, occ_rad)
    });
    BodySolarFrame {
        sun_local_dir,
        r_au: (dist_km / AU_KM).max(1.0e-6),
        eclipse_factor,
        is_star: false,
    }
}

/// Evaluates the final RGB color for a surface node under any of the 4 `TelemetryLens` variants.
pub fn evaluate_node_lens_color(
    lens: TelemetryLens,
    geo_rgb: [f32; 3],
    unit_pos: DVec3,
    solar_frame: &BodySolarFrame,
    meta: Option<&EarthNodeMeta>,
    utility: Option<&NodeUtilitySnapshot>,
) -> [f32; 3] {
    match lens {
        TelemetryLens::BoneWhite => BONE_WHITE_RGB,
        TelemetryLens::Geography => geo_rgb,
        TelemetryLens::SovereigntyPop => match meta {
            Some(m) => sovereignty_pop_color(m.sovereign_org_id, m.population, m.land_fraction < 0.5),
            None => UNCLAIMED_LAND_RGB,
        },
        TelemetryLens::SolarPowerGrid => {
            if solar_frame.is_star {
                return CRISP_BONE_RGB;
            }
            let insol = meta.map_or(1.0, |m| f64::from(m.local_insolation_factor));
            let (irrad, _) = compute_solar_irradiance(
                unit_pos,
                solar_frame.sun_local_dir,
                solar_frame.r_au,
                insol,
                solar_frame.eclipse_factor,
                NOMINAL_SOLAR_CONSTANT_W_M2,
            );
            let raw_cos = unit_pos.dot(solar_frame.sun_local_dir) as f32;
            let (gen_gw, load_gw, fulfill) = utility.map_or((0.0, 0.0, 1.0), |u| {
                (u.power_gen_gw, u.power_load_gw, u.power_fulfillment)
            });
            solar_power_grid_color(SolarPowerColorInput {
                solar_irradiance_w_m2: irrad as f32,
                cos_zenith: raw_cos,
                power_gen_gw: gen_gw,
                power_load_gw: load_gw,
                power_fulfillment: fulfill,
            })
        }
    }
}

/// Deterministic restrained tactical base RGB for a sovereign organisation ID.
pub fn sovereign_base_rgb(org_id: OrganisationId) -> [f32; 3] {
    let mut x = org_id.0.wrapping_mul(0x9E37_79B9);
    x ^= x >> 16;
    x = x.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 13;
    SOVEREIGN_TACTICAL_PALETTE[(x as usize) % SOVEREIGN_TACTICAL_PALETTE.len()]
}

/// Computes `TelemetryLens::SovereigntyPop` RGB for a single surface node.
pub fn sovereignty_pop_color(
    sovereign_org_id: Option<OrganisationId>,
    population: u64,
    is_ocean: bool,
) -> [f32; 3] {
    let Some(org_id) = sovereign_org_id else {
        return if is_ocean {
            UNCLAIMED_OCEAN_RGB
        } else {
            UNCLAIMED_LAND_RGB
        };
    };

    let base = sovereign_base_rgb(org_id);
    if population == 0 {
        return base;
    }

    let pop_log = (1.0_f64 + population as f64).log10();
    let hub_t = ((pop_log - 1.5) / 6.0).clamp(0.0, 1.0) as f32;
    lerp_rgb(base, CRISP_BONE_RGB, hub_t * 0.92)
}

/// Computes `TelemetryLens::SolarPowerGrid` RGB for a single surface node.
pub fn solar_power_grid_color(input: SolarPowerColorInput) -> [f32; 3] {
    let has_grid = input.power_load_gw > 1.0e-6 || input.power_gen_gw > 1.0e-6;
    let base = if input.cos_zenith <= 0.0 {
        let twilight_t = ((input.cos_zenith + 0.14) / 0.14).clamp(0.0, 1.0);
        lerp_rgb(NIGHT_CHARCOAL_RGB, TWILIGHT_SLATE_RGB, twilight_t * 0.65)
    } else {
        let irrad_t =
            (input.solar_irradiance_w_m2 / NOMINAL_SOLAR_CONSTANT_W_M2 as f32).clamp(0.0, 1.0);
        let solar_t = (0.65 * irrad_t + 0.35 * input.cos_zenith.clamp(0.0, 1.0)).powf(0.82);
        lerp_rgb(TWILIGHT_SLATE_RGB, DAY_MONOCHROME_RGB, solar_t)
    };

    if !has_grid {
        return base;
    }

    let health_color = grid_health_accent(input.power_fulfillment);
    let activity = (input.power_load_gw.max(input.power_gen_gw) * 2.5 + 0.55).clamp(0.55, 1.0);
    if input.cos_zenith <= 0.0 {
        let glow_t = if input.power_fulfillment >= 0.95 {
            0.78 * activity
        } else {
            0.90
        };
        lerp_rgb(base, health_color, glow_t)
    } else if input.power_fulfillment >= 0.95 {
        lerp_rgb(base, CRISP_BONE_RGB, 0.25 * activity)
    } else {
        lerp_rgb(base, health_color, 0.68)
    }
}

/// Maps grid power fulfillment fraction to its tactical health accent color.
pub fn grid_health_accent(power_fulfillment: f32) -> [f32; 3] {
    if power_fulfillment >= 0.95 {
        CRISP_BONE_RGB
    } else if power_fulfillment >= 0.50 {
        GRID_BROWNOUT_AMBER_RGB
    } else {
        GRID_SHED_RUST_RGB
    }
}

/// Linear RGB interpolation with `t` clamped to `[0.0, 1.0]`.
pub fn lerp_rgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let s = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * s,
        a[1] + (b[1] - a[1]) * s,
        a[2] + (b[2] - a[2]) * s,
    ]
}

#[cfg(test)]
#[path = "lenses_tests.rs"]
mod tests;
