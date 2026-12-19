//! On-demand read-only telemetry DTOs and bounded single-slot per-domain cache.

use sim_core::{
    ActorId, ActorLedger, AgentCoords, AgentId, AssetPresetId, AssetStackId, COHORT_AXIS_BUCKETS,
    COHORT_GRID_LEN, ClassAArchetype, CohortAxis, CohortGrid, CommsLayer, GovernanceStepSummary,
    HouseholdCashPools, IdeologyVector, MARGINAL_OFFSETS, NodeInfrastructure, OperatingPermit,
    OrganisationId, OrganisationKind, PAIR_OFFSETS, SeatDomain, SelectorSource, StockpileGrid,
    SubOrgDivergenceRecord, SurfaceNodeId, Temperament,
};

pub use crate::telemetry_detail_read::{
    read_cohort_grid_from_world, read_node_economy_from_world, read_org_detail_from_world,
    read_org_economy_from_world,
};

/// Target entity for an on-demand full `CohortGrid` pair-matrix snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MatrixTarget {
    SurfaceNode(SurfaceNodeId),
    Organisation(OrganisationId),
}

/// Full 10-set / 45-pair `CohortGrid` snapshot extracted on demand for one target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CohortGridSnapshot {
    pub target: MatrixTarget,
    pub label: String,
    pub total_headcount: u64,
    pub cells: Box<[u64; COHORT_GRID_LEN]>,
}

impl CohortGridSnapshot {
    /// Copies one live `CohortGrid` into an owned read-only snapshot.
    pub fn from_grid(target: MatrixTarget, label: String, grid: &CohortGrid) -> Self {
        Self {
            target,
            label,
            total_headcount: grid.total_headcount(),
            cells: Box::new(grid.cells),
        }
    }

    /// Returns the immutable 1D marginal slice for `axis`.
    pub fn marginal(&self, axis: CohortAxis) -> &[u64] {
        let start = MARGINAL_OFFSETS[axis.index()];
        &self.cells[start..start + axis.bucket_count()]
    }

    /// Returns the pair matrix cell count for `(a = i, b = j)`; returns `0` if `a == b` or OOB.
    pub fn pair_cell(&self, a: CohortAxis, i: usize, b: CohortAxis, j: usize) -> u64 {
        if a == b {
            return 0;
        }
        let (lo, lo_i, hi, hi_j) = if a.index() < b.index() {
            (a.index(), i, b.index(), j)
        } else {
            (b.index(), j, a.index(), i)
        };
        let (rows, cols) = (COHORT_AXIS_BUCKETS[lo], COHORT_AXIS_BUCKETS[hi]);
        if lo_i >= rows || hi_j >= cols {
            return 0;
        }
        self.cells[PAIR_OFFSETS[lo][hi] + lo_i * cols + hi_j]
    }
}

/// Read-only summary of one Class A `AssetStack` stationed at a `SurfaceNode`.
#[derive(Debug, Clone, PartialEq)]
pub struct AssetStackSummaryRow {
    pub id: AssetStackId,
    pub archetype: ClassAArchetype,
    pub preset_id: AssetPresetId,
    pub owner_org_id: OrganisationId,
    pub owner_org_name: String,
    pub comms_layer: CommsLayer,
    pub count: u32,
    pub utilization: f32,
    pub avg_condition_health: f32,
    pub power_fulfillment: f32,
    pub compute_fulfillment: f32,
}

/// Full on-demand economic, stockpile, infrastructure, and asset detail for one `SurfaceNode`.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeEconomyDetail {
    pub node_id: SurfaceNodeId,
    pub sovereign_org_id: Option<OrganisationId>,
    pub local_grp: f64,
    pub local_logistics_throughput: f32,
    pub life_support_fulfillment: f32,
    pub consumer_fulfillment: f32,
    pub stockpiles: Box<StockpileGrid>,
    pub household_cash: HouseholdCashPools,
    pub infra: NodeInfrastructure,
    pub assets: Vec<AssetStackSummaryRow>,
}

/// Aggregated on-demand economic, stockpile, and asset roll-up for one `Organisation`.
#[derive(Debug, Clone, PartialEq)]
pub struct OrgEconomySummary {
    pub org_id: OrganisationId,
    pub org_name: String,
    pub owned_node_count: u32,
    pub total_local_grp: f64,
    pub total_stockpiles: Box<StockpileGrid>,
    pub total_household_cash: HouseholdCashPools,
    pub asset_counts_by_archetype: Vec<(ClassAArchetype, u32, f32)>,
}

/// One resolved equity-holder entry inside an `Organisation`.
#[derive(Debug, Clone, PartialEq)]
pub struct EquityHolderRow {
    pub actor: ActorId,
    pub label: String,
    pub share: f64,
}

/// One bilateral `OperatingPermit` relationship involving the inspected `Organisation`.
#[derive(Debug, Clone, PartialEq)]
pub struct PermitSummaryRow {
    pub counterpart_org_id: OrganisationId,
    pub counterpart_name: String,
    pub is_host: bool,
    pub permit: OperatingPermit,
}

/// Extended on-demand hierarchy, divergence, equity, permit, and footprint detail for one org.
#[derive(Debug, Clone, PartialEq)]
pub struct OrgDetail {
    pub org_id: OrganisationId,
    pub parent_org_id: Option<OrganisationId>,
    pub parent_name: Option<String>,
    pub child_org_ids: Vec<(OrganisationId, String)>,
    pub divergence: Option<SubOrgDivergenceRecord>,
    pub equity_shares: Vec<EquityHolderRow>,
    pub permits: Vec<PermitSummaryRow>,
    pub owned_node_count: u32,
    pub asset_stack_count: u32,
    pub fleet_pool_count: u32,
}

/// Back-reference linking a crystallized `Agent` to one occupied `GovernanceSeat`.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentSeatRef {
    pub org_id: OrganisationId,
    pub org_name: String,
    pub org_kind: OrganisationKind,
    pub domain: SeatDomain,
    pub selector_source: SelectorSource,
    pub power_weight: f32,
    pub is_proposer: bool,
}

/// Read-only crystallized `Agent` profile card with interlocking governance seat references.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentCardSnapshot {
    pub id: AgentId,
    pub name: String,
    pub home_node: SurfaceNodeId,
    pub coords: AgentCoords,
    pub ideology: IdeologyVector,
    pub temperament: Temperament,
    pub ledger: ActorLedger,
    pub seats: Vec<AgentSeatRef>,
}

/// Compact daily governance telemetry snapshot projected from `GovernanceStepSummary`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GovernanceSummarySnapshot {
    pub day: u64,
    pub orgs_updated: u32,
    pub builds_queued: u32,
    pub fleet_upgrades: u32,
    pub welfare_credits_disbursed: f64,
    pub frictional_suborgs: u32,
    pub autonomous_suborgs: u32,
}

impl GovernanceSummarySnapshot {
    /// Projects a live `GovernanceStepSummary` resource into a compact UI snapshot.
    pub const fn from_summary(s: &GovernanceStepSummary) -> Self {
        Self {
            day: s.day,
            orgs_updated: s.orgs_updated,
            builds_queued: s.builds_queued,
            fleet_upgrades: s.fleet_upgrades,
            welfare_credits_disbursed: s.welfare_credits_disbursed,
            frictional_suborgs: s.frictional_suborgs,
            autonomous_suborgs: s.autonomous_suborgs,
        }
    }
}

/// Single-slot per-domain cache for on-demand detail snapshots keyed by `(target, daily_step_epoch)`.
#[derive(Debug, Clone, Default)]
pub struct OnDemandDetailCache {
    cohort_grid: Option<(MatrixTarget, u64, CohortGridSnapshot)>,
    node_economy: Option<(SurfaceNodeId, u64, NodeEconomyDetail)>,
    org_economy: Option<(OrganisationId, u64, OrgEconomySummary)>,
    org_detail: Option<(OrganisationId, u64, OrgDetail)>,
}

impl OnDemandDetailCache {
    pub fn cohort_grid(&self) -> Option<&CohortGridSnapshot> {
        self.cohort_grid.as_ref().map(|(_, _, snap)| snap)
    }

    pub fn node_economy(&self) -> Option<&NodeEconomyDetail> {
        self.node_economy.as_ref().map(|(_, _, snap)| snap)
    }

    pub fn org_economy(&self) -> Option<&OrgEconomySummary> {
        self.org_economy.as_ref().map(|(_, _, snap)| snap)
    }

    pub fn org_detail(&self) -> Option<&OrgDetail> {
        self.org_detail.as_ref().map(|(_, _, snap)| snap)
    }

    pub fn matches_cohort_grid(&self, target: MatrixTarget, epoch: u64) -> bool {
        self.cohort_grid.as_ref().is_some_and(|(t, e, _)| *t == target && *e == epoch)
    }

    pub fn matches_node_economy(&self, node_id: SurfaceNodeId, epoch: u64) -> bool {
        self.node_economy.as_ref().is_some_and(|(t, e, _)| *t == node_id && *e == epoch)
    }

    pub fn matches_org_economy(&self, org_id: OrganisationId, epoch: u64) -> bool {
        self.org_economy.as_ref().is_some_and(|(t, e, _)| *t == org_id && *e == epoch)
    }

    pub fn matches_org_detail(&self, org_id: OrganisationId, epoch: u64) -> bool {
        self.org_detail.as_ref().is_some_and(|(t, e, _)| *t == org_id && *e == epoch)
    }

    pub fn store_cohort_grid(&mut self, target: MatrixTarget, epoch: u64, snap: CohortGridSnapshot) {
        self.cohort_grid = Some((target, epoch, snap));
    }

    pub fn store_node_economy(&mut self, node_id: SurfaceNodeId, epoch: u64, snap: NodeEconomyDetail) {
        self.node_economy = Some((node_id, epoch, snap));
    }

    pub fn store_org_economy(&mut self, org_id: OrganisationId, epoch: u64, snap: OrgEconomySummary) {
        self.org_economy = Some((org_id, epoch, snap));
    }

    pub fn store_org_detail(&mut self, org_id: OrganisationId, epoch: u64, snap: OrgDetail) {
        self.org_detail = Some((org_id, epoch, snap));
    }
}
