//! Stage 0 hourly (`dt = 3600 s`) utility contracts for conserved regional power grids
//! and zero-storage 3-layer compute networks.

use std::collections::{HashMap, HashSet};

use bevy_ecs::prelude::Resource;
use serde::{Deserialize, Serialize};

use crate::assets::{AssetOutput, ClassAArchetype};
use crate::resources::CommodityId;
use crate::types::{AssetPresetId, AstroNodeId, CorridorId, OrganisationId, SurfaceNodeId};

/// Fixed hourly simulation step for Stage 0 `Power -> Compute` solves (`3,600 s`).
pub const HOURLY_TICK_SEC: f64 = 3_600.0;

/// Load-shedding priority tier for hourly power grid dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum PowerPriority {
    P0LifeSupportBootstrap = 0,
    P1DefenseCommsCoreCompute = 1,
    P2UrbanCivic = 2,
    P3IndustryBulkCompute = 3,
}

/// Primary electricity generation source classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PowerSourceKind {
    SolarPv,
    Wind,
    Hydro,
    Geothermal,
    Coal,
    GasCcgt,
    OilPeaker,
    NuclearFission,
}

/// Deterministic local-solar-hour diurnal urban power demand curve.
///
/// Uses two smooth C1 cosine half-cycles joining `trough_solar_hour` (`min_multiplier`)
/// and `peak_solar_hour` (`max_multiplier`). Both half-cycles integrate to exact mean
/// `0.5 * (min_multiplier + max_multiplier)`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DiurnalCurveSpec {
    pub min_multiplier: f64,
    pub max_multiplier: f64,
    pub trough_solar_hour: f64,
    pub peak_solar_hour: f64,
}

impl Default for DiurnalCurveSpec {
    fn default() -> Self {
        Self {
            min_multiplier: 0.75,
            max_multiplier: 1.25,
            trough_solar_hour: 3.0,
            peak_solar_hour: 19.0,
        }
    }
}

/// Evaluates the deterministic diurnal demand multiplier at `local_solar_hour` (`0.0..24.0`).
pub fn evaluate_diurnal_multiplier(local_solar_hour: f64, spec: DiurnalCurveSpec) -> f64 {
    let h = local_solar_hour.rem_euclid(24.0);
    let trough = spec.trough_solar_hour.rem_euclid(24.0);
    let peak = spec.peak_solar_hour.rem_euclid(24.0);
    let mean = 0.5 * (spec.min_multiplier + spec.max_multiplier);
    let amp = 0.5 * (spec.max_multiplier - spec.min_multiplier);

    let rise_span = (peak - trough).rem_euclid(24.0);
    let since_trough = (h - trough).rem_euclid(24.0);

    if rise_span <= f64::EPSILON || (24.0 - rise_span) <= f64::EPSILON {
        return mean;
    }

    if since_trough <= rise_span {
        let frac = since_trough / rise_span;
        mean - amp * (std::f64::consts::PI * frac).cos()
    } else {
        let fall_span = 24.0 - rise_span;
        let frac = (since_trough - rise_span) / fall_span;
        mean + amp * (std::f64::consts::PI * frac).cos()
    }
}

/// Hourly energy conservation telemetry for one connected regional power grid.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ConnectedPowerGridTelemetry {
    pub grid_id: u32,
    pub gen_gw: f64,
    pub discharge_gw: f64,
    pub load_gw: f64,
    pub charge_gw: f64,
    pub line_loss_gw: f64,
    pub curtailed_gw: f64,
    pub p0_fulfillment: f64,
    pub weighted_fulfillment: f64,
}

impl ConnectedPowerGridTelemetry {
    /// Absolute hourly energy conservation residual in `GW`.
    ///
    /// Exact identity: `gen + discharge = load + charge + line_loss + curtailed`.
    pub fn conservation_residual_gw(&self) -> f64 {
        let supply = self.gen_gw + self.discharge_gw;
        let sinks = self.load_gw + self.charge_gw + self.line_loss_gw + self.curtailed_gw;
        (supply - sinks).abs()
    }
}

/// Logical reachability layer for intra-body `CommsCorridor` and `Compute` routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum CommsLayer {
    PublicWeb,
    PrivateOrg(OrganisationId),
    AirGapped(u32),
}

/// Local-first embedded vs. networked `Compute` interface carried by every `AssetStack`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ComputeInterface {
    pub local_compute_gen: f64,
    pub local_compute_load: f64,
    pub exportable: bool,
    pub layer: CommsLayer,
    pub primary_provider: Option<OrganisationId>,
}

/// Hourly zero-storage `Compute` network telemetry.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ComputeNetworkTelemetry {
    pub avail_compute: f64,
    pub used_compute: f64,
    pub air_gap_violations: u32,
}

impl ComputeNetworkTelemetry {
    /// Excess compute consumption beyond available zero-storage capacity.
    pub fn overuse(&self) -> f64 {
        (self.used_compute - self.avail_compute).max(0.0)
    }
}

/// Fuel conversion efficiency and oxidizer requirement for a thermal/nuclear `PowerSourceKind`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct UtilityFuelSpec {
    pub source: PowerSourceKind,
    pub fuel_commodity: Option<CommodityId>,
    pub gwh_e_per_kt: f64,
    pub thermal_efficiency: f64,
    pub requires_oxidizer: bool,
}

/// Minimal pure-`sim_core` projection of an asset preset required by the hourly utility solver.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct UtilityPresetSpec {
    pub preset_id: AssetPresetId,
    pub archetype: ClassAArchetype,
    pub output: AssetOutput,
    pub output_rate: f64,
    pub power_draw_gw: f64,
    pub power_priority: PowerPriority,
    pub applies_diurnal_curve: bool,
    pub local_compute_gen: f64,
    pub local_compute_load: f64,
    pub exportable_compute: bool,
    pub power_source: Option<PowerSourceKind>,
    pub ocean_adjacency_bonus: f64,
    pub storage_round_trip_eta: f64,
}

/// Zero-I/O ECS configuration resource driving `step_hourly_utilities`.
#[derive(Resource, Debug, Clone)]
pub struct UtilitySolverConfig {
    pub solar_constant_w_m2: f64,
    pub diurnal_urban_curve: DiurnalCurveSpec,
    pub compute_idle_power_fraction: f64,
    pub power_line_loss_per_1000km: f64,
    pub fuel_specs: Vec<UtilityFuelSpec>,
    pub presets: HashMap<AssetPresetId, UtilityPresetSpec>,
    pub provider_contracts: HashMap<OrganisationId, OrganisationId>,
    pub public_web_firewalls: HashSet<OrganisationId>,
    pub has_ambient_oxidizer: HashMap<AstroNodeId, bool>,
}

/// High-voltage power transmission corridor linking two `SurfaceNode`s on the same body.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PowerCorridorEdge {
    pub id: CorridorId,
    pub node_a: SurfaceNodeId,
    pub node_b: SurfaceNodeId,
    pub distance_km: f64,
    pub capacity_gw: f64,
    pub operational: bool,
}

/// Intra-body fiber/comms corridor tagged with a strict `CommsLayer`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CommsCorridorEdge {
    pub id: CorridorId,
    pub node_a: SurfaceNodeId,
    pub node_b: SurfaceNodeId,
    pub distance_km: f64,
    pub capacity_compute: f64,
    pub layer: CommsLayer,
    pub operational: bool,
}

/// ECS resource storing all intra-body power and comms utility network corridors.
#[derive(Resource, Debug, Clone, Default)]
pub struct UtilityNetworkGraph {
    pub power_corridors: Vec<PowerCorridorEdge>,
    pub comms_corridors: Vec<CommsCorridorEdge>,
}

/// Compact per-node telemetry snapshot emitted by `step_hourly_utilities`.
/// `dominant_comms_layer`: `0 = PublicWeb`, `1 = PrivateOrg`, `2 = AirGapped`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NodeUtilitySnapshot {
    pub solar_irradiance_w_m2: f32,
    pub cos_zenith: f32,
    pub local_solar_hour: f32,
    pub grid_id: u32,
    pub power_gen_gw: f32,
    pub power_load_gw: f32,
    pub power_fulfillment: f32,
    pub storage_soc_frac: f32,
    pub compute_gen: f32,
    pub compute_load: f32,
    pub compute_fulfillment: f32,
    pub dominant_comms_layer: u8,
}

/// Global hourly summary returned by `step_hourly_utilities`.
/// `fuel_burned_kt_this_hour` order: `[Coal, OilPeaker, GasCcgt, NuclearFission]`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct UtilityStepSummary {
    pub sim_time_sec: f64,
    pub grid_count: u32,
    pub max_power_residual_gw: f64,
    pub weighted_power_fulfillment: f64,
    pub p0_power_fulfillment: f64,
    pub compute: ComputeNetworkTelemetry,
    pub fuel_burned_kt_this_hour: [f64; 4],
}

/// Per-edge signed hourly power flow emitted by `step_hourly_utilities`.
///
/// Sign convention: `flow_gw > 0.0` flows `node_a -> node_b`; `flow_gw < 0.0` flows `node_b -> node_a`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PowerCorridorFlow {
    pub corridor_id: CorridorId,
    pub node_a: SurfaceNodeId,
    pub node_b: SurfaceNodeId,
    pub flow_gw: f32,
    pub capacity_gw: f32,
    pub operational: bool,
}

/// Persistent ECS telemetry resource updated in place each hour (reusing `Vec` capacity).
#[derive(Resource, Debug, Clone, Default)]
pub struct UtilityStepTelemetry {
    pub summary: UtilityStepSummary,
    pub grids: Vec<ConnectedPowerGridTelemetry>,
    pub body_nodes: HashMap<AstroNodeId, Vec<NodeUtilitySnapshot>>,
    pub power_corridor_flows: Vec<PowerCorridorFlow>,
}
