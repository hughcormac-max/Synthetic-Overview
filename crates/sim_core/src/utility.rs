//! Stage 0 hourly (`dt = 3600 s`) utility contracts for conserved regional power grids
//! and zero-storage 3-layer compute networks.

use serde::{Deserialize, Serialize};

use crate::types::OrganisationId;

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
