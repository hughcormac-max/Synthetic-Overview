//! Unified `GovernanceStructure` (`1..=6` seats) AI solver: 4-driver `Agent`
//! stance blending, `100%` `PriorityWeights`, coalition majority gates,
//! `OperatingPermit` enforcement, and `SubOrg` Schmitt-trigger hysteresis.

mod allocation;
mod coalition;
mod priorities;
mod stance;

use std::collections::{BTreeMap, HashMap};

use bevy_ecs::prelude::{Entity, Resource, World};

use crate::assets::{AssetStack, ClassAArchetype, ScalarFleetPool};
use crate::economy_solver::ConstructionQueue;
use crate::governance::{
    OperatingPermitTable, Organisation, OrganisationKind, SubOrgDivergenceState,
};
use crate::society::{Agent, CohortAxis, EmploymentStatus};
use crate::types::{ActorId, AgentId, AssetPresetId, OrganisationId, SimError, SurfaceNodeId};
use crate::world::{NodeEconomy, NodeInfrastructure, NodeSociety, NodeSpatial};

use allocation::{
    AllocationContext, AllocationFleetInfo, AllocationNodeInfo, AllocationOutputs,
    run_periodic_allocation,
};
use coalition::update_all_suborg_divergences;
use priorities::{DerivedOrgPolicy, derive_org_policy, weighted_org_stance};
use stance::{OrgSocietySignal, compute_agent_portfolio_biases, compute_org_seat_stances};

pub use coalition::{evaluate_coalition_vote, update_suborg_divergence};
pub use stance::{
    AXIS_ECOLOGICAL_HORIZON, AXIS_ECONOMIC_ORDER, AXIS_GEOPOLITICAL, AXIS_GOVERNANCE_AUTHORITY,
    AXIS_SECURITY_FORCE, AXIS_TECH_FRONTIER, compute_effective_stance, dot_stance,
    normalize_stance,
};

/// ECS resource configuring `step_daily_governance`.
#[derive(Resource, Debug, Clone)]
pub struct GovernanceSolverConfig {
    pub current_day: u64,
    pub allocation_cadence_days: u64,
    pub max_queued_builds_per_org: usize,
    pub min_power_headroom_ratio: f32,
    pub suborg_frictional_threshold: f32,
    pub suborg_loyal_threshold: f32,
    pub suborg_lock_days: u64,
    pub candidate_presets: HashMap<ClassAArchetype, (AssetPresetId, f64)>,
}

impl Default for GovernanceSolverConfig {
    fn default() -> Self {
        Self {
            current_day: 0,
            allocation_cadence_days: 30,
            max_queued_builds_per_org: 2,
            min_power_headroom_ratio: 1.15,
            suborg_frictional_threshold: 0.65,
            suborg_loyal_threshold: 0.35,
            suborg_lock_days: 90,
            candidate_presets: HashMap::new(),
        }
    }
}

impl GovernanceSolverConfig {
    /// Validates numeric config bounds before running the governance solver.
    pub fn validate(&self) -> Result<(), SimError> {
        for (val, label) in [
            (self.min_power_headroom_ratio, "governance.min_power_headroom_ratio"),
            (self.suborg_frictional_threshold, "governance.suborg_frictional_threshold"),
            (self.suborg_loyal_threshold, "governance.suborg_loyal_threshold"),
        ] {
            if !val.is_finite() || val < 0.0 { return Err(SimError::NegativeOrNonFiniteValue(label)); }
        }
        Ok(())
    }
}

/// Deterministic daily governance telemetry emitted by `step_daily_governance`.
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct GovernanceStepSummary {
    pub day: u64,
    pub orgs_updated: u32,
    pub builds_queued: u32,
    pub fleet_upgrades: u32,
    pub welfare_credits_disbursed: f64,
    pub proposals_evaluated: u32,
    pub proposals_passed: u32,
    pub frictional_suborgs: u32,
    pub autonomous_suborgs: u32,
    pub mean_megacorp_rent_seeking: f64,
    pub mean_nation_rent_seeking: f64,
    pub mean_megacorp_buffer: f64,
    pub mean_nation_buffer: f64,
}

struct ExtractedWorld {
    agents: BTreeMap<AgentId, Agent>,
    orgs: BTreeMap<OrganisationId, Organisation>,
    org_entities: BTreeMap<OrganisationId, Entity>,
    asset_eq: BTreeMap<AgentId, f64>,
    fleet_eq: BTreeMap<AgentId, f64>,
    org_signals: BTreeMap<OrganisationId, OrgSocietySignal>,
    nodes_by_id: BTreeMap<SurfaceNodeId, AllocationNodeInfo>,
    sovereign_nodes: BTreeMap<OrganisationId, Vec<SurfaceNodeId>>,
    org_asset_nodes: BTreeMap<OrganisationId, Vec<SurfaceNodeId>>,
    org_fleets: BTreeMap<OrganisationId, Vec<AllocationFleetInfo>>,
}

/// Advances all `Organisation`s through one deterministic daily governance step.
pub fn step_daily_governance(world: &mut World) -> Result<GovernanceStepSummary, SimError> {
    let mut cfg = world.remove_resource::<GovernanceSolverConfig>().unwrap_or_default();
    let mut div = world.remove_resource::<SubOrgDivergenceState>().unwrap_or_default();
    let had_permits = world.contains_resource::<OperatingPermitTable>();
    let permits = world.remove_resource::<OperatingPermitTable>().unwrap_or_default();
    let had_queue = world.contains_resource::<ConstructionQueue>();
    let mut queue = world.remove_resource::<ConstructionQueue>().unwrap_or_default();
    let result = run_daily_governance(world, &mut cfg, &permits, &mut div, &mut queue);
    world.insert_resource(cfg);
    world.insert_resource(div);
    if had_permits { world.insert_resource(permits); }
    if had_queue || !queue.items.is_empty() { world.insert_resource(queue); }
    if let Ok(ref summary) = result { world.insert_resource(summary.clone()); }
    result
}

fn run_daily_governance(
    world: &mut World, cfg: &mut GovernanceSolverConfig, permits: &OperatingPermitTable,
    div: &mut SubOrgDivergenceState, queue: &mut ConstructionQueue,
) -> Result<GovernanceStepSummary, SimError> {
    cfg.validate()?;
    let day = cfg.current_day;
    let run_alloc = cfg.allocation_cadence_days > 0 && day.is_multiple_of(cfg.allocation_cadence_days);
    let mut ex = extract_world_state(world, cfg, run_alloc)?;
    let p_biases = compute_agent_portfolio_biases(&ex.agents, &ex.orgs, &ex.asset_eq, &ex.fleet_eq);
    let (_, base) = compute_org_stances(&ex, &p_biases, &BTreeMap::new(), div);
    let (seat_stances, final_stances) = compute_org_stances(&ex, &p_biases, &base, div);
    let mut policies = BTreeMap::new();
    for (&oid, org) in &mut ex.orgs {
        let seats = seat_stances.get(&oid).map_or(&[][..], Vec::as_slice);
        let pol = derive_org_policy(org, seats, ex.org_signals.get(&oid).copied().unwrap_or_default())?;
        apply_policy(org, pol);
        policies.insert(oid, pol);
    }
    let (frictional, autonomous) = update_all_suborg_divergences(&ex.orgs, &final_stances, day, cfg, div);
    let mut summary = GovernanceStepSummary {
        day, orgs_updated: ex.orgs.len() as u32, frictional_suborgs: frictional,
        autonomous_suborgs: autonomous, ..Default::default()
    };
    let alloc = if run_alloc {
        let ctx = AllocationContext {
            cfg, permits, nodes_by_id: &ex.nodes_by_id, sovereign_nodes: &ex.sovereign_nodes,
            org_asset_nodes: &ex.org_asset_nodes, org_fleets: &ex.org_fleets,
        };
        run_periodic_allocation(&ex.orgs, &seat_stances, &ctx, queue, &mut summary)
    } else { AllocationOutputs::default() };
    writeback_world(world, &ex.org_entities, &policies, &alloc);
    populate_reporting_telemetry(&ex.orgs, &mut summary);
    cfg.current_day = cfg.current_day.saturating_add(1);
    Ok(summary)
}

fn extract_world_state(world: &mut World, cfg: &GovernanceSolverConfig, run_alloc: bool) -> Result<ExtractedWorld, SimError> {
    let mut agents = BTreeMap::new();
    for agent in world.query::<&Agent>().iter(world) { agents.insert(agent.id, agent.clone()); }
    let (mut orgs, mut org_entities) = (BTreeMap::new(), BTreeMap::new());
    for (entity, org) in world.query::<(Entity, &Organisation)>().iter(world) {
        org.governance.validate()?;
        orgs.insert(org.id, org.clone());
        org_entities.insert(org.id, entity);
    }
    let (asset_eq, org_asset_nodes) = extract_assets(world, run_alloc);
    let (fleet_eq, org_fleets) = extract_fleets(world, run_alloc);
    let (org_signals, nodes_by_id, sovereign_nodes) = extract_nodes(world, cfg, run_alloc);
    Ok(ExtractedWorld { agents, orgs, org_entities, asset_eq, fleet_eq, org_signals, nodes_by_id, sovereign_nodes, org_asset_nodes, org_fleets })
}

fn extract_assets(world: &mut World, run_alloc: bool) -> (BTreeMap<AgentId, f64>, BTreeMap<OrganisationId, Vec<SurfaceNodeId>>) {
    let (mut eq, mut nodes): (BTreeMap<AgentId, f64>, BTreeMap<OrganisationId, Vec<SurfaceNodeId>>) = (BTreeMap::new(), BTreeMap::new());
    for stack in world.query::<&AssetStack>().iter(world) {
        accum_agent_equity(&stack.equity_shares, &mut eq);
        if run_alloc { nodes.entry(stack.key.owner_org_id).or_default().push(stack.key.node_id); }
    }
    for list in nodes.values_mut() { list.sort_unstable(); list.dedup(); }
    (eq, nodes)
}

fn extract_fleets(world: &mut World, run_alloc: bool) -> (BTreeMap<AgentId, f64>, BTreeMap<OrganisationId, Vec<AllocationFleetInfo>>) {
    let (mut eq, mut fleets): (BTreeMap<AgentId, f64>, BTreeMap<OrganisationId, Vec<AllocationFleetInfo>>) = (BTreeMap::new(), BTreeMap::new());
    for (entity, pool) in world.query::<(Entity, &ScalarFleetPool)>().iter(world) {
        accum_agent_equity(&pool.equity_shares, &mut eq);
        if run_alloc {
            fleets.entry(pool.owner_org_id).or_default().push(AllocationFleetInfo {
                entity, fleet_id: pool.id, capacity_kt_km_day: pool.capacity_kt_km_day, available_kt_km_day: pool.available_capacity_kt_km_day(),
            });
        }
    }
    for list in fleets.values_mut() { list.sort_by_key(|f| f.fleet_id); }
    (eq, fleets)
}

fn accum_agent_equity(shares: &[(ActorId, f64)], eq: &mut BTreeMap<AgentId, f64>) {
    for &(actor, share) in shares {
        if let ActorId::Agent(aid) = actor && share.is_finite() && share > 0.0 {
            *eq.entry(aid).or_insert(0.0) += share;
        }
    }
}

type NodeExtractTuple = (BTreeMap<OrganisationId, OrgSocietySignal>, BTreeMap<SurfaceNodeId, AllocationNodeInfo>, BTreeMap<OrganisationId, Vec<SurfaceNodeId>>);

fn extract_nodes(world: &mut World, cfg: &GovernanceSolverConfig, run_alloc: bool) -> NodeExtractTuple {
    let mut acc: BTreeMap<OrganisationId, (f64, u64, u64, u64, bool)> = BTreeMap::new();
    let (mut nodes_by_id, mut sov_nodes): (_, BTreeMap<OrganisationId, Vec<SurfaceNodeId>>) = (BTreeMap::new(), BTreeMap::new());
    for (entity, spatial, soc, infra) in world.query::<(Entity, &NodeSpatial, &NodeSociety, &NodeInfrastructure)>().iter(world) {
        let pop = soc.cohort.total_headcount();
        if soc.sovereign_org_id.is_none() && pop == 0 { continue; }
        let tight = infra.power_load_gw > 1.0e-6 && (infra.power_gen_gw / infra.power_load_gw) < cfg.min_power_headroom_ratio;
        if let Some(oid) = soc.sovereign_org_id {
            let emp = soc.cohort.marginal(CohortAxis::EmploymentStatus);
            let unemp = emp[EmploymentStatus::Unemployed as usize];
            let e = acc.entry(oid).or_insert((0.0, 0, 0, 0, false));
            e.0 += f64::from(soc.local_unrest) * (pop.max(1) as f64);
            e.1 = e.1.saturating_add(pop.max(1));
            e.2 = e.2.saturating_add(unemp);
            e.3 = e.3.saturating_add(unemp.saturating_add(emp[EmploymentStatus::Employed as usize]));
            e.4 |= tight;
            if run_alloc { sov_nodes.entry(oid).or_default().push(spatial.id); }
        }
        if run_alloc {
            let w = soc.cohort.marginal(CohortAxis::Wealth);
            nodes_by_id.insert(spatial.id, AllocationNodeInfo {
                entity, node_id: spatial.id, sovereign_org_id: soc.sovereign_org_id, population: pop,
                wealth_marginal: std::array::from_fn(|b| w[b]), power_gen_gw: infra.power_gen_gw,
                power_load_gw: infra.power_load_gw, compute_cap: infra.compute_cap, compute_load: infra.compute_load,
            });
        }
    }
    for list in sov_nodes.values_mut() { list.sort_unstable(); }
    let signals = acc.into_iter().map(|(oid, (uw, pw, u, l, has_tight_power))| (oid, OrgSocietySignal {
        mean_unrest: if pw > 0 { (uw / (pw as f64)) as f32 } else { 0.0 },
        unemployment_rate: if l > 0 { (u as f64 / l as f64) as f32 } else { 0.0 },
        has_tight_power,
    })).collect();
    (signals, nodes_by_id, sov_nodes)
}

type FullStances = (BTreeMap<OrganisationId, Vec<[f32; 6]>>, BTreeMap<OrganisationId, [f32; 6]>);

fn compute_org_stances(ex: &ExtractedWorld, pb: &BTreeMap<AgentId, [f32; 6]>, prior: &BTreeMap<OrganisationId, [f32; 6]>, div: &SubOrgDivergenceState) -> FullStances {
    let (mut seat_map, mut org_map) = (BTreeMap::new(), BTreeMap::new());
    for (&oid, org) in &ex.orgs {
        let seats = compute_org_seat_stances(org, &ex.agents, pb, ex.org_signals.get(&oid).copied().unwrap_or_default(), prior, div);
        org_map.insert(oid, weighted_org_stance(org, &seats));
        seat_map.insert(oid, seats);
    }
    (seat_map, org_map)
}

fn apply_policy(org: &mut Organisation, p: DerivedOrgPolicy) {
    org.priorities = p.priorities;
    org.rent_seeking = p.rent_seeking;
    org.utilization_floor = p.utilization_floor;
    org.target_buffer_ratio = p.target_buffer_ratio;
}

fn writeback_world(world: &mut World, entities: &BTreeMap<OrganisationId, Entity>, policies: &BTreeMap<OrganisationId, DerivedOrgPolicy>, alloc: &AllocationOutputs) {
    for (&oid, &entity) in entities {
        if let Some(mut org) = world.get_mut::<Organisation>(entity) {
            if let Some(&pol) = policies.get(&oid) { apply_policy(&mut org, pol); }
            if let Some(&delta) = alloc.org_cash.get(&oid) { org.ledger.cash_balance = (org.ledger.cash_balance + delta).max(0.0); }
        }
    }
    for (&entity, &delta_cap) in &alloc.fleet_cap {
        if let Some(mut pool) = world.get_mut::<ScalarFleetPool>(entity) { pool.capacity_kt_km_day = (pool.capacity_kt_km_day + delta_cap).max(0.0); }
    }
    for (&entity, &buckets) in &alloc.node_welfare {
        if let Some(mut econ) = world.get_mut::<NodeEconomy>(entity) {
            for (dst, src) in econ.household_cash.by_wealth_bucket.iter_mut().zip(buckets) { *dst += src; }
        }
    }
}

/// Groups emergent org telemetry by `org.kind` strictly for reporting (never policy).
fn populate_reporting_telemetry(orgs: &BTreeMap<OrganisationId, Organisation>, summary: &mut GovernanceStepSummary) {
    let (mut mn, mut mr, mut mb, mut nn, mut nr, mut nb) = (0u32, 0.0_f64, 0.0_f64, 0u32, 0.0_f64, 0.0_f64);
    for org in orgs.values() {
        match org.kind {
            OrganisationKind::Megacorp => { mn += 1; mr += f64::from(org.rent_seeking); mb += f64::from(org.target_buffer_ratio); }
            OrganisationKind::NationState => { nn += 1; nr += f64::from(org.rent_seeking); nb += f64::from(org.target_buffer_ratio); }
            OrganisationKind::JointVenture | OrganisationKind::SubOrg => {}
        }
    }
    if mn > 0 { summary.mean_megacorp_rent_seeking = mr / f64::from(mn); summary.mean_megacorp_buffer = mb / f64::from(mn); }
    if nn > 0 { summary.mean_nation_rent_seeking = nr / f64::from(nn); summary.mean_nation_buffer = nb / f64::from(nn); }
}
