//! Two-layer single-body surface logistics contracts: first-class transport corridors,
//! mapped maritime chokepoints, arrival-day `VecDeque` delay queues, and sparse `StalledCargo`.

use std::collections::{HashMap, VecDeque};

use bevy_ecs::prelude::Resource;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::resources::CommodityId;
use crate::types::{ChokepointId, CorridorId, FleetPoolId, OrganisationId, SurfaceNodeId};

/// Explicit terminal hierarchy tier governing global hub-and-spoke lane formation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum TerminalTier {
    Regional = 1,
    Major = 2,
    MegaportGateway = 3,
}

/// Surface freight conveyance mode across the two-layer mesh.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum TransportMode {
    LocalFeeder,
    Rail,
    Pipeline,
    Maritime,
    AirCargo,
}

/// Discrete in-flight cargo batch inside a corridor's arrival-day `VecDeque` or `StalledCargo`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CargoBatch {
    pub commodity: CommodityId,
    pub mass_kt: f64,
    pub origin_node: SurfaceNodeId,
    pub owner_org: OrganisationId,
    pub fleet_pool_id: Option<FleetPoolId>,
    pub locked_fleet_kt_km_day: f64,
}

/// First-class Layer 2 logical route between two hubs storing its base-mesh footprint.
#[derive(Debug, Clone, PartialEq)]
pub struct TransportCorridor {
    pub id: CorridorId,
    pub mode: TransportMode,
    pub origin: SurfaceNodeId,
    pub destination: SurfaceNodeId,
    pub path: Vec<SurfaceNodeId>,
    pub distance_km: f64,
    pub capacity_kt_day: f64,
    pub conductance_k: f64,
    pub delay_days: u32,
    pub transit_orgs: SmallVec<[OrganisationId; 6]>,
    pub chokepoints_crossed: SmallVec<[ChokepointId; 4]>,
    pub in_transit: VecDeque<(u64, CargoBatch)>,
}

/// Physical classification of a maritime chokepoint override.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ChokepointKind {
    Canal,
    Strait,
}

/// Operational transit state of a maritime chokepoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ChokepointStatus {
    #[default]
    Open,
    Restricted,
    Closed,
    Blockaded,
}

/// Resolved maritime chokepoint bound to concrete base-mesh `Hydrospheric` edges.
#[derive(Debug, Clone, PartialEq)]
pub struct ChokepointInstance {
    pub id: ChokepointId,
    pub slug: String,
    pub kind: ChokepointKind,
    pub anchor_lat_deg: f64,
    pub anchor_lon_deg: f64,
    pub resolved_edge: (SurfaceNodeId, SurfaceNodeId),
    pub injected_synthetic_edge: bool,
    pub gated_edges: Vec<(SurfaceNodeId, SurfaceNodeId)>,
    pub sovereign_orgs: SmallVec<[OrganisationId; 3]>,
    pub daily_cap_kt: f64,
    pub toll_credits_per_kt: f64,
    pub transit_delay_days: u32,
    pub status: ChokepointStatus,
}

/// Key for sparse blockade-stalled cargo without waking Tier 0 ocean nodes into ECS entities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StalledCargoKey {
    pub last_unblocked_node: SurfaceNodeId,
    pub corridor_id: CorridorId,
}

/// Mass-conserved batches locked at a blocked corridor node until detoured or cleared.
#[derive(Debug, Clone, PartialEq)]
pub struct StalledCargoEntry {
    pub batches: Vec<CargoBatch>,
    pub stalled_since_day: u64,
}

/// ECS resource holding the single-body Layer 2 logistics graph and reverse interdiction index.
#[derive(Resource, Debug, Clone, Default)]
pub struct SurfaceLogisticsGraph {
    pub corridors: Vec<TransportCorridor>,
    pub node_to_routes: HashMap<SurfaceNodeId, Vec<CorridorId>>,
    pub chokepoints: Vec<ChokepointInstance>,
    pub stalled_cargo: HashMap<StalledCargoKey, StalledCargoEntry>,
}

impl SurfaceLogisticsGraph {
    /// Registers a corridor and populates the sparse `node_to_routes` reverse lookup index.
    pub fn insert_corridor(&mut self, corridor: TransportCorridor) {
        let id = corridor.id;
        for &node_id in &corridor.path {
            let entry = self.node_to_routes.entry(node_id).or_default();
            if !entry.contains(&id) {
                entry.push(id);
            }
        }
        self.corridors.push(corridor);
    }

    /// Sums in-flight and stalled physical mass (`kt`) for a given commodity across all routes.
    pub fn total_in_transit_and_stalled_mass(&self, commodity: CommodityId) -> f64 {
        let mut total = 0.0;
        for corridor in &self.corridors {
            for (_, batch) in &corridor.in_transit {
                if batch.commodity == commodity {
                    total += batch.mass_kt;
                }
            }
        }
        for entry in self.stalled_cargo.values() {
            for batch in &entry.batches {
                if batch.commodity == commodity {
                    total += batch.mass_kt;
                }
            }
        }
        total
    }
}
