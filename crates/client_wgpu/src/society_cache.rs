//! Read-only Earth `CohortGrid` per-node snapshots and `Organisation` / `GovernanceStructure`
//! inspector caches with exact `Nation-Org` demographic roll-up aggregation.

use std::collections::HashMap;

use sim_core::{
    ActorLedger, Agent, AgentId, CohortAxis, CohortGrid, EARTH_NODE_COUNT, EmploymentStatus,
    NodeEconomy, NodeSociety, Organisation, OrganisationId, OrganisationKind, PriorityWeights,
    SeatDomain, SelectorSource, SurfaceNodeId,
};
use sim_data::EARTH_ID;

/// Read-only per-node demographic and civic snapshot extracted from `NodeSociety` + `NodeEconomy`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeCohortSnapshot {
    pub total_pop: u64,
    /// Unemployed fraction of active labor force (`unemployed / (unemployed + employed)` in `0..=1`).
    pub unemployment_rate: f64,
    pub sectors: [u64; 8],
    pub wealth_buckets: [u64; 5],
    pub avg_edu: f32,
    pub avg_health: f32,
    pub avg_attitude: f32,
    pub local_unrest: f32,
    pub local_cohesion: f32,
    pub local_inequality: f32,
    pub local_grp: f64,
}

impl NodeCohortSnapshot {
    /// Returns `true` when this node contains at least one inhabitant in its `CohortGrid`.
    pub const fn has_cohort(&self) -> bool {
        self.total_pop > 0
    }

    /// Extracts a read-only `NodeCohortSnapshot` from live `NodeSociety` and optional `NodeEconomy`.
    pub fn from_society(society: &NodeSociety, econ: Option<&NodeEconomy>) -> Self {
        let cohort = &society.cohort;
        Self {
            total_pop: cohort.total_headcount(),
            unemployment_rate: compute_unemployment_rate(
                cohort.marginal(CohortAxis::EmploymentStatus),
            ),
            sectors: copy_array(cohort.marginal(CohortAxis::Sector)),
            wealth_buckets: copy_array(cohort.marginal(CohortAxis::Wealth)),
            avg_edu: avg_five_bucket(cohort.marginal(CohortAxis::Education)),
            avg_health: avg_five_bucket(cohort.marginal(CohortAxis::Health)),
            avg_attitude: avg_five_bucket(cohort.marginal(CohortAxis::CivicAttitude)),
            local_unrest: society.local_unrest,
            local_cohesion: society.local_cohesion,
            local_inequality: society.local_inequality,
            local_grp: econ.map_or(0.0, |e| e.local_grp),
        }
    }
}

/// Read-only summary of one weighted `GovernanceSeat` and its resolved `Agent` occupant.
#[derive(Debug, Clone, PartialEq)]
pub struct SeatInspectorSnapshot {
    pub domain: SeatDomain,
    pub selector_source: SelectorSource,
    pub power_weight: f32,
    pub agent_id: Option<AgentId>,
    pub agent_name: String,
}

/// Read-only institutional, governance, ledger, and `Nation-Org` demographic roll-up snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct OrgInspectorSnapshot {
    pub id: OrganisationId,
    pub name: String,
    pub iso_code: Option<String>,
    pub kind: OrganisationKind,
    pub ledger: ActorLedger,
    pub priorities: PriorityWeights,
    pub rent_seeking: f32,
    pub utilization_floor: f32,
    pub target_buffer_ratio: f32,
    pub proposer_seat_index: u8,
    pub seats: Vec<SeatInspectorSnapshot>,
    pub rollup_pop: u64,
    /// Unemployed fraction of active labor force across sovereign nodes (`0..=1`).
    pub rollup_unemployment: f64,
    pub rollup_wealth: [u64; 5],
    pub rollup_sectors: [u64; 8],
    pub rollup_avg_edu: f32,
    pub rollup_avg_health: f32,
    pub rollup_avg_attitude: f32,
    pub revenue: f64,
    pub net_profit: f64,
}

#[derive(Debug, Default)]
struct OrgRollupAccum {
    pop: u64,
    unemployed: u64,
    employed: u64,
    wealth: [u64; 5],
    sectors: [u64; 8],
    edu: [u64; 5],
    health: [u64; 5],
    attitude: [u64; 5],
}

impl OrgRollupAccum {
    fn add_cohort(&mut self, cohort: &CohortGrid) {
        let total = cohort.total_headcount();
        if total == 0 {
            return;
        }
        self.pop = self.pop.saturating_add(total);
        let emp = cohort.marginal(CohortAxis::EmploymentStatus);
        self.unemployed = self
            .unemployed
            .saturating_add(emp.get(EmploymentStatus::Unemployed as usize).copied().unwrap_or(0));
        self.employed = self
            .employed
            .saturating_add(emp.get(EmploymentStatus::Employed as usize).copied().unwrap_or(0));
        add_slice_into(&mut self.wealth, cohort.marginal(CohortAxis::Wealth));
        add_slice_into(&mut self.sectors, cohort.marginal(CohortAxis::Sector));
        add_slice_into(&mut self.edu, cohort.marginal(CohortAxis::Education));
        add_slice_into(&mut self.health, cohort.marginal(CohortAxis::Health));
        add_slice_into(&mut self.attitude, cohort.marginal(CohortAxis::CivicAttitude));
    }

    fn unemployment_rate(&self) -> f64 {
        compute_unemployment_rate(&[self.unemployed, self.employed])
    }
}

/// Pure helper syncing Earth `NodeCohortSnapshot`s and `OrgInspectorSnapshot`s from ECS iterators.
pub fn sync_earth_society_from_iter<'a>(
    nodes: impl Iterator<Item = (SurfaceNodeId, &'a NodeSociety, Option<&'a NodeEconomy>)>,
    orgs_iter: impl Iterator<Item = &'a Organisation>,
    agents_iter: impl Iterator<Item = &'a Agent>,
    node_cohorts: &mut Vec<NodeCohortSnapshot>,
    orgs: &mut Vec<OrgInspectorSnapshot>,
) -> bool {
    let mut has_nodes = false;
    if node_cohorts.len() < EARTH_NODE_COUNT as usize {
        node_cohorts.resize_with(EARTH_NODE_COUNT as usize, NodeCohortSnapshot::default);
    }
    let mut rollups: HashMap<OrganisationId, OrgRollupAccum> = HashMap::new();
    for (node_id, society, econ) in nodes {
        if node_id.body_id != EARTH_ID {
            continue;
        }
        if let Some(slot) = node_cohorts.get_mut(node_id.node_index as usize) {
            *slot = NodeCohortSnapshot::from_society(society, econ);
            has_nodes = true;
        }
        if let Some(org_id) = society.sovereign_org_id
            && society.cohort.total_headcount() > 0
        {
            rollups.entry(org_id).or_default().add_cohort(&society.cohort);
        }
    }

    let agent_names: HashMap<AgentId, &str> = agents_iter.map(|a| (a.id, a.name.as_str())).collect();
    orgs.clear();
    for org in orgs_iter {
        orgs.push(build_org_snapshot(org, &agent_names, rollups.get(&org.id)));
    }
    orgs.sort_unstable_by_key(|o| (org_kind_sort_key(o.kind), o.id.0));

    let has_any = has_nodes || !orgs.is_empty();
    if !has_nodes {
        node_cohorts.clear();
    }
    has_any
}

fn build_seat_snapshots(
    org: &Organisation,
    agent_names: &HashMap<AgentId, &str>,
) -> Vec<SeatInspectorSnapshot> {
    org.governance
        .seats
        .iter()
        .map(|seat| {
            let agent_name = match seat.occupant {
                Some(aid) => agent_names
                    .get(&aid)
                    .map_or_else(|| format!("AGENT #{}", aid.0), |name| (*name).to_owned()),
                None => "VACANT".to_owned(),
            };
            SeatInspectorSnapshot {
                domain: seat.domain,
                selector_source: seat.selector_source,
                power_weight: seat.power_weight,
                agent_id: seat.occupant,
                agent_name,
            }
        })
        .collect()
}

fn build_org_snapshot(
    org: &Organisation,
    agent_names: &HashMap<AgentId, &str>,
    rollup: Option<&OrgRollupAccum>,
) -> OrgInspectorSnapshot {
    let default_rollup = OrgRollupAccum::default();
    let r = rollup.unwrap_or(&default_rollup);
    OrgInspectorSnapshot {
        id: org.id,
        name: org.name.clone(),
        iso_code: org.iso_code.map(|b| String::from_utf8_lossy(&b).into_owned()),
        kind: org.kind,
        ledger: org.ledger,
        priorities: org.priorities,
        rent_seeking: org.rent_seeking,
        utilization_floor: org.utilization_floor,
        target_buffer_ratio: org.target_buffer_ratio,
        proposer_seat_index: org.governance.proposer_seat_index,
        seats: build_seat_snapshots(org, agent_names),
        rollup_pop: r.pop,
        rollup_unemployment: r.unemployment_rate(),
        rollup_wealth: r.wealth,
        rollup_sectors: r.sectors,
        rollup_avg_edu: avg_five_bucket(&r.edu),
        rollup_avg_health: avg_five_bucket(&r.health),
        rollup_avg_attitude: avg_five_bucket(&r.attitude),
        revenue: 0.0,
        net_profit: 0.0,
    }
}

const fn org_kind_sort_key(kind: OrganisationKind) -> u8 {
    match kind {
        OrganisationKind::NationState => 0,
        OrganisationKind::Megacorp => 1,
        OrganisationKind::JointVenture => 2,
        OrganisationKind::SubOrg => 3,
    }
}

/// Computes unemployed fraction of the active labor force (`unemployed + employed`).
pub fn compute_unemployment_rate(emp: &[u64]) -> f64 {
    let unemployed = emp
        .get(EmploymentStatus::Unemployed as usize)
        .copied()
        .unwrap_or(0);
    let employed = emp
        .get(EmploymentStatus::Employed as usize)
        .copied()
        .unwrap_or(0);
    let labor_force = unemployed.saturating_add(employed);
    if labor_force == 0 {
        0.0
    } else {
        unemployed as f64 / labor_force as f64
    }
}

/// Computes normalized `0.0..=1.0` population-weighted average over a 5-bucket marginal (`0..=4`).
pub fn avg_five_bucket(buckets: &[u64]) -> f32 {
    let mut total = 0_u64;
    let mut weighted = 0_u128;
    for (idx, &count) in buckets.iter().take(5).enumerate() {
        total = total.saturating_add(count);
        weighted = weighted.saturating_add(u128::from(count) * (idx as u128));
    }
    if total == 0 {
        0.0
    } else {
        (weighted as f64 / (4.0 * total as f64)).clamp(0.0, 1.0) as f32
    }
}

fn copy_array<const N: usize>(slice: &[u64]) -> [u64; N] {
    let mut out = [0_u64; N];
    let len = slice.len().min(N);
    out[..len].copy_from_slice(&slice[..len]);
    out
}

fn add_slice_into(dst: &mut [u64], src: &[u64]) {
    for (d, &s) in dst.iter_mut().zip(src.iter()) {
        *d = d.saturating_add(s);
    }
}
