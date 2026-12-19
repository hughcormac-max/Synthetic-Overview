//! Periodic (`allocation_cadence_days`) surplus capital routing via `100%`
//! `PriorityWeights`, coalition majority gates, `OperatingPermitTable` enforcement,
//! and `NodeInfrastructure` power/compute headroom protection.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use bevy_ecs::prelude::Entity;

use crate::assets::{ClassAArchetype, ConstructionQueueItem};
use crate::economy_solver::ConstructionQueue;
use crate::governance::{
    GovernanceProposal, GovernanceProposalKind, OperatingPermit, OperatingPermitTable, Organisation,
};
use crate::types::{AssetPresetId, FleetPoolId, OrganisationId, SurfaceNodeId};

use super::coalition::evaluate_coalition_vote;
use super::stance::normalize_stance;
use super::{GovernanceSolverConfig, GovernanceStepSummary};

const BUILD_CREDITS_PER_CAP: f64 = 1_000.0;
const MIN_FLEET_UPGRADE_CREDITS: f64 = 1_000.0;
const PROGRESSIVE_WEALTH_WEIGHTS: [f64; 5] = [0.40, 0.30, 0.18, 0.09, 0.03];

#[derive(Debug, Clone, Copy)]
pub(crate) struct AllocationNodeInfo {
    pub entity: Entity,
    pub node_id: SurfaceNodeId,
    pub sovereign_org_id: Option<OrganisationId>,
    pub population: u64,
    pub wealth_marginal: [u64; 5],
    pub power_gen_gw: f32,
    pub power_load_gw: f32,
    pub compute_cap: f32,
    pub compute_load: f32,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct AllocationFleetInfo {
    pub entity: Entity,
    pub fleet_id: FleetPoolId,
    pub capacity_kt_km_day: f64,
    pub available_kt_km_day: f64,
}

#[derive(Debug, Default)]
pub(crate) struct AllocationOutputs {
    pub org_cash: BTreeMap<OrganisationId, f64>,
    pub fleet_cap: BTreeMap<Entity, f64>,
    pub node_welfare: BTreeMap<Entity, [f64; 5]>,
}

pub(crate) struct AllocationContext<'a> {
    pub cfg: &'a GovernanceSolverConfig,
    pub permits: &'a OperatingPermitTable,
    pub nodes_by_id: &'a BTreeMap<SurfaceNodeId, AllocationNodeInfo>,
    pub sovereign_nodes: &'a BTreeMap<OrganisationId, Vec<SurfaceNodeId>>,
    pub org_asset_nodes: &'a BTreeMap<OrganisationId, Vec<SurfaceNodeId>>,
    pub org_fleets: &'a BTreeMap<OrganisationId, Vec<AllocationFleetInfo>>,
}

struct OrgAllocState<'a> {
    org: &'a Organisation,
    seat_stances: &'a [[f32; 6]],
    proposer: [f32; 6],
    budget: f64,
    cash_avail: f64,
}

/// Routes surplus capital for all organisations on an allocation cadence day.
pub(crate) fn run_periodic_allocation(
    orgs: &BTreeMap<OrganisationId, Organisation>,
    seat_stances_by_org: &BTreeMap<OrganisationId, Vec<[f32; 6]>>,
    ctx: &AllocationContext<'_>,
    queue: &mut ConstructionQueue,
    summary: &mut GovernanceStepSummary,
) -> AllocationOutputs {
    let mut outputs = AllocationOutputs::default();
    let mut queued: BTreeMap<OrganisationId, usize> = BTreeMap::new();
    for item in &queue.items {
        *queued.entry(item.owner_org_id).or_insert(0) += 1;
    }
    for (&org_id, org) in orgs {
        let Some(seat_stances) = seat_stances_by_org.get(&org_id) else { continue };
        let budget = compute_monthly_surplus_budget(org);
        if budget <= 1.0 { continue; }
        let proposer = seat_stances
            .get(usize::from(org.governance.proposer_seat_index))
            .copied()
            .unwrap_or([0.0; 6]);
        let mut st = OrgAllocState {
            org, seat_stances, proposer, budget, cash_avail: org.ledger.cash_balance.max(0.0),
        };
        allocate_construction(&mut st, ctx, queue, &mut queued, &mut outputs, summary);
        allocate_fleet_upgrade(&mut st, ctx, &mut outputs, summary);
        allocate_welfare(&mut st, ctx, &mut outputs, summary);
    }
    outputs
}

fn compute_monthly_surplus_budget(org: &Organisation) -> f64 {
    let cash = org.ledger.cash_balance;
    if !cash.is_finite() || cash <= 0.0 { return 0.0; }
    let reserve_frac = (0.20
        + 0.55 * f64::from(org.target_buffer_ratio)
        + 0.20 * f64::from(org.priorities.financial_reserves_ma))
    .clamp(0.15, 0.85);
    let reserve_target = (cash * reserve_frac).max(org.ledger.debt_balance.max(0.0) * 0.25);
    (cash - reserve_target).max(0.0) * 0.20
}

fn allocate_construction(
    st: &mut OrgAllocState<'_>, ctx: &AllocationContext<'_>, queue: &mut ConstructionQueue,
    queued: &mut BTreeMap<OrganisationId, usize>, outputs: &mut AllocationOutputs, summary: &mut GovernanceStepSummary,
) {
    if queued.get(&st.org.id).copied().unwrap_or(0) >= ctx.cfg.max_queued_builds_per_org
        || ctx.cfg.candidate_presets.is_empty() { return; }
    let Some((target, permit, host)) = select_permitted_build_node(st.org, ctx) else { return };
    let Some((arch, preset_id, req_cap)) = select_build_archetype(st.org, target, ctx.cfg) else { return };
    let base_cost = req_cap.max(1.0) * BUILD_CREDITS_PER_CAP;
    let (surcharge, host_id) = permit_surcharge(base_cost, permit, host, st.org.id);
    let total_cost = base_cost + surcharge;
    let p = st.org.priorities;
    let cap_frac = (p.industry_expansion + p.utilities_infra + p.science_compute + p.military_security).clamp(0.25, 0.85);
    if total_cost > st.budget * f64::from(cap_frac) || total_cost > st.cash_avail
        || !vote_proposal(st, GovernanceProposalKind::CapitalAllocation, archetype_stance(arch), summary) { return; }
    summary.builds_queued = summary.builds_queued.saturating_add(1);
    st.cash_avail = (st.cash_avail - total_cost).max(0.0);
    *outputs.org_cash.entry(st.org.id).or_insert(0.0) -= total_cost;
    if let Some(h) = host_id && surcharge > 0.0 { *outputs.org_cash.entry(h).or_insert(0.0) += surcharge; }
    *queued.entry(st.org.id).or_insert(0) += 1;
    queue.items.push(ConstructionQueueItem {
        target_node: target.node_id, archetype: arch, preset_id,
        owner_org_id: st.org.id, progress_build_cap: 0.0, required_build_cap: req_cap.max(1.0),
    });
}

fn allocate_fleet_upgrade(
    st: &mut OrgAllocState<'_>, ctx: &AllocationContext<'_>, outputs: &mut AllocationOutputs, summary: &mut GovernanceStepSummary,
) {
    let Some(pool) = ctx.org_fleets.get(&st.org.id).and_then(|fs| {
        fs.iter().copied().min_by(|a, b| {
            let ra = a.available_kt_km_day / a.capacity_kt_km_day.max(1.0);
            let rb = b.available_kt_km_day / b.capacity_kt_km_day.max(1.0);
            ra.total_cmp(&rb).then_with(|| a.fleet_id.cmp(&b.fleet_id))
        })
    }) else { return };
    let spend = (st.budget * f64::from(st.org.priorities.logistics_fleets)).min(st.cash_avail * 0.25);
    let delta_cap = (spend / 100.0).min(pool.capacity_kt_km_day.max(1_000.0) * 0.05);
    if spend < MIN_FLEET_UPGRADE_CREDITS || delta_cap <= 0.0
        || !vote_proposal(st, GovernanceProposalKind::FleetExpansion, [0.35, 0.0, -0.65, 0.20, -0.10, -0.10], summary) { return; }
    summary.fleet_upgrades = summary.fleet_upgrades.saturating_add(1);
    st.cash_avail = (st.cash_avail - spend).max(0.0);
    *outputs.org_cash.entry(st.org.id).or_insert(0.0) -= spend;
    *outputs.fleet_cap.entry(pool.entity).or_insert(0.0) += delta_cap;
}

fn allocate_welfare(
    st: &mut OrgAllocState<'_>, ctx: &AllocationContext<'_>, outputs: &mut AllocationOutputs, summary: &mut GovernanceStepSummary,
) {
    let Some(node_ids) = ctx.sovereign_nodes.get(&st.org.id) else { return };
    let total_pop: u64 = node_ids.iter().filter_map(|nid| ctx.nodes_by_id.get(nid)).map(|n| n.population).sum();
    let welfare = (st.budget * f64::from(st.org.priorities.social_welfare_civic)).min(st.cash_avail);
    if total_pop == 0 || welfare < 1.0
        || !vote_proposal(st, GovernanceProposalKind::WelfareTransfer, [-0.60, -0.25, 0.10, -0.05, -0.15, 0.65], summary) { return; }
    st.cash_avail = (st.cash_avail - welfare).max(0.0);
    *outputs.org_cash.entry(st.org.id).or_insert(0.0) -= welfare;
    summary.welfare_credits_disbursed += welfare;
    let inv_pop = 1.0 / (total_pop as f64);
    for nid in node_ids {
        if let Some(node) = ctx.nodes_by_id.get(nid) && node.population > 0 {
            let buckets = split_progressive_welfare(welfare * (node.population as f64) * inv_pop, node.wealth_marginal);
            let entry = outputs.node_welfare.entry(node.entity).or_insert([0.0; 5]);
            for (dst, src) in entry.iter_mut().zip(buckets) { *dst += src; }
        }
    }
}

fn vote_proposal(st: &OrgAllocState<'_>, kind: GovernanceProposalKind, ch: [f32; 6], summary: &mut GovernanceStepSummary) -> bool {
    let stance = normalize_stance(std::array::from_fn(|i| 0.55 * st.proposer[i] + 0.45 * ch[i]));
    let proposal = GovernanceProposal { org_id: st.org.id, kind, stance_vector: stance };
    summary.proposals_evaluated = summary.proposals_evaluated.saturating_add(1);
    let passed = evaluate_coalition_vote(st.org, st.seat_stances, &proposal).passed;
    if passed { summary.proposals_passed = summary.proposals_passed.saturating_add(1); }
    passed
}

fn select_permitted_build_node(org: &Organisation, ctx: &AllocationContext<'_>) -> Option<(AllocationNodeInfo, OperatingPermit, Option<OrganisationId>)> {
    let mut cands = Vec::new();
    if let Some(sov) = ctx.sovereign_nodes.get(&org.id) { cands.extend_from_slice(sov); }
    if let Some(owned) = ctx.org_asset_nodes.get(&org.id) { cands.extend_from_slice(owned); }
    if cands.is_empty() && let Some(home) = org.home_nation_id && let Some(hn) = ctx.sovereign_nodes.get(&home) {
        cands.extend_from_slice(hn);
    }
    cands.sort_unstable();
    cands.dedup();
    let mut best_tight: Option<(f32, AllocationNodeInfo, OperatingPermit, Option<OrganisationId>)> = None;
    let mut best_ok: Option<(AllocationNodeInfo, OperatingPermit, Option<OrganisationId>)> = None;
    for nid in cands {
        let Some(&info) = ctx.nodes_by_id.get(&nid) else { continue };
        let (permit, host) = match info.sovereign_org_id {
            Some(h) if h != org.id => (ctx.permits.permit_for(h, org.id), Some(h)),
            other => (OperatingPermit::Open, other),
        };
        if permit == OperatingPermit::Banned { continue; }
        let ratio = headroom_ratio(info.power_gen_gw, info.power_load_gw);
        if ratio < ctx.cfg.min_power_headroom_ratio {
            if best_tight.as_ref().is_none_or(|(r, b, _, _)| ratio.total_cmp(r).then_with(|| nid.cmp(&b.node_id)) == Ordering::Less) {
                best_tight = Some((ratio, info, permit, host));
            }
        } else if best_ok.as_ref().is_none_or(|(b, _, _)| b.population.cmp(&info.population).then_with(|| nid.cmp(&b.node_id)) == Ordering::Less) {
            best_ok = Some((info, permit, host));
        }
    }
    best_tight.map(|(_, i, p, h)| (i, p, h)).or(best_ok)
}

fn select_build_archetype(org: &Organisation, node: AllocationNodeInfo, cfg: &GovernanceSolverConfig) -> Option<(ClassAArchetype, AssetPresetId, f64)> {
    if headroom_ratio(node.power_gen_gw, node.power_load_gw) < cfg.min_power_headroom_ratio {
        return first_preset(cfg, &[ClassAArchetype::PowerPlant, ClassAArchetype::EnergyStorage]);
    }
    if headroom_ratio(node.compute_cap, node.compute_load) < cfg.min_power_headroom_ratio {
        return first_preset(cfg, &[ClassAArchetype::ComputeNode, ClassAArchetype::PowerPlant, ClassAArchetype::EnergyStorage]);
    }
    let p = org.priorities;
    let mut ranked = [
        (0usize, p.industry_expansion), (1, p.utilities_infra), (2, p.logistics_fleets), (3, p.social_welfare_civic),
        (4, p.science_compute), (5, p.military_security), (6, p.financial_reserves_ma), (7, p.diplomacy_subsidies),
    ];
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    ranked.into_iter().find_map(|(ch, _)| first_preset(cfg, channel_archetypes(ch)))
}

const fn channel_archetypes(ch: usize) -> &'static [ClassAArchetype] {
    match ch {
        0 => &[ClassAArchetype::Manufacturer, ClassAArchetype::Processor, ClassAArchetype::Extractor, ClassAArchetype::AgriProducer, ClassAArchetype::Construction, ClassAArchetype::HeavyYard],
        1 => &[ClassAArchetype::PowerPlant, ClassAArchetype::EnergyStorage, ClassAArchetype::CommsHub],
        2 => &[ClassAArchetype::TransportHub, ClassAArchetype::Warehouse],
        3 => &[ClassAArchetype::Housing, ClassAArchetype::Hospital, ClassAArchetype::School, ClassAArchetype::CivicAdmin],
        4 => &[ClassAArchetype::ComputeNode, ClassAArchetype::ResearchLab],
        5 => &[ClassAArchetype::MilitaryBase],
        6 => &[ClassAArchetype::FinancialHub, ClassAArchetype::RetailHub],
        _ => &[ClassAArchetype::MediaHub, ClassAArchetype::CivicAdmin],
    }
}

fn first_preset(cfg: &GovernanceSolverConfig, list: &[ClassAArchetype]) -> Option<(ClassAArchetype, AssetPresetId, f64)> {
    list.iter().find_map(|&a| cfg.candidate_presets.get(&a).map(|&(pid, cap)| (a, pid, cap)))
}

fn permit_surcharge(base: f64, permit: OperatingPermit, host: Option<OrganisationId>, org_id: OrganisationId) -> (f64, Option<OrganisationId>) {
    match (permit, host) {
        (OperatingPermit::TaxedRestricted { surcharge_rate }, Some(h)) if h != org_id => {
            (base * if surcharge_rate.is_finite() { f64::from(surcharge_rate.max(0.0)) } else { 0.0 }, Some(h))
        }
        _ => (0.0, None),
    }
}

fn headroom_ratio(supply: f32, load: f32) -> f32 {
    if load > 1.0e-6 { supply / load } else { f32::INFINITY }
}

fn split_progressive_welfare(node_share: f64, wealth: [u64; 5]) -> [f64; 5] {
    let mut w: [f64; 5] = std::array::from_fn(|b| (wealth[b] as f64) * PROGRESSIVE_WEALTH_WEIGHTS[b]);
    let mut sum: f64 = w.iter().sum();
    if sum <= 0.0 { w = PROGRESSIVE_WEALTH_WEIGHTS; sum = 1.0; }
    std::array::from_fn(|b| node_share * (w[b] / sum))
}

const fn archetype_stance(arch: ClassAArchetype) -> [f32; 6] {
    match arch {
        ClassAArchetype::PowerPlant | ClassAArchetype::EnergyStorage | ClassAArchetype::CommsHub => [0.0, 0.10, 0.05, 0.35, 0.0, 0.50],
        ClassAArchetype::ComputeNode | ClassAArchetype::ResearchLab => [0.15, 0.0, -0.20, 0.85, 0.0, 0.15],
        ClassAArchetype::Housing | ClassAArchetype::Hospital | ClassAArchetype::School | ClassAArchetype::CivicAdmin | ClassAArchetype::MediaHub => [-0.55, -0.25, 0.10, 0.0, -0.15, 0.65],
        ClassAArchetype::MilitaryBase => [-0.10, 0.40, 0.35, 0.15, 0.80, 0.0],
        ClassAArchetype::TransportHub | ClassAArchetype::Warehouse => [0.35, 0.0, -0.60, 0.20, -0.10, -0.10],
        _ => [0.60, 0.05, -0.25, 0.30, -0.10, -0.35],
    }
}
