//! Reusable ECS scratch buffers and canonical sorted extraction/writeback
//! for the deterministic 5-step macroeconomic solver.

use std::collections::{HashMap, HashSet};

use bevy_ecs::prelude::{Entity, Resource, World};
use smallvec::SmallVec;

use crate::assets::{AssetOutput, AssetStack, ClassAArchetype, ClassCFleetKind, ScalarFleetPool};
use crate::governance::{ActorLedger, Organisation, OrganisationKind};
use crate::logistics::SurfaceLogisticsGraph;
use crate::resources::{COMMODITY_TIER_COUNT, CommodityId, RESOURCE_CATEGORY_COUNT};
use crate::society::{Agent, CohortAxis, EmploymentStatus};
use crate::types::{
    ActorId, AgentId, AssetPresetId, AssetStackId, AstroNodeId, FleetPoolId, OrganisationId,
    SurfaceDomain, SurfaceNodeId, TrialStage,
};
use crate::world::{NodeEconomy, NodeEnvironment, NodeSociety, NodeSpatial};

use super::{MacroPresetSpec, MacroSolverConfig, OrgMacroTelemetry};

pub(super) const CELL_COUNT: usize = RESOURCE_CATEGORY_COUNT * COMMODITY_TIER_COUNT;

#[inline]
pub(super) const fn cell_flat_idx(cid: CommodityId) -> usize {
    cid.category.index() * COMMODITY_TIER_COUNT + cid.tier.index()
}

pub(super) fn preset_enabled(spec: &MacroPresetSpec, stage: TrialStage) -> bool {
    let out_ok = !matches!(spec.output, AssetOutput::Stockpile(c) if !c.tier.is_enabled_in(stage));
    out_ok && spec.inputs.iter().all(|i| i.commodity.tier.is_enabled_in(stage))
}

#[derive(Debug, Clone)]
pub(super) struct MacroPresetEntry {
    pub spec: MacroPresetSpec,
    pub enabled: bool,
}

#[derive(Debug, Clone)]
pub(super) struct MacroNodeWork {
    pub entity: Entity,
    pub id: SurfaceNodeId,
    pub sovereign_org_id: Option<OrganisationId>,
    pub population: u64,
    pub employed: u64,
    pub unemployed: u64,
    pub wealth_pop: [u64; 5],
    pub local_grp: f64,
    pub household_cash: [f64; 5],
    pub spot_prices: [f64; CELL_COUNT],
    pub spot_live_mask: u64,
    pub stack_start: usize,
    pub stack_end: usize,
    pub wages_earned: f64,
    pub daily_value_added: f64,
    pub welfare_received: f64,
    pub has_pop_or_stacks: bool,
}

#[derive(Debug, Clone)]
pub(super) struct MacroOrgWork {
    pub entity: Entity,
    pub id: OrganisationId,
    pub kind: OrganisationKind,
    pub home_nation_id: Option<OrganisationId>,
    pub ledger: ActorLedger,
    pub rent_seeking: f32,
    pub utilization_floor: f32,
    pub social_welfare_priority: f32,
    pub financial_reserves_priority: f32,
    pub taxes_collected: f64,
    pub sovereign_pop: u64,
    pub telemetry: OrgMacroTelemetry,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct MacroAgentWork {
    pub entity: Entity,
    pub id: AgentId,
    pub ledger: ActorLedger,
    pub dirty: bool,
}

#[derive(Debug, Clone)]
pub(super) struct MacroStackWork {
    pub entity: Entity,
    pub id: AssetStackId,
    pub node_id: SurfaceNodeId,
    pub node_slot: usize,
    pub owner_org_id: OrganisationId,
    pub owner_org_slot: Option<usize>,
    pub archetype: ClassAArchetype,
    pub preset_idx: Option<usize>,
    pub count: u32,
    pub health: f32,
    pub utilization: f32,
    pub next_utilization: f32,
    pub dirty_util: bool,
    pub power_fulfillment: f32,
    pub compute_fulfillment: f32,
    pub equity_shares: SmallVec<[(ActorId, f64); 4]>,
}

#[derive(Debug, Clone)]
pub(super) struct MacroFleetWork {
    pub id: FleetPoolId,
    pub kind: ClassCFleetKind,
    pub owner_org_id: OrganisationId,
    pub body_id: AstroNodeId,
    pub equity_shares: SmallVec<[(ActorId, f64); 4]>,
}

/// Reusable ECS scratch buffers for `step_daily_macro`, skipping empty/ocean nodes
/// and maintaining strictly canonical ID sort order for bit-exact determinism.
#[derive(Resource, Debug, Default)]
pub struct MacroSolverScratch {
    pub(super) wage_index: f64,
    pub(super) presets: Vec<MacroPresetEntry>,
    pub(super) preset_index: HashMap<AssetPresetId, usize>,
    pub(super) nodes: Vec<MacroNodeWork>,
    pub(super) node_index: HashMap<SurfaceNodeId, usize>,
    pub(super) orgs: Vec<MacroOrgWork>,
    pub(super) org_index: HashMap<OrganisationId, usize>,
    pub(super) agents: Vec<MacroAgentWork>,
    pub(super) agent_index: HashMap<AgentId, usize>,
    pub(super) stacks: Vec<MacroStackWork>,
    pub(super) fleets: Vec<MacroFleetWork>,
    pub(super) fleet_index: HashMap<FleetPoolId, usize>,
    pub(super) corridor_order: Vec<usize>,
    pub(super) active_node_ids: HashSet<SurfaceNodeId>,
    pub(super) node_output_totals: Vec<(AssetOutput, f64)>,
    pub(super) node_org_outputs: Vec<(AssetOutput, OrganisationId, f64)>,
}

impl MacroSolverScratch {
    pub(super) fn begin_step(&mut self, config: &MacroSolverConfig) {
        if !self.wage_index.is_finite() || self.wage_index <= 0.0 {
            self.wage_index = 1.0;
        }
        self.presets.clear(); self.preset_index.clear();
        self.nodes.clear(); self.node_index.clear();
        self.orgs.clear(); self.org_index.clear();
        self.agents.clear(); self.agent_index.clear();
        self.stacks.clear(); self.fleets.clear();
        self.fleet_index.clear(); self.corridor_order.clear();
        self.active_node_ids.clear();

        let mut ids: Vec<AssetPresetId> = config.presets.keys().copied().collect();
        ids.sort_unstable();
        for pid in ids {
            let spec = config.presets[&pid].clone();
            let enabled = preset_enabled(&spec, config.stage);
            self.preset_index.insert(pid, self.presets.len());
            self.presets.push(MacroPresetEntry { spec, enabled });
        }
    }
}

pub(super) fn extract_macro_world(
    world: &mut World, config: &MacroSolverConfig,
    graph: Option<&SurfaceLogisticsGraph>, scratch: &mut MacroSolverScratch,
) {
    extract_actors_and_fleets(world, scratch);
    collect_active_endpoints(world, graph, scratch);
    extract_nodes(world, config, scratch);
    extract_stacks_and_bind(world, scratch);
}

fn extract_actors_and_fleets(world: &mut World, scratch: &mut MacroSolverScratch) {
    for (entity, o) in world.query::<(Entity, &Organisation)>().iter(world) {
        scratch.orgs.push(MacroOrgWork {
            entity, id: o.id, kind: o.kind, home_nation_id: o.home_nation_id, ledger: o.ledger,
            rent_seeking: o.rent_seeking, utilization_floor: o.utilization_floor,
            social_welfare_priority: o.priorities.social_welfare_civic,
            financial_reserves_priority: o.priorities.financial_reserves_ma,
            taxes_collected: 0.0, sovereign_pop: 0,
            telemetry: OrgMacroTelemetry {
                org_id: o.id, revenue: 0.0, costs: 0.0, taxes_paid: 0.0,
                net_profit: 0.0, monopoly_rent_collected: 0.0, book_value: 0.0,
            },
        });
    }
    scratch.orgs.sort_unstable_by_key(|o| o.id);
    for (i, o) in scratch.orgs.iter().enumerate() { scratch.org_index.insert(o.id, i); }

    for (entity, a) in world.query::<(Entity, &Agent)>().iter(world) {
        scratch.agents.push(MacroAgentWork { entity, id: a.id, ledger: a.ledger, dirty: false });
    }
    scratch.agents.sort_unstable_by_key(|a| a.id);
    for (i, a) in scratch.agents.iter().enumerate() { scratch.agent_index.insert(a.id, i); }

    for p in world.query::<&ScalarFleetPool>().iter(world) {
        scratch.fleets.push(MacroFleetWork {
            id: p.id, kind: p.kind, owner_org_id: p.owner_org_id,
            body_id: p.body_id, equity_shares: p.equity_shares.clone(),
        });
    }
    scratch.fleets.sort_unstable_by_key(|f| f.id);
    for (i, f) in scratch.fleets.iter().enumerate() { scratch.fleet_index.insert(f.id, i); }
}

fn collect_active_endpoints(world: &mut World, graph: Option<&SurfaceLogisticsGraph>, scratch: &mut MacroSolverScratch) {
    for stack in world.query::<&AssetStack>().iter(world) { scratch.active_node_ids.insert(stack.key.node_id); }
    if let Some(g) = graph {
        scratch.corridor_order.extend(0..g.corridors.len());
        scratch.corridor_order.sort_unstable_by_key(|&idx| g.corridors[idx].id);
        for &idx in &scratch.corridor_order {
            if !g.corridors[idx].in_transit.is_empty() {
                scratch.active_node_ids.insert(g.corridors[idx].origin);
                scratch.active_node_ids.insert(g.corridors[idx].destination);
            }
        }
    }
}

fn extract_nodes(world: &mut World, config: &MacroSolverConfig, scratch: &mut MacroSolverScratch) {
    let mut q = world.query::<(Entity, &NodeSpatial, &NodeEnvironment, &NodeEconomy, &NodeSociety)>();
    for (entity, spatial, env, econ, soc) in q.iter(world) {
        let pop = soc.cohort.total_headcount();
        let has_ext = scratch.active_node_ids.contains(&spatial.id);
        if (env.substrate == SurfaceDomain::Hydrospheric || econ.assets.is_empty()) && !has_ext && pop == 0 {
            continue;
        }
        let (spot_prices, spot_live_mask) = snapshot_spot_prices(econ, config);
        let emp = soc.cohort.marginal(CohortAxis::EmploymentStatus);
        let mut wealth_pop = [0u64; 5];
        wealth_pop.copy_from_slice(soc.cohort.marginal(CohortAxis::Wealth));
        scratch.nodes.push(MacroNodeWork {
            entity, id: spatial.id, sovereign_org_id: soc.sovereign_org_id, population: pop,
            employed: emp[EmploymentStatus::Employed as usize],
            unemployed: emp[EmploymentStatus::Unemployed as usize],
            wealth_pop, local_grp: econ.local_grp, household_cash: econ.household_cash.by_wealth_bucket,
            spot_prices, spot_live_mask, stack_start: 0, stack_end: 0,
            wages_earned: 0.0, daily_value_added: 0.0, welfare_received: 0.0,
            has_pop_or_stacks: pop > 0 || !econ.assets.is_empty() || has_ext,
        });
    }
    scratch.nodes.sort_unstable_by_key(|n| n.id);
    for (i, n) in scratch.nodes.iter().enumerate() {
        scratch.node_index.insert(n.id, i);
        if n.population > 0 && let Some(oid) = n.sovereign_org_id && let Some(&os) = scratch.org_index.get(&oid) {
            scratch.orgs[os].sovereign_pop = scratch.orgs[os].sovereign_pop.saturating_add(n.population);
        }
    }
}

fn snapshot_spot_prices(econ: &NodeEconomy, config: &MacroSolverConfig) -> ([f64; CELL_COUNT], u64) {
    let (mut prices, mut live_mask) = ([0.0_f64; CELL_COUNT], 0u64);
    for ci in 0..RESOURCE_CATEGORY_COUNT {
        for ti in 0..COMMODITY_TIER_COUNT {
            let flat = ci * COMMODITY_TIER_COUNT + ti;
            let spot = econ.stockpiles.cells[ci][ti].potential_spot;
            if spot.is_finite() && spot > 0.0 { prices[flat] = spot; live_mask |= 1u64 << flat; }
            else { prices[flat] = config.p_base[ci][ti].max(1.0e-6); }
        }
    }
    (prices, live_mask)
}

fn extract_stacks_and_bind(world: &mut World, scratch: &mut MacroSolverScratch) {
    for (entity, s) in world.query::<(Entity, &AssetStack)>().iter(world) {
        let Some(&node_slot) = scratch.node_index.get(&s.key.node_id) else { continue; };
        scratch.stacks.push(MacroStackWork {
            entity, id: s.id, node_id: s.key.node_id, node_slot, owner_org_id: s.key.owner_org_id,
            owner_org_slot: scratch.org_index.get(&s.key.owner_org_id).copied(),
            archetype: s.key.archetype, preset_idx: scratch.preset_index.get(&s.key.preset_id).copied(),
            count: s.count, health: s.avg_condition_health, utilization: s.utilization,
            next_utilization: s.utilization, dirty_util: false,
            power_fulfillment: s.power_fulfillment, compute_fulfillment: s.compute_fulfillment,
            equity_shares: s.equity_shares.clone(),
        });
    }
    scratch.stacks.sort_unstable_by_key(|s| (s.node_id, s.id));
    for (idx, s) in scratch.stacks.iter().enumerate() {
        let node = &mut scratch.nodes[s.node_slot];
        if node.stack_start == 0 && node.stack_end == 0 { node.stack_start = idx; }
        node.stack_end = idx + 1;
        node.has_pop_or_stacks = true;
    }
}

/// Writes mutated macro ledgers, household cash, `local_grp`, and damped utilizations back to ECS.
/// Never touches `NodeEconomy.stockpiles` (strict physical mass conservation asymmetry).
pub(super) fn writeback_macro_world(world: &mut World, scratch: &MacroSolverScratch) {
    for n in &scratch.nodes {
        if let Some(mut e) = world.get_mut::<NodeEconomy>(n.entity) {
            e.local_grp = n.local_grp;
            e.household_cash.by_wealth_bucket = n.household_cash;
        }
    }
    for s in &scratch.stacks {
        if s.dirty_util && let Some(mut c) = world.get_mut::<AssetStack>(s.entity) { c.utilization = s.next_utilization; }
    }
    for o in &scratch.orgs { if let Some(mut c) = world.get_mut::<Organisation>(o.entity) { c.ledger = o.ledger; } }
    for a in &scratch.agents { if a.dirty && let Some(mut c) = world.get_mut::<Agent>(a.entity) { c.ledger = a.ledger; } }
}
