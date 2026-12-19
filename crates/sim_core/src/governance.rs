//! Actor-held `Global Credits` ledgers, `100%` Priority-Percentage AI weights,
//! and unified `GovernanceStructure` (`1..6` weighted `GovernanceSeats`).

use std::collections::BTreeMap;

use bevy_ecs::prelude::{Component, Resource};
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::types::{ActorId, AgentId, OrganisationId, SimError};

/// Minimal 3-field monetary balance sheet held exclusively by economic actors.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct ActorLedger {
    pub cash_balance: f64,
    pub debt_balance: f64,
    pub credit_limit: f64,
}

/// Per-`SurfaceNode` household cash pools partitioned across the `5` `Wealth` buckets.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct HouseholdCashPools {
    pub by_wealth_bucket: [f64; 5],
}

/// Sovereign node-level operating permit for an external `Organisation`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum OperatingPermit {
    #[default]
    Open,
    TaxedRestricted { surcharge_rate: f32 },
    Banned,
}

/// Normalized `100%` priority distribution steering an `Organisation`'s capital allocation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PriorityWeights {
    pub industry_expansion: f32,
    pub utilities_infra: f32,
    pub logistics_fleets: f32,
    pub social_welfare_civic: f32,
    pub science_compute: f32,
    pub military_security: f32,
    pub financial_reserves_ma: f32,
    pub diplomacy_subsidies: f32,
}

impl Default for PriorityWeights {
    fn default() -> Self {
        Self {
            industry_expansion: 0.15,
            utilities_infra: 0.15,
            logistics_fleets: 0.10,
            social_welfare_civic: 0.20,
            science_compute: 0.10,
            military_security: 0.10,
            financial_reserves_ma: 0.10,
            diplomacy_subsidies: 0.10,
        }
    }
}

impl PriorityWeights {
    /// Returns the sum of all 8 priority channels.
    pub fn sum(self) -> f32 {
        self.industry_expansion
            + self.utilities_infra
            + self.logistics_fleets
            + self.social_welfare_civic
            + self.science_compute
            + self.military_security
            + self.financial_reserves_ma
            + self.diplomacy_subsidies
    }

    /// Validates that all weights are finite, non-negative, and sum to `1.0` within tolerance.
    pub fn validate_normalized(self) -> Result<(), SimError> {
        let vals = [
            self.industry_expansion,
            self.utilities_infra,
            self.logistics_fleets,
            self.social_welfare_civic,
            self.science_compute,
            self.military_security,
            self.financial_reserves_ma,
            self.diplomacy_subsidies,
        ];
        if vals.iter().any(|v| !v.is_finite() || *v < 0.0) {
            return Err(SimError::NegativeOrNonFiniteValue("priority_weights"));
        }
        let residual = (f64::from(self.sum()) - 1.0).abs();
        if residual > 1.0e-4 {
            return Err(SimError::ConservationViolation {
                domain: "priority_weights_sum",
                residual,
                tolerance: 1.0e-4,
            });
        }
        Ok(())
    }
}

/// Institutional role exercised by a `GovernanceSeat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SeatDomain {
    Executive,
    LegislatureBoard,
    TreasuryFinance,
    SecurityMilitary,
    OperationsIndustry,
    ScienceCompute,
    CivicMedia,
}

/// Appointment and removal authority backing a `GovernanceSeat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SelectorSource {
    CohortMandate,
    EquityMandate,
    HierarchicalAppointment,
    PeerCooptation,
}

/// Single weighted decision seat inside an `Organisation`'s `GovernanceStructure`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GovernanceSeat {
    pub domain: SeatDomain,
    pub power_weight: f32,
    pub occupant: Option<AgentId>,
    pub selector_source: SelectorSource,
}

/// Unified `1..6` seat governance primitive shared across Nations, Megacorps, JVs, and Sub-Orgs.
#[derive(Debug, Clone, PartialEq)]
pub struct GovernanceStructure {
    pub seats: SmallVec<[GovernanceSeat; 6]>,
    pub proposer_seat_index: u8,
}

impl GovernanceStructure {
    /// Validates seat count (`1..=6`), proposer index, and normalized power weights (`sum = 1.0`).
    pub fn validate(&self) -> Result<(), SimError> {
        if self.seats.is_empty() || self.seats.len() > 6 {
            return Err(SimError::NegativeOrNonFiniteValue("governance_seat_count"));
        }
        if usize::from(self.proposer_seat_index) >= self.seats.len() {
            return Err(SimError::NegativeOrNonFiniteValue("proposer_seat_index"));
        }
        let mut sum = 0.0_f64;
        for seat in &self.seats {
            if !seat.power_weight.is_finite() || seat.power_weight < 0.0 {
                return Err(SimError::NegativeOrNonFiniteValue("seat_power_weight"));
            }
            sum += f64::from(seat.power_weight);
        }
        let residual = (sum - 1.0).abs();
        if residual > 1.0e-4 {
            return Err(SimError::ConservationViolation {
                domain: "governance_seat_weights",
                residual,
                tolerance: 1.0e-4,
            });
        }
        Ok(())
    }
}

/// Institutional archetype classification for an `Organisation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OrganisationKind {
    NationState,
    Megacorp,
    JointVenture,
    SubOrg,
}

/// Institutional vessel entity owning `SurfaceNodes`, `Assets`, equity, and a 3-field ledger.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct Organisation {
    pub id: OrganisationId,
    pub iso_code: Option<[u8; 3]>,
    pub name: String,
    pub kind: OrganisationKind,
    pub parent_org_id: Option<OrganisationId>,
    pub home_nation_id: Option<OrganisationId>,
    pub ledger: ActorLedger,
    pub equity_shares: SmallVec<[(ActorId, f64); 8]>,
    pub priorities: PriorityWeights,
    pub governance: GovernanceStructure,
    pub rent_seeking: f32,
    pub utilization_floor: f32,
    pub target_buffer_ratio: f32,
}

/// Host sovereign operating permits granted to external `Organisation`s.
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct OperatingPermitTable {
    pub permits: BTreeMap<(OrganisationId, OrganisationId), OperatingPermit>,
}

impl OperatingPermitTable {
    /// Returns the `OperatingPermit` granted by `host` to `external` (defaults to `Open`).
    pub fn permit_for(&self, host: OrganisationId, external: OrganisationId) -> OperatingPermit {
        self.permits
            .get(&(host, external))
            .copied()
            .unwrap_or(OperatingPermit::Open)
    }
}

/// Schmitt-trigger divergence state of a `SubOrg` relative to its parent `Organisation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum DivergenceStatus {
    #[default]
    Loyal,
    Frictional,
    Autonomous,
}

/// Hysteresis-tracked divergence record for a single `SubOrg`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct SubOrgDivergenceRecord {
    pub status: DivergenceStatus,
    pub divergence_score: f32,
    pub locked_until_day: u64,
}

/// ECS resource storing Schmitt-trigger divergence state for all tracked `SubOrg`s.
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct SubOrgDivergenceState {
    pub by_org: BTreeMap<OrganisationId, SubOrgDivergenceRecord>,
}

/// Category of discrete governance decision evaluated by coalition majority vote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GovernanceProposalKind {
    CapitalAllocation,
    FleetExpansion,
    WelfareTransfer,
    PolicyShift,
}

/// Discrete proposal evaluated against an `Organisation`'s weighted `GovernanceSeats`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GovernanceProposal {
    pub org_id: OrganisationId,
    pub kind: GovernanceProposalKind,
    pub stance_vector: [f32; 6],
}

/// Result of a coalition majority vote over weighted `GovernanceSeats`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct CoalitionVoteOutcome {
    pub approval_weight: f32,
    pub passed: bool,
}
