//! Pure surface-node telemetry lens palettes and O(1) per-node telemetry cache types.

use std::collections::HashMap;

use glam::DVec3;
use sim_core::{
    AU_KM, AdminStatus, BodyKind, NodeUtilitySnapshot, OrganisationId, TelemetryLens,
    compute_eclipse_factor, compute_solar_irradiance,
};

use crate::logistics_cache::{LogisticsOverlayCache, NodeLogisticsSnapshot};
use crate::overlay_caches::{EarthRecipeCache, NodePotentialTable, PowerOverlayCache};
use crate::overlay_state::OverlayState;
use crate::society_cache::{MacroSummarySnapshot, NodeCohortSnapshot, OrgInspectorSnapshot};
use crate::telemetry_detail::{AgentCardSnapshot, GovernanceSummarySnapshot};

/// Uniform bone-white telemetry neutral RGB (retained for beacons, icons, and orbit dot chains).
pub const BONE_WHITE_RGB: [f32; 3] = [0.92, 0.90, 0.85];

/// High-population / healthy-grid crisp bone-white highlight RGB.
pub const CRISP_BONE_RGB: [f32; 3] = [0.95, 0.93, 0.88];

/// Neutral slate ocean base RGB (`TelemetryLens::DarkNeutral`).
pub const DARK_OCEAN_RGB: [f32; 3] = [0.12, 0.14, 0.17];

/// Neutral slate land base RGB (`TelemetryLens::DarkNeutral`, ~0.20).
pub const DARK_LAND_RGB: [f32; 3] = [0.20, 0.22, 0.25];

/// Inactive / ocean scarcity potential slate RGB (`TelemetryLens::Potential`).
pub const POTENTIAL_INACTIVE_RGB: [f32; 3] = [0.11, 0.13, 0.16];

/// Surplus scarcity potential (`P / P_base < 0.98`) cool teal-blue RGB.
pub const POTENTIAL_SURPLUS_RGB: [f32; 3] = [0.26, 0.56, 0.72];

/// Balanced scarcity potential (`P / P_base ~ 1.0`) neutral slate RGB.
pub const POTENTIAL_BALANCED_RGB: [f32; 3] = [0.34, 0.36, 0.40];

/// Deficit scarcity potential (`P / P_base ~ 1.6`) warm amber RGB.
pub const POTENTIAL_AMBER_RGB: [f32; 3] = [0.84, 0.60, 0.24];

/// Severe deficit scarcity potential (`P / P_base >= 2.5`) rust-red RGB.
pub const POTENTIAL_RUST_RGB: [f32; 3] = [0.80, 0.28, 0.22];

/// Nightside damping multiplier for the independent `TERMINATOR` overlay.
pub const TERMINATOR_NIGHT_MULT: f32 = 0.28;

/// Subtle `GEO` base auto-dim multiplier when `FLOW` or `PWR` overlays are active.
pub const GEO_OVERLAY_DIM_MULT: f32 = 0.68;

/// Grid brownout accent (`0.50 <= power_fulfillment < 0.95`) amber-ochre RGB.
pub const GRID_BROWNOUT_AMBER_RGB: [f32; 3] = [0.82, 0.62, 0.24];

/// Grid load-shedding accent (`power_fulfillment < 0.50`) muted rust-red RGB.
pub const GRID_SHED_RUST_RGB: [f32; 3] = [0.74, 0.30, 0.24];

/// Nominal Earth top-of-atmosphere solar constant in W/m^2.
pub const NOMINAL_SOLAR_CONSTANT_W_M2: f64 = 1_361.0;

/// Monochrome HUD top-bar base mode buttons in canonical cycle order.
pub const LENS_BUTTONS: [(&str, TelemetryLens); 3] = [
    ("GEO", TelemetryLens::Geography),
    ("POTENTIAL", TelemetryLens::Potential),
    ("DARK", TelemetryLens::DarkNeutral),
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
    pub power: PowerOverlayCache,
    pub potentials: NodePotentialTable,
    pub recipes: EarthRecipeCache,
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

/// Cycles `TelemetryLens` across the 3 base surface modes on `KeyCode::KeyL`.
pub fn next_lens(lens: TelemetryLens) -> TelemetryLens {
    match lens {
        TelemetryLens::Geography => TelemetryLens::Potential,
        TelemetryLens::Potential => TelemetryLens::DarkNeutral,
        TelemetryLens::DarkNeutral => TelemetryLens::Geography,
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

/// Evaluates the final RGB color for a surface node under a base `TelemetryLens` mode.
pub fn evaluate_node_lens_color(
    lens: TelemetryLens,
    geo_rgb: [f32; 3],
    unit_pos: DVec3,
    solar_frame: &BodySolarFrame,
    meta: Option<&EarthNodeMeta>,
    utility: Option<&NodeUtilitySnapshot>,
) -> [f32; 3] {
    let base = match lens {
        TelemetryLens::Geography => geo_rgb,
        TelemetryLens::Potential => meta.map_or(DARK_LAND_RGB, |m| {
            if m.land_fraction < 0.5 { POTENTIAL_INACTIVE_RGB } else { POTENTIAL_BALANCED_RGB }
        }),
        TelemetryLens::DarkNeutral => meta.map_or(DARK_LAND_RGB, |m| {
            if m.land_fraction < 0.5 { DARK_OCEAN_RGB } else { DARK_LAND_RGB }
        }),
    };
    let _ = (unit_pos, solar_frame, utility);
    base
}

/// Evaluates composed base + independent overlays (`GEO` dim, `POTENTIAL`, `TERMINATOR`, `POWER`).
#[allow(clippy::too_many_arguments)]
pub fn evaluate_composed_node_color(
    lens: TelemetryLens,
    geo_rgb: [f32; 3],
    unit_pos: DVec3,
    solar_frame: &BodySolarFrame,
    meta: Option<&EarthNodeMeta>,
    utility: Option<&NodeUtilitySnapshot>,
    potential_ratio: Option<f32>,
    overlays: &OverlayState,
) -> [f32; 3] {
    let mut rgb = match lens {
        TelemetryLens::Geography => {
            if overlays.has_active_flow_overlay() {
                apply_geo_overlay_dim(geo_rgb)
            } else {
                geo_rgb
            }
        }
        TelemetryLens::Potential => {
            if let Some(m) = meta
                && m.land_fraction < 0.5
                && potential_ratio.is_none()
            {
                POTENTIAL_INACTIVE_RGB
            } else {
                potential_ratio_color(potential_ratio)
            }
        }
        TelemetryLens::DarkNeutral => meta.map_or(DARK_LAND_RGB, |m| {
            if m.land_fraction < 0.5 { DARK_OCEAN_RGB } else { DARK_LAND_RGB }
        }),
    };

    if overlays.show_terminator {
        let insol = meta.map_or(1.0, |m| m.local_insolation_factor);
        rgb = apply_terminator_overlay(rgb, unit_pos, solar_frame, insol);
    }
    if overlays.show_power
        && let Some(u) = utility
    {
        rgb = apply_power_grid_node_accent(rgb, u);
    }
    rgb
}

/// Applies subtle luminance damping to `GEO` when flow overlays are active.
pub fn apply_geo_overlay_dim(rgb: [f32; 3]) -> [f32; 3] {
    [
        rgb[0] * GEO_OVERLAY_DIM_MULT,
        rgb[1] * GEO_OVERLAY_DIM_MULT,
        rgb[2] * GEO_OVERLAY_DIM_MULT,
    ]
}

/// Maps a scarcity ratio (`P / P_base`) to cool surplus -> neutral slate -> warm amber/rust.
pub fn potential_ratio_color(ratio: Option<f32>) -> [f32; 3] {
    let Some(r) = ratio.filter(|v| v.is_finite() && *v > 0.0) else {
        return POTENTIAL_INACTIVE_RGB;
    };
    if r < 0.98 {
        let t = ((0.98 - r) / 0.63).clamp(0.0, 1.0);
        lerp_rgb(POTENTIAL_BALANCED_RGB, POTENTIAL_SURPLUS_RGB, t)
    } else if r <= 1.02 {
        POTENTIAL_BALANCED_RGB
    } else if r <= 1.65 {
        let t = ((r - 1.02) / 0.63).clamp(0.0, 1.0);
        lerp_rgb(POTENTIAL_BALANCED_RGB, POTENTIAL_AMBER_RGB, t)
    } else {
        let t = ((r - 1.65) / 1.35).clamp(0.0, 1.0);
        lerp_rgb(POTENTIAL_AMBER_RGB, POTENTIAL_RUST_RGB, t)
    }
}

/// Composes independent live solar terminator shading over any base surface RGB.
pub fn apply_terminator_overlay(
    base_rgb: [f32; 3],
    unit_pos: DVec3,
    solar_frame: &BodySolarFrame,
    local_insolation_factor: f32,
) -> [f32; 3] {
    if solar_frame.is_star {
        return base_rgb;
    }
    let (irrad, _) = compute_solar_irradiance(
        unit_pos,
        solar_frame.sun_local_dir,
        solar_frame.r_au,
        f64::from(local_insolation_factor),
        solar_frame.eclipse_factor,
        NOMINAL_SOLAR_CONSTANT_W_M2,
    );
    let cos_z = unit_pos.dot(solar_frame.sun_local_dir) as f32;
    let lit = if cos_z <= -0.10 {
        TERMINATOR_NIGHT_MULT
    } else if cos_z < 0.14 {
        let tw = ((cos_z + 0.10) / 0.24).clamp(0.0, 1.0);
        let smooth = tw * tw * (3.0 - 2.0 * tw);
        TERMINATOR_NIGHT_MULT + (0.90 - TERMINATOR_NIGHT_MULT) * smooth
    } else {
        let irrad_t = (irrad as f32 / NOMINAL_SOLAR_CONSTANT_W_M2 as f32).clamp(0.0, 1.0);
        0.90 + 0.14 * irrad_t
    };
    [
        (base_rgb[0] * lit).clamp(0.0, 1.0),
        (base_rgb[1] * lit).clamp(0.0, 1.0),
        (base_rgb[2] * lit).clamp(0.0, 1.0),
    ]
}

/// Tints active power-grid nodes subtly by grid fulfillment when the `POWER` overlay is enabled.
pub fn apply_power_grid_node_accent(base_rgb: [f32; 3], utility: &NodeUtilitySnapshot) -> [f32; 3] {
    let has_grid = utility.power_load_gw > 1.0e-6 || utility.power_gen_gw > 1.0e-6;
    if !has_grid {
        return base_rgb;
    }
    if utility.power_fulfillment < 0.95 {
        lerp_rgb(base_rgb, grid_health_accent(utility.power_fulfillment), 0.72)
    } else {
        lerp_rgb(base_rgb, CRISP_BONE_RGB, 0.22)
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

/// Computes `SovereigntyPop`-style RGB (retained for UI badges and utility tests).
pub fn sovereignty_pop_color(
    sovereign_org_id: Option<OrganisationId>,
    population: u64,
    is_ocean: bool,
) -> [f32; 3] {
    let Some(org_id) = sovereign_org_id else {
        return if is_ocean {
            DARK_OCEAN_RGB
        } else {
            DARK_LAND_RGB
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
