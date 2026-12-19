//! Typed serde schemas for `assets/balance/*.ron` configuration tables.

use serde::{Deserialize, Serialize};
use sim_core::{
    AssetPresetId, AssetOutput, ChokepointKind, ChokepointStatus, ClassAArchetype,
    ClassBCorridorKind, ClassCFleetKind, CommodityId, DiurnalCurveSpec, PowerPriority,
    PowerSourceKind, Qualification, ResourceCategory, Sector,
};

/// Physical energy density and efficiency record for one thermal power fuel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FuelDensitySpec {
    pub source: PowerSourceKind,
    pub fuel_commodity: Option<CommodityId>,
    pub gwh_e_per_kt: f64,
    pub thermal_efficiency: f64,
    pub requires_oxidizer: bool,
}

/// Deserialized contents of `assets/balance/utilities.ron`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UtilityBalance {
    pub fuel_densities: Vec<FuelDensitySpec>,
    pub diurnal_urban_curve: DiurnalCurveSpec,
    pub shed_order: Vec<PowerPriority>,
    pub compute_idle_power_fraction: f64,
    pub solar_constant_w_m2: f64,
    pub power_line_loss_per_1000km: f64,
    pub storage_battery_duration_h: f64,
    pub storage_battery_round_trip_eta: f64,
    pub storage_pumped_hydro_duration_h: f64,
    pub storage_pumped_hydro_round_trip_eta: f64,
}

/// Candidate A Geometric Halving cross-tier recipe pyramid weights.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PyramidWeights {
    pub t1: Vec<f64>,
    pub t2: Vec<f64>,
    pub t3: Vec<f64>,
    pub t4: Vec<f64>,
}

/// Per-category commodity metadata across tiers `T1..T4`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CategoryBalance {
    pub category: ResourceCategory,
    pub p_base: [f64; 4],
    pub pipeline_eligible: [bool; 4],
    pub tier_enabled_1a: [bool; 4],
}

/// Deserialized contents of `assets/balance/commodities.ron`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommodityBalance {
    pub eps_deadband: f64,
    pub bootstrap_reserve_ratio: f64,
    pub p_min_ratio: f64,
    pub p_max_ratio: f64,
    pub mass_compression_step: f64,
    pub pyramid_weights: PyramidWeights,
    pub categories: Vec<CategoryBalance>,
}

/// Single commodity input rate consumed per day by one unit of a facility preset.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RecipeInput {
    pub commodity: CommodityId,
    pub rate_kt_day: f64,
}

/// Staffing requirement on a specific `Qualification` bucket inside a preset's `Sector`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaborDemand {
    pub qualification: Qualification,
    pub count: u32,
}

/// Terminal transit buffer multipliers for `Regional`, `Major`, and `MegaportGateway` hubs.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TerminalBufferMultipliers {
    pub regional: f64,
    pub major: f64,
    pub megaport: f64,
}

/// Parameterized Class A facility preset record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)]
pub struct AssetPresetSpec {
    pub id: AssetPresetId,
    pub key: String,
    pub archetype: ClassAArchetype,
    pub output: AssetOutput,
    pub output_rate: f64,
    pub power_draw_gw: f64,
    pub power_priority: PowerPriority,
    pub applies_diurnal_curve: bool,
    pub local_compute_gen: f64,
    pub local_compute_load: f64,
    pub exportable_compute: bool,
    pub sector: Sector,
    pub labor: Vec<LaborDemand>,
    pub build_cap_cost: f64,
    pub inputs: Vec<RecipeInput>,
    pub power_source: Option<PowerSourceKind>,
    pub ocean_adjacency_bonus: f64,
    pub is_network_gateway: bool,
    pub has_civil_kyc_registry: bool,
    pub has_kyc_banking: bool,
}

/// Parameterized Class B Layer 2 corridor balance specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CorridorBalance {
    pub kind: ClassBCorridorKind,
    pub speed_km_day: f64,
    pub default_capacity_kt_day: f64,
    pub fuel_commodity: Option<CommodityId>,
    pub fuel_kt_per_kt_km: f64,
    pub loss_per_1000km: f64,
    pub build_cap_per_100km: f64,
    pub subsea_cost_multiplier: f64,
}

/// Parameterized Class C scalar fleet pool balance specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FleetPoolBalance {
    pub kind: ClassCFleetKind,
    pub speed_km_day: f64,
    pub fuel_commodity: CommodityId,
    pub fuel_kt_per_kt_km: f64,
    pub freight_credits_per_kt_km: f64,
}

/// Deserialized contents of `assets/balance/assets_trial1a.ron`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trial1aAssetsFile {
    pub t1_self_build_floor_per_day: f64,
    pub terminal_buffer_multipliers: TerminalBufferMultipliers,
    pub presets: Vec<AssetPresetSpec>,
    pub corridors: Vec<CorridorBalance>,
    pub fleet_pools: Vec<FleetPoolBalance>,
}

/// Deserialized contents of `assets/balance/assets_trial1b_overlay.ron`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trial1bOverlayFile {
    pub additional_presets: Vec<AssetPresetSpec>,
}

/// Lat/lon-anchored specification of one maritime chokepoint (`assets/balance/earth_chokepoints.ron`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChokepointSpec {
    pub id: u16,
    pub slug: String,
    pub kind: ChokepointKind,
    pub anchor_lat_deg: f64,
    pub anchor_lon_deg: f64,
    pub approach_a_lat_deg: f64,
    pub approach_a_lon_deg: f64,
    pub approach_b_lat_deg: f64,
    pub approach_b_lon_deg: f64,
    pub gate_radius_km: f64,
    pub sovereign_isos: Vec<String>,
    pub daily_cap_kt: f64,
    pub toll_credits_per_kt: f64,
    pub transit_delay_days: u32,
    pub default_status: ChokepointStatus,
}

/// Deserialized wrapper for `assets/balance/earth_chokepoints.ron`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChokepointCatalogFile {
    pub chokepoints: Vec<ChokepointSpec>,
}
