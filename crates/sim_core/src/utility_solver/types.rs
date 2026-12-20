//! Compact internal working records, power-source helpers, and precomputed
//! diurnal curve parameters for `step_hourly_utilities`.

use bevy_ecs::prelude::Entity;

use crate::types::{AssetStackId, AstroNodeId, OrganisationId};
use crate::utility::{CommsLayer, DiurnalCurveSpec, PowerSourceKind};

const FLAG_OCEAN: u8 = 1 << 0;
const FLAG_COASTAL: u8 = 1 << 1;
const FLAG_ACTIVE_POWER: u8 = 1 << 2;
const FLAG_GATEWAY: u8 = 1 << 3;
const FLAG_FUEL_BURNED: u8 = 1 << 4;

/// Ordered list of the 5 merit-order dispatchable `PowerSourceKind` tiers.
pub(super) const DISPATCH_SOURCES: [PowerSourceKind; 5] = [
    PowerSourceKind::NuclearFission,
    PowerSourceKind::Hydro,
    PowerSourceKind::Coal,
    PowerSourceKind::GasCcgt,
    PowerSourceKind::OilPeaker,
];

/// Maps a `PowerSourceKind` to its unique index (`0..8`).
#[inline]
pub(super) const fn power_source_index(src: PowerSourceKind) -> usize {
    match src {
        PowerSourceKind::SolarPv => 0,
        PowerSourceKind::Wind => 1,
        PowerSourceKind::Hydro => 2,
        PowerSourceKind::Geothermal => 3,
        PowerSourceKind::Coal => 4,
        PowerSourceKind::GasCcgt => 5,
        PowerSourceKind::OilPeaker => 6,
        PowerSourceKind::NuclearFission => 7,
    }
}

/// Maps a merit-order dispatchable `PowerSourceKind` to its bucket index (`0..5`).
#[inline]
pub(super) const fn dispatch_tier_index(src: PowerSourceKind) -> Option<usize> {
    match src {
        PowerSourceKind::NuclearFission => Some(0),
        PowerSourceKind::Hydro => Some(1),
        PowerSourceKind::Coal => Some(2),
        PowerSourceKind::GasCcgt => Some(3),
        PowerSourceKind::OilPeaker => Some(4),
        _ => None,
    }
}

/// Loop-invariant precomputed diurnal curve parameters matching `evaluate_diurnal_multiplier`.
#[derive(Debug, Clone, Copy)]
pub(super) struct PrecomputedDiurnal {
    trough: f64,
    mean: f64,
    amp: f64,
    rise_span: f64,
    fall_span: f64,
    flat: bool,
}

impl PrecomputedDiurnal {
    pub fn from_spec(spec: DiurnalCurveSpec) -> Self {
        let trough = spec.trough_solar_hour.rem_euclid(24.0);
        let peak = spec.peak_solar_hour.rem_euclid(24.0);
        let mean = 0.5 * (spec.min_multiplier + spec.max_multiplier);
        let amp = 0.5 * (spec.max_multiplier - spec.min_multiplier);
        let rise_span = (peak - trough).rem_euclid(24.0);
        let fall_span = 24.0 - rise_span;
        let flat = rise_span <= f64::EPSILON || fall_span <= f64::EPSILON;
        Self { trough, mean, amp, rise_span, fall_span, flat }
    }

    #[inline]
    pub fn eval_normalized(&self, local_solar_hour: f64) -> f64 {
        if self.flat {
            return self.mean;
        }
        let diff = local_solar_hour - self.trough;
        let since_trough = if diff >= 0.0 { diff } else { diff + 24.0 };
        if since_trough <= self.rise_span {
            let frac = since_trough / self.rise_span;
            self.mean - self.amp * (std::f64::consts::PI * frac).cos()
        } else {
            let frac = (since_trough - self.rise_span) / self.fall_span;
            self.mean + self.amp * (std::f64::consts::PI * frac).cos()
        }
    }
}

/// Compact dense per-node fuel pool & burn record stored separately from hot `NodeWork`.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct NodeFuel {
    pub fuel_kt: [f64; 4],
    pub burned_kt: [f64; 4],
}

/// Compact dense per-node working record indexed by `node_index`.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct NodeWork {
    pub solar_irradiance: f64,
    pub cos_zenith: f64,
    pub local_solar_hour: f64,
    pub power_gen_gw: f64,
    pub power_demand_gw: f64,
    pub power_served_gw: f64,
    pub power_charge_gw: f64,
    pub storage_gwh: f64,
    pub storage_cap_gwh: f64,
    pub compute_gen: f64,
    pub compute_load: f64,
    pub compute_served: f64,
    pub layer_weights: [f64; 3],
    pub wind_cf: f32,
    pub geo_pot: f32,
    pub hydro_pot: f32,
    pub grid_id: u32,
    pub sovereign: Option<OrganisationId>,
    pub flags: u8,
}

impl NodeWork {
    pub const fn is_ocean(&self) -> bool { (self.flags & FLAG_OCEAN) != 0 }
    pub const fn is_coastal(&self) -> bool { (self.flags & FLAG_COASTAL) != 0 }
    pub const fn has_active_power(&self) -> bool { (self.flags & FLAG_ACTIVE_POWER) != 0 }
    pub const fn has_gateway(&self) -> bool { (self.flags & FLAG_GATEWAY) != 0 }
    pub const fn has_fuel_burned(&self) -> bool { (self.flags & FLAG_FUEL_BURNED) != 0 }
    pub const fn set_ocean(&mut self, v: bool) {
        if v { self.flags |= FLAG_OCEAN; } else { self.flags &= !FLAG_OCEAN; }
    }
    pub const fn set_coastal(&mut self, v: bool) {
        if v { self.flags |= FLAG_COASTAL; } else { self.flags &= !FLAG_COASTAL; }
    }
    pub const fn set_active_power(&mut self, v: bool) {
        if v { self.flags |= FLAG_ACTIVE_POWER; } else { self.flags &= !FLAG_ACTIVE_POWER; }
    }
    pub const fn set_gateway(&mut self, v: bool) {
        if v { self.flags |= FLAG_GATEWAY; } else { self.flags &= !FLAG_GATEWAY; }
    }
    pub const fn set_fuel_burned(&mut self, v: bool) {
        if v { self.flags |= FLAG_FUEL_BURNED; } else { self.flags &= !FLAG_FUEL_BURNED; }
    }
}

/// Compact 128-byte working record for one `AssetStack` referencing its static
/// `UtilityPresetSpec` by dense `preset_idx` in L1-resident `scratch.preset_specs`.
#[derive(Debug, Clone, Copy)]
pub(super) struct StackWork {
    pub scale: f64,
    pub stored_energy_gwh: f64,
    pub demand_gw: f64,
    pub power_fulfillment: f64,
    pub avail_compute_gen: f64,
    pub compute_demand: f64,
    pub compute_deficit: f64,
    pub export_surplus: f64,
    pub compute_used: f64,
    pub entity: Entity,
    pub comms_layer: CommsLayer,
    pub id: AssetStackId,
    pub node_idx: u32,
    pub owner_org_id: OrganisationId,
    pub prev_util: f32,
    pub prev_compute_fulfillment: f32,
    pub compute_fulfillment: f32,
    pub next_util: f32,
    pub body_id: AstroNodeId,
    pub preset_idx: u16,
    pub is_network_gateway: bool,
}

/// Flat CSR metadata for one connected regional power grid on a body.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct GridBuild {
    pub grid_id: u32,
    pub edge_dist_cap_sum: f64,
    pub edge_cap_sum: f64,
    pub active_nodes: u32,
    pub stack_start: usize,
    pub stack_len: usize,
    pub edge_start: usize,
    pub edge_len: usize,
}
