//! Public configuration, routing, chokepoint event, and daily telemetry contracts
//! for the two-layer surface logistics solver.

use std::collections::HashMap;

use bevy_ecs::prelude::Resource;
use smallvec::SmallVec;

use crate::logistics::{ChokepointStatus, TransportMode};
use crate::resources::{
    COMMODITY_TIER_COUNT, CommodityId, CommodityTier, PotentialCurveParams,
    RESOURCE_CATEGORY_COUNT, ResourceCategory,
};
use crate::types::{
    AstroNodeId, ChokepointId, CorridorId, OrganisationId, SimError, SurfaceNodeId, TrialStage,
};

/// Per-mode physical transport speed, capacity, fuel burn, loss, and freight cost parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModeTransportSpec {
    pub speed_km_day: f64,
    pub default_capacity_kt_day: f64,
    pub fuel_commodity: Option<CommodityId>,
    pub fuel_kt_per_kt_km: f64,
    pub loss_per_1000km: f64,
    pub freight_credits_per_kt_km: f64,
}

/// ECS resource configuring the daily two-layer surface logistics solver.
#[derive(Resource, Debug, Clone)]
pub struct LogisticsSolverConfig {
    pub stage: TrialStage,
    pub current_day: u64,
    pub eps_deadband: f64,
    pub p_min_ratio: f64,
    pub p_max_ratio: f64,
    pub p_base: [[f64; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT],
    pub pipeline_eligible: [[bool; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT],
    pub local_feeder: ModeTransportSpec,
    pub rail: ModeTransportSpec,
    pub pipeline: ModeTransportSpec,
    pub maritime: ModeTransportSpec,
    pub air_cargo: ModeTransportSpec,
    pub cryospheric_feeder_penalty: f64,
    pub has_implicit_local_feeder: HashMap<AstroNodeId, bool>,
    pub min_dispatch_gradient_ratio: f64,
    pub max_daily_export_fraction: f64,
}

impl Default for LogisticsSolverConfig {
    fn default() -> Self {
        Self {
            stage: TrialStage::Trial1a,
            current_day: 0,
            eps_deadband: 0.02,
            p_min_ratio: 0.35,
            p_max_ratio: 4.0,
            p_base: default_p_base(),
            pipeline_eligible: default_pipeline_eligible(),
            local_feeder: ModeTransportSpec {
                speed_km_day: 350.0,
                default_capacity_kt_day: 40.0,
                fuel_commodity: None,
                fuel_kt_per_kt_km: 0.0,
                loss_per_1000km: 0.0,
                freight_credits_per_kt_km: 0.06,
            },
            rail: ModeTransportSpec {
                speed_km_day: 900.0,
                default_capacity_kt_day: 120.0,
                fuel_commodity: Some(CommodityId::new(ResourceCategory::Fuel, CommodityTier::T2)),
                fuel_kt_per_kt_km: 0.000_008,
                loss_per_1000km: 0.0,
                freight_credits_per_kt_km: 0.04,
            },
            pipeline: ModeTransportSpec {
                speed_km_day: 450.0,
                default_capacity_kt_day: 180.0,
                fuel_commodity: None,
                fuel_kt_per_kt_km: 0.0,
                loss_per_1000km: 0.002,
                freight_credits_per_kt_km: 0.015,
            },
            maritime: ModeTransportSpec {
                speed_km_day: 650.0,
                default_capacity_kt_day: 4_500.0,
                fuel_commodity: Some(CommodityId::new(ResourceCategory::Fuel, CommodityTier::T1)),
                fuel_kt_per_kt_km: 0.000_012,
                loss_per_1000km: 0.0,
                freight_credits_per_kt_km: 0.025,
            },
            air_cargo: ModeTransportSpec {
                speed_km_day: 8_000.0,
                default_capacity_kt_day: 25.0,
                fuel_commodity: Some(CommodityId::new(ResourceCategory::Fuel, CommodityTier::T3)),
                fuel_kt_per_kt_km: 0.000_25,
                loss_per_1000km: 0.0,
                freight_credits_per_kt_km: 0.45,
            },
            cryospheric_feeder_penalty: 0.25,
            has_implicit_local_feeder: HashMap::new(),
            min_dispatch_gradient_ratio: 0.03,
            max_daily_export_fraction: 0.25,
        }
    }
}

impl LogisticsSolverConfig {
    /// Returns the transport parameters for a given `TransportMode`.
    pub const fn mode_spec(&self, mode: TransportMode) -> &ModeTransportSpec {
        match mode {
            TransportMode::LocalFeeder => &self.local_feeder,
            TransportMode::Rail => &self.rail,
            TransportMode::Pipeline => &self.pipeline,
            TransportMode::Maritime => &self.maritime,
            TransportMode::AirCargo => &self.air_cargo,
        }
    }

    /// Builds `PotentialCurveParams` for a specific commodity from `p_base` and global ratios.
    pub fn potential_params(&self, id: CommodityId) -> PotentialCurveParams {
        let p_base = self.p_base[id.category.index()][id.tier.index()].max(1.0e-6);
        PotentialCurveParams {
            p_base,
            p_min: p_base * self.p_min_ratio,
            p_max: p_base * self.p_max_ratio,
            eps_deadband: self.eps_deadband,
        }
    }

    /// Validates numeric config invariants before stepping the solver.
    pub fn validate(&self) -> Result<(), SimError> {
        let scalars = [
            (self.eps_deadband, "logistics.eps_deadband"),
            (self.p_min_ratio, "logistics.p_min_ratio"),
            (self.p_max_ratio, "logistics.p_max_ratio"),
            (self.cryospheric_feeder_penalty, "logistics.cryospheric_feeder_penalty"),
            (self.min_dispatch_gradient_ratio, "logistics.min_dispatch_gradient_ratio"),
            (self.max_daily_export_fraction, "logistics.max_daily_export_fraction"),
        ];
        for (val, label) in scalars {
            if !val.is_finite() || val < 0.0 {
                return Err(SimError::NegativeOrNonFiniteValue(label));
            }
        }
        if self.p_min_ratio > 1.0 || self.p_max_ratio < 1.0 {
            return Err(SimError::NegativeOrNonFiniteValue("logistics.potential_ratios"));
        }
        Ok(())
    }
}

/// Deterministic A* path result for a Layer 2 corridor.
#[derive(Debug, Clone, PartialEq)]
pub struct RoutedPath {
    pub path: Vec<SurfaceNodeId>,
    pub distance_km: f64,
    pub delay_days: u32,
    pub chokepoints_crossed: SmallVec<[ChokepointId; 4]>,
    pub transit_orgs: SmallVec<[OrganisationId; 6]>,
}

/// Outcome summary returned by `set_chokepoint_status`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChokepointEventSummary {
    pub chokepoint_id: ChokepointId,
    pub new_status: ChokepointStatus,
    pub corridors_rerouted: u32,
    pub corridors_stalled: u32,
    pub corridors_resumed: u32,
    pub batches_stalled: u32,
    pub batches_resumed: u32,
    pub stalled_mass_kt: f64,
    pub resumed_mass_kt: f64,
}

impl Default for ChokepointEventSummary {
    fn default() -> Self {
        Self {
            chokepoint_id: ChokepointId(0),
            new_status: ChokepointStatus::Open,
            corridors_rerouted: 0,
            corridors_stalled: 0,
            corridors_resumed: 0,
            batches_stalled: 0,
            batches_resumed: 0,
            stalled_mass_kt: 0.0,
            resumed_mass_kt: 0.0,
        }
    }
}

/// Daily logistics telemetry summary emitted by `step_daily_logistics`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LogisticsStepSummary {
    pub day: u64,
    pub dispatched_kt: f64,
    pub arrived_kt: f64,
    pub in_transit_kt: f64,
    pub stalled_kt: f64,
    pub fuel_burned_by_commodity_kt: [[f64; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT],
    pub pipeline_loss_by_commodity_kt: [[f64; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT],
    pub total_fuel_burned_kt: f64,
    pub total_pipeline_loss_kt: f64,
    pub local_feeder_kt: f64,
    pub rail_kt: f64,
    pub pipeline_kt: f64,
    pub maritime_kt: f64,
    pub air_cargo_kt: f64,
    pub active_corridors: u32,
}

/// Directed daily `LocalFeeder` transfer committed by `step_daily_logistics`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FeederFlowRecord {
    pub origin: SurfaceNodeId,
    pub destination: SurfaceNodeId,
    pub commodity: CommodityId,
    pub mass_kt: f64,
}

/// Directed daily Layer 2 corridor dispatch committed by `step_daily_logistics`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CorridorFlowRecord {
    pub corridor_id: CorridorId,
    pub origin: SurfaceNodeId,
    pub destination: SurfaceNodeId,
    pub commodity: CommodityId,
    pub mass_kt: f64,
}

/// Persistent ECS resource recording per-step committed feeder and corridor flows.
#[derive(Resource, Debug, Clone, Default)]
pub struct LogisticsStepTelemetry {
    pub day: u64,
    pub feeder_flows: Vec<FeederFlowRecord>,
    pub corridor_daily_flows: Vec<CorridorFlowRecord>,
}

const fn default_p_base() -> [[f64; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT] {
    [
        [12.0, 65.0, 110.0, 950.0],       // Volatiles
        [15.0, 55.0, 260.0, 1_100.0],     // Ore
        [45.0, 80.0, 140.0, 420.0],       // Crop
        [95.0, 150.0, 260.0, 680.0],      // Livestock
        [110.0, 180.0, 480.0, 1_900.0],   // Synthetics
        [130.0, 280.0, 850.0, 4_200.0],   // Metal
        [35.0, 145.0, 210.0, 12_000.0],   // Fuel
        [85.0, 150.0, 290.0, 760.0],      // Food
        [210.0, 520.0, 1_450.0, 6_800.0], // Aid
        [320.0, 740.0, 2_100.0, 9_500.0], // Components
        [160.0, 390.0, 920.0, 3_400.0],   // Structures
        [440.0, 1_250.0, 3_800.0, 15_500.0], // Electronics
        [260.0, 680.0, 1_750.0, 6_200.0], // Goods
    ]
}

const fn default_pipeline_eligible() -> [[bool; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT] {
    let mut table = [[false; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT];
    table[ResourceCategory::Volatiles.index()] = [true, true, true, true];
    table[ResourceCategory::Fuel.index()] = [false, true, true, false];
    table
}
