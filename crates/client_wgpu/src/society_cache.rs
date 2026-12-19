//! Read-only Earth `CohortGrid` per-node snapshots and `Organisation` / `GovernanceStructure`
//! inspector caches with exact `Nation-Org` demographic roll-up aggregation.

use std::collections::HashMap;
use sim_core::{
    ActorLedger, Agent, AgentId, CohortAxis, CohortGrid, EARTH_NODE_COUNT, EmploymentStatus,
    GovernanceStepSummary, MacroStepSummary, NationOrgRollups, NodeEconomy, NodeSociety,
    Organisation, OrganisationId, OrganisationKind, PriorityWeights, SeatDomain, SelectorSource,
    SubOrgDivergenceRecord, SubOrgDivergenceState, SurfaceNodeId,
};
use sim_data::EARTH_ID;
use crate::telemetry_detail::{AgentCardSnapshot, AgentSeatRef, GovernanceSummarySnapshot};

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
    pub const fn has_cohort(&self) -> bool { self.total_pop > 0 }

    /// Extracts a read-only `NodeCohortSnapshot` from live `NodeSociety` and optional `NodeEconomy`.
    pub fn from_society(society: &NodeSociety, econ: Option<&NodeEconomy>) -> Self {
        let c = &society.cohort;
        Self {
            total_pop: c.total_headcount(),
            unemployment_rate: compute_unemployment_rate(c.marginal(CohortAxis::EmploymentStatus)),
            sectors: copy_array(c.marginal(CohortAxis::Sector)),
            wealth_buckets: copy_array(c.marginal(CohortAxis::Wealth)),
            avg_edu: avg_five_bucket(c.marginal(CohortAxis::Education)),
            avg_health: avg_five_bucket(c.marginal(CohortAxis::Health)),
            avg_attitude: avg_five_bucket(c.marginal(CohortAxis::CivicAttitude)),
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

/// Read-only global macroeconomic telemetry snapshot extracted from `MacroStepSummary`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MacroSummarySnapshot {
    pub day: u64, pub cpi: f64, pub global_base_rate: f64,
    pub unemployment_rate: f64, pub total_global_grp: f64,
}

impl MacroSummarySnapshot {
    /// Projects a live `MacroStepSummary` resource into a compact UI snapshot.
    pub const fn from_summary(s: &MacroStepSummary) -> Self {
        Self { day: s.day, cpi: s.cpi, global_base_rate: s.global_base_rate, unemployment_rate: s.unemployment_rate, total_global_grp: s.total_global_grp }
    }
}

/// Optional Slice 3 ECS resource references consumed when syncing Earth society telemetry.
#[derive(Debug, Default, Clone, Copy)]
pub struct SocietySolverResources<'a> {
    pub nation_rollups: Option<&'a NationOrgRollups>,
    pub macro_summary: Option<&'a MacroStepSummary>,
    pub suborg_divergence: Option<&'a SubOrgDivergenceState>,
    pub governance_summary: Option<&'a GovernanceStepSummary>,
}

/// Read-only institutional, governance, ledger, and `Nation-Org` demographic roll-up snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct OrgInspectorSnapshot {
    pub id: OrganisationId, pub name: String, pub iso_code: Option<String>,
    pub kind: OrganisationKind, pub parent_org_id: Option<OrganisationId>,
    pub child_org_ids: Vec<OrganisationId>, pub divergence: Option<SubOrgDivergenceRecord>,
    pub owned_node_count: u32, pub ledger: ActorLedger, pub priorities: PriorityWeights,
    pub rent_seeking: f32, pub utilization_floor: f32, pub target_buffer_ratio: f32,
    pub proposer_seat_index: u8, pub seats: Vec<SeatInspectorSnapshot>,
    pub rollup_pop: u64,
    /// Unemployed fraction of active labor force across sovereign nodes (`0..=1`).
    pub rollup_unemployment: f64,
    pub rollup_wealth: [u64; 5], pub rollup_sectors: [u64; 8],
    pub rollup_avg_edu: f32, pub rollup_avg_health: f32, pub rollup_avg_attitude: f32,
    pub revenue: f64, pub net_profit: f64,
}

#[derive(Debug, Default)]
struct OrgRollupAccum {
    pop: u64, unemployed: u64, employed: u64,
    wealth: [u64; 5], sectors: [u64; 8],
    edu: [u64; 5], health: [u64; 5], attitude: [u64; 5],
}

impl OrgRollupAccum {
    fn from_cohort(cohort: &CohortGrid) -> Self {
        let mut acc = Self::default();
        acc.add_cohort(cohort);
        acc
    }

    fn add_cohort(&mut self, cohort: &CohortGrid) {
        if cohort.total_headcount() == 0 { return; }
        self.pop = self.pop.saturating_add(cohort.total_headcount());
        let emp = cohort.marginal(CohortAxis::EmploymentStatus);
        self.unemployed = self.unemployed.saturating_add(emp.get(EmploymentStatus::Unemployed as usize).copied().unwrap_or(0));
        self.employed = self.employed.saturating_add(emp.get(EmploymentStatus::Employed as usize).copied().unwrap_or(0));
        add_slice_into(&mut self.wealth, cohort.marginal(CohortAxis::Wealth));
        add_slice_into(&mut self.sectors, cohort.marginal(CohortAxis::Sector));
        add_slice_into(&mut self.edu, cohort.marginal(CohortAxis::Education));
        add_slice_into(&mut self.health, cohort.marginal(CohortAxis::Health));
        add_slice_into(&mut self.attitude, cohort.marginal(CohortAxis::CivicAttitude));
    }

    fn unemployment_rate(&self) -> f64 { compute_unemployment_rate(&[self.unemployed, self.employed]) }
}

/// Pure helper syncing Earth node cohorts, org snapshots, interlocking agent cards, and summaries.
#[allow(clippy::too_many_arguments)]
pub fn sync_earth_society_from_iter<'a>(
    nodes: impl Iterator<Item = (SurfaceNodeId, &'a NodeSociety, Option<&'a NodeEconomy>)>,
    orgs_iter: impl Iterator<Item = &'a Organisation>,
    agents_iter: impl Iterator<Item = &'a Agent>,
    resources: SocietySolverResources<'_>,
    node_cohorts: &mut Vec<NodeCohortSnapshot>,
    orgs: &mut Vec<OrgInspectorSnapshot>,
    macro_out: &mut Option<MacroSummarySnapshot>,
    agents_out: &mut Vec<AgentCardSnapshot>,
    governance_out: &mut Option<GovernanceSummarySnapshot>,
) -> bool {
    let cached_rollups = resources.nation_rollups.filter(|r| !r.by_org.is_empty());
    let (mut live_rollups, mut owned_counts) = (HashMap::new(), HashMap::new());
    let has_nodes = sync_node_cohorts(nodes, cached_rollups.is_none(), node_cohorts, &mut live_rollups, &mut owned_counts);
    *macro_out = resources.macro_summary.map(MacroSummarySnapshot::from_summary);
    *governance_out = resources.governance_summary.map(GovernanceSummarySnapshot::from_summary);
    let macro_by_org: HashMap<OrganisationId, (f64, f64)> = resources
        .macro_summary
        .map(|s| s.org_telemetry.iter().map(|t| (t.org_id, (t.revenue, t.net_profit))).collect())
        .unwrap_or_default();
    let agents_list: Vec<&Agent> = agents_iter.collect();
    let agent_names: HashMap<AgentId, &str> = agents_list.iter().map(|a| (a.id, a.name.as_str())).collect();
    let orgs_list: Vec<&Organisation> = orgs_iter.collect();
    let (mut children_by_parent, mut seats_by_agent) = (HashMap::new(), HashMap::new());
    collect_org_relations(&orgs_list, &mut children_by_parent, &mut seats_by_agent);

    orgs.clear();
    for org in &orgs_list {
        let cached = cached_rollups.and_then(|nr| nr.by_org.get(&org.id)).map(|g| OrgRollupAccum::from_cohort(g));
        let rollup = cached.as_ref().or_else(|| live_rollups.get(&org.id));
        let flows = macro_by_org.get(&org.id).copied().unwrap_or((0.0, 0.0));
        let mut children = children_by_parent.remove(&org.id).unwrap_or_default();
        children.sort_unstable_by_key(|id| id.0);
        let div = resources.suborg_divergence.and_then(|d| d.by_org.get(&org.id).copied());
        let owned = owned_counts.get(&org.id).copied().unwrap_or(0);
        orgs.push(build_org_snapshot(org, &agent_names, rollup, flows, children, div, owned));
    }
    orgs.sort_unstable_by_key(|o| (org_kind_sort_key(o.kind), o.id.0));
    populate_agent_cards(&agents_list, &mut seats_by_agent, agents_out);
    if !has_nodes { node_cohorts.clear(); }
    has_nodes || !orgs.is_empty() || !agents_out.is_empty()
}

fn sync_node_cohorts<'a>(
    nodes: impl Iterator<Item = (SurfaceNodeId, &'a NodeSociety, Option<&'a NodeEconomy>)>,
    accumulate_live: bool,
    node_cohorts: &mut Vec<NodeCohortSnapshot>,
    live_rollups: &mut HashMap<OrganisationId, OrgRollupAccum>,
    owned_counts: &mut HashMap<OrganisationId, u32>,
) -> bool {
    if node_cohorts.len() < EARTH_NODE_COUNT as usize {
        node_cohorts.resize_with(EARTH_NODE_COUNT as usize, NodeCohortSnapshot::default);
    }
    let mut has_nodes = false;
    for (node_id, society, econ) in nodes {
        if node_id.body_id != EARTH_ID { continue; }
        if let Some(slot) = node_cohorts.get_mut(node_id.node_index as usize) {
            *slot = NodeCohortSnapshot::from_society(society, econ);
            has_nodes = true;
        }
        if let Some(org_id) = society.sovereign_org_id {
            let cnt = owned_counts.entry(org_id).or_insert(0);
            *cnt = cnt.saturating_add(1);
            if accumulate_live && society.cohort.total_headcount() > 0 {
                live_rollups.entry(org_id).or_default().add_cohort(&society.cohort);
            }
        }
    }
    has_nodes
}

fn collect_org_relations(
    orgs_list: &[&Organisation],
    children_by_parent: &mut HashMap<OrganisationId, Vec<OrganisationId>>,
    seats_by_agent: &mut HashMap<AgentId, Vec<AgentSeatRef>>,
) {
    for org in orgs_list {
        if let Some(pid) = org.parent_org_id { children_by_parent.entry(pid).or_default().push(org.id); }
        for (idx, seat) in org.governance.seats.iter().enumerate() {
            if let Some(aid) = seat.occupant {
                seats_by_agent.entry(aid).or_default().push(AgentSeatRef {
                    org_id: org.id, org_name: org.name.clone(), org_kind: org.kind, domain: seat.domain,
                    selector_source: seat.selector_source, power_weight: seat.power_weight,
                    is_proposer: idx == usize::from(org.governance.proposer_seat_index),
                });
            }
        }
    }
}

fn populate_agent_cards(
    agents_list: &[&Agent],
    seats_by_agent: &mut HashMap<AgentId, Vec<AgentSeatRef>>,
    agents_out: &mut Vec<AgentCardSnapshot>,
) {
    agents_out.clear();
    for agent in agents_list {
        let mut seats = seats_by_agent.remove(&agent.id).unwrap_or_default();
        seats.sort_unstable_by_key(|s| (org_kind_sort_key(s.org_kind), s.org_id.0));
        agents_out.push(AgentCardSnapshot {
            id: agent.id, name: agent.name.clone(), home_node: agent.home_node, coords: agent.coords,
            ideology: agent.ideology, temperament: agent.temperament, ledger: agent.ledger, seats,
        });
    }
    agents_out.sort_unstable_by_key(|a| a.id.0);
}

fn build_org_snapshot(
    org: &Organisation, agent_names: &HashMap<AgentId, &str>, rollup: Option<&OrgRollupAccum>,
    (revenue, net_profit): (f64, f64), child_org_ids: Vec<OrganisationId>,
    divergence: Option<SubOrgDivergenceRecord>, owned_node_count: u32,
) -> OrgInspectorSnapshot {
    let default_rollup = OrgRollupAccum::default();
    let r = rollup.unwrap_or(&default_rollup);
    let seats = org.governance.seats.iter().map(|s| SeatInspectorSnapshot {
        domain: s.domain, selector_source: s.selector_source, power_weight: s.power_weight, agent_id: s.occupant,
        agent_name: s.occupant.map_or_else(|| "VACANT".to_owned(), |aid| agent_names.get(&aid).map_or_else(|| format!("AGENT #{}", aid.0), |n| (*n).to_owned())),
    }).collect();
    OrgInspectorSnapshot {
        id: org.id, name: org.name.clone(), iso_code: org.iso_code.map(|b| String::from_utf8_lossy(&b).into_owned()),
        kind: org.kind, parent_org_id: org.parent_org_id, child_org_ids, divergence, owned_node_count,
        ledger: org.ledger, priorities: org.priorities, rent_seeking: org.rent_seeking,
        utilization_floor: org.utilization_floor, target_buffer_ratio: org.target_buffer_ratio,
        proposer_seat_index: org.governance.proposer_seat_index, seats,
        rollup_pop: r.pop, rollup_unemployment: r.unemployment_rate(), rollup_wealth: r.wealth,
        rollup_sectors: r.sectors, rollup_avg_edu: avg_five_bucket(&r.edu),
        rollup_avg_health: avg_five_bucket(&r.health), rollup_avg_attitude: avg_five_bucket(&r.attitude),
        revenue, net_profit,
    }
}

const fn org_kind_sort_key(kind: OrganisationKind) -> u8 {
    match kind { OrganisationKind::NationState => 0, OrganisationKind::Megacorp => 1, OrganisationKind::JointVenture => 2, OrganisationKind::SubOrg => 3 }
}

/// Computes unemployed fraction of the active labor force (`unemployed + employed`).
pub fn compute_unemployment_rate(emp: &[u64]) -> f64 {
    let unemployed = emp.get(EmploymentStatus::Unemployed as usize).copied().unwrap_or(0);
    let employed = emp.get(EmploymentStatus::Employed as usize).copied().unwrap_or(0);
    let labor_force = unemployed.saturating_add(employed);
    if labor_force == 0 { 0.0 } else { unemployed as f64 / labor_force as f64 }
}

/// Computes normalized `0.0..=1.0` population-weighted average over a 5-bucket marginal (`0..=4`).
pub fn avg_five_bucket(buckets: &[u64]) -> f32 {
    let (mut total, mut weighted) = (0_u64, 0_u128);
    for (idx, &count) in buckets.iter().take(5).enumerate() {
        total = total.saturating_add(count);
        weighted = weighted.saturating_add(u128::from(count) * (idx as u128));
    }
    if total == 0 { 0.0 } else { (weighted as f64 / (4.0 * total as f64)).clamp(0.0, 1.0) as f32 }
}

fn copy_array<const N: usize>(slice: &[u64]) -> [u64; N] {
    let mut out = [0_u64; N];
    out[..slice.len().min(N)].copy_from_slice(&slice[..slice.len().min(N)]);
    out
}

fn add_slice_into(dst: &mut [u64], src: &[u64]) {
    for (d, &s) in dst.iter_mut().zip(src.iter()) { *d = d.saturating_add(s); }
}
