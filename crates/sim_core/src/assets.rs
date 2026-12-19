//! Frozen 28-primitive parameterized Earth asset ontology (`21` Class A stacked node
//! facilities + `5` Class B corridors/chokepoints + `2` Class C scalar fleet pools).

use bevy_ecs::prelude::Component;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::resources::CommodityId;
use crate::types::{
    ActorId, AssetPresetId, AssetStackId, AstroNodeId, FleetPoolId, OrganisationId, SurfaceNodeId,
};
use crate::utility::CommsLayer;

/// Canonical `21` Class A node-resident facility archetypes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ClassAArchetype {
    PowerPlant,
    EnergyStorage,
    ComputeNode,
    CommsHub,
    Extractor,
    AgriProducer,
    Processor,
    Manufacturer,
    HeavyYard,
    Construction,
    TransportHub,
    Warehouse,
    Housing,
    Hospital,
    School,
    CivicAdmin,
    FinancialHub,
    RetailHub,
    MediaHub,
    ResearchLab,
    MilitaryBase,
}

impl ClassAArchetype {
    pub const COUNT: usize = 21;

    pub const ALL: [Self; Self::COUNT] = [
        Self::PowerPlant,
        Self::EnergyStorage,
        Self::ComputeNode,
        Self::CommsHub,
        Self::Extractor,
        Self::AgriProducer,
        Self::Processor,
        Self::Manufacturer,
        Self::HeavyYard,
        Self::Construction,
        Self::TransportHub,
        Self::Warehouse,
        Self::Housing,
        Self::Hospital,
        Self::School,
        Self::CivicAdmin,
        Self::FinancialHub,
        Self::RetailHub,
        Self::MediaHub,
        Self::ResearchLab,
        Self::MilitaryBase,
    ];
}

/// Canonical `5` Class B Layer 2 corridor and chokepoint archetypes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ClassBCorridorKind {
    Rail,
    Pipeline,
    PowerCorridor,
    CommsCorridor,
    Chokepoint,
}

impl ClassBCorridorKind {
    pub const COUNT: usize = 5;

    pub const ALL: [Self; Self::COUNT] = [
        Self::Rail,
        Self::Pipeline,
        Self::PowerCorridor,
        Self::CommsCorridor,
        Self::Chokepoint,
    ];
}

/// Canonical `2` Class C scalar freight fleet pool archetypes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ClassCFleetKind {
    MerchantFleetPool,
    AirCargoFleetPool,
}

impl ClassCFleetKind {
    pub const COUNT: usize = 2;

    pub const ALL: [Self; Self::COUNT] = [Self::MerchantFleetPool, Self::AirCargoFleetPool];
}

/// Non-stockpile institutional or civic service output produced by a Class A stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ServiceKind {
    CommsRouting,
    Terminal,
    Habitation,
    Healthcare,
    BasicEducation,
    Governance,
    FinanceCredit,
    Distribution,
    MediaNarrative,
    ResearchHigherEd,
    ForceProjection,
}

/// Durable fleet or military hardware output produced by `HeavyYard`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DurableCapKind {
    MerchantFleetCap,
    AirFleetCap,
    MilEquipmentGround,
    MilEquipmentNaval,
    MilEquipmentAir,
}

/// Unified output contract declared by every Class A facility preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AssetOutput {
    Stockpile(CommodityId),
    PowerGw,
    StorageGwh,
    Compute,
    BuildCapacity,
    DurableCapacity(DurableCapKind),
    StockpileCap,
    Service(ServiceKind),
}

/// Aggregation key for Class A stacked node facilities.
///
/// Stacks split only when owner, preset/recipe, or network layer diverges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct AssetStackKey {
    pub node_id: SurfaceNodeId,
    pub archetype: ClassAArchetype,
    pub preset_id: AssetPresetId,
    pub owner_org_id: OrganisationId,
    pub comms_layer: CommsLayer,
}

/// Live ECS component representing a capacity-scaled stack of identical Class A facilities.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct AssetStack {
    pub id: AssetStackId,
    pub key: AssetStackKey,
    pub count: u32,
    pub avg_condition_health: f32,
    pub utilization: f32,
    pub power_fulfillment: f32,
    pub compute_fulfillment: f32,
    pub stored_energy_gwh: f64,
    pub equipment_stock: f64,
    pub equity_shares: SmallVec<[(ActorId, f64); 4]>,
    pub is_network_gateway: bool,
    pub has_civil_kyc_registry: bool,
    pub has_kyc_banking: bool,
}

/// Queued construction or major repair consuming local + 1-hop `BuildCapacity`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ConstructionQueueItem {
    pub target_node: SurfaceNodeId,
    pub archetype: ClassAArchetype,
    pub preset_id: AssetPresetId,
    pub owner_org_id: OrganisationId,
    pub progress_build_cap: f64,
    pub required_build_cap: f64,
}

/// Class C scalar freight carrying capacity pool scoped by `(Organisation, connected medium, mode)`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct ScalarFleetPool {
    pub id: FleetPoolId,
    pub kind: ClassCFleetKind,
    pub owner_org_id: OrganisationId,
    pub body_id: AstroNodeId,
    pub medium_component_id: u32,
    pub capacity_kt_km_day: f64,
    pub locked_by_stalled_kt_km_day: f64,
    pub equity_shares: SmallVec<[(ActorId, f64); 4]>,
}

impl ScalarFleetPool {
    /// Currently available unlocked carrying capacity in `kt-km/day`.
    pub fn available_capacity_kt_km_day(&self) -> f64 {
        (self.capacity_kt_km_day - self.locked_by_stalled_kt_km_day).max(0.0)
    }
}
