//! Pure iterator-based ECS extractors backing `telemetry_detail` on-demand reads.

use std::collections::HashMap;
use std::hash::BuildHasher;

use sim_core::{
    ActorId, AgentId, AssetStack, ClassAArchetype, CohortGrid, HouseholdCashPools,
    NationOrgRollups, NodeEconomy, NodeInfrastructure, NodeSociety, OperatingPermitTable,
    Organisation, OrganisationId, ScalarFleetPool, StockpileGrid, SubOrgDivergenceState,
    SurfaceNodeId,
};

use crate::telemetry_detail::{
    AssetStackSummaryRow, CohortGridSnapshot, EquityHolderRow, MatrixTarget, NodeEconomyDetail,
    OrgDetail, OrgEconomySummary, PermitSummaryRow,
};

/// Extracts one `CohortGridSnapshot` on demand; prefers `NationOrgRollups.by_org` (O(1)) for orgs.
pub fn read_cohort_grid_from_world<'a, S: BuildHasher>(
    target: MatrixTarget,
    nodes: impl Iterator<Item = (SurfaceNodeId, &'a NodeSociety)>,
    org_names: &HashMap<OrganisationId, &str, S>,
    rollups: Option<&NationOrgRollups>,
) -> Option<CohortGridSnapshot> {
    match target {
        MatrixTarget::SurfaceNode(node_id) => {
            for (id, soc) in nodes {
                if id == node_id {
                    let label = format!("NODE #{}", node_id.node_index);
                    return Some(CohortGridSnapshot::from_grid(target, label, &soc.cohort));
                }
            }
            None
        }
        MatrixTarget::Organisation(org_id) => {
            let label = resolve_org_name(org_names, org_id);
            if let Some(grid) = rollups.and_then(|r| r.by_org.get(&org_id)) {
                return Some(CohortGridSnapshot::from_grid(target, label, grid));
            }
            let mut merged = CohortGrid::boxed_zero();
            let mut matched = false;
            for (_, soc) in nodes {
                if soc.sovereign_org_id == Some(org_id) && soc.cohort.total_headcount() > 0 {
                    merged.add_assign_exact(&soc.cohort);
                    matched = true;
                }
            }
            matched.then(|| CohortGridSnapshot::from_grid(target, label, &merged))
        }
    }
}

/// Extracts full economic, stockpile, infrastructure, and asset detail for one `SurfaceNode`.
pub fn read_node_economy_from_world<'a, S: BuildHasher>(
    node_id: SurfaceNodeId,
    mut nodes: impl Iterator<
        Item = (
            SurfaceNodeId,
            &'a NodeEconomy,
            Option<&'a NodeSociety>,
            Option<&'a NodeInfrastructure>,
        ),
    >,
    stacks: impl Iterator<Item = &'a AssetStack>,
    org_names: &HashMap<OrganisationId, &str, S>,
) -> Option<NodeEconomyDetail> {
    let (_, econ, soc, infra) = nodes.find(|(id, _, _, _)| *id == node_id)?;
    let mut assets: Vec<AssetStackSummaryRow> = stacks
        .filter(|s| s.key.node_id == node_id)
        .map(|s| AssetStackSummaryRow {
            id: s.id,
            archetype: s.key.archetype,
            preset_id: s.key.preset_id,
            owner_org_id: s.key.owner_org_id,
            owner_org_name: resolve_org_name(org_names, s.key.owner_org_id),
            comms_layer: s.key.comms_layer,
            count: s.count,
            utilization: s.utilization,
            avg_condition_health: s.avg_condition_health,
            power_fulfillment: s.power_fulfillment,
            compute_fulfillment: s.compute_fulfillment,
        })
        .collect();
    assets.sort_unstable_by_key(|a| a.id.0);
    Some(NodeEconomyDetail {
        node_id,
        sovereign_org_id: soc.and_then(|s| s.sovereign_org_id),
        local_grp: econ.local_grp,
        local_logistics_throughput: econ.local_logistics_throughput,
        life_support_fulfillment: econ.life_support_fulfillment,
        consumer_fulfillment: econ.consumer_fulfillment,
        stockpiles: econ.stockpiles.clone(),
        household_cash: econ.household_cash,
        infra: infra.copied().unwrap_or_default(),
        assets,
    })
}

/// Aggregates economic, stockpile, household cash, and asset counts for one `Organisation`.
pub fn read_org_economy_from_world<'a, S: BuildHasher>(
    org_id: OrganisationId,
    nodes: impl Iterator<Item = (&'a NodeEconomy, Option<&'a NodeSociety>)>,
    stacks: impl Iterator<Item = &'a AssetStack>,
    org_names: &HashMap<OrganisationId, &str, S>,
) -> Option<OrgEconomySummary> {
    let org_name = (*org_names.get(&org_id)?).to_owned();
    let (mut owned_node_count, mut total_local_grp) = (0_u32, 0.0_f64);
    let mut total_stockpiles = StockpileGrid::boxed_default();
    let mut total_cash = [0.0_f64; 5];

    for (econ, soc) in nodes {
        if soc.and_then(|s| s.sovereign_org_id) != Some(org_id) {
            continue;
        }
        owned_node_count = owned_node_count.saturating_add(1);
        total_local_grp += econ.local_grp;
        for (dst, src) in total_cash.iter_mut().zip(econ.household_cash.by_wealth_bucket.iter()) {
            *dst += *src;
        }
        accumulate_stockpiles(&mut total_stockpiles, &econ.stockpiles);
    }
    if owned_node_count > 0 {
        normalize_stockpile_potentials(&mut total_stockpiles, owned_node_count);
    }
    Some(OrgEconomySummary {
        org_id,
        org_name,
        owned_node_count,
        total_local_grp,
        total_stockpiles,
        total_household_cash: HouseholdCashPools { by_wealth_bucket: total_cash },
        asset_counts_by_archetype: aggregate_org_assets(org_id, stacks),
    })
}

/// Extracts extended hierarchy, divergence, equity, permit, and footprint detail for one org.
#[allow(clippy::too_many_arguments)]
pub fn read_org_detail_from_world<'a, S1: BuildHasher, S2: BuildHasher>(
    org_id: OrganisationId,
    orgs: &[&'a Organisation],
    org_names: &HashMap<OrganisationId, &str, S1>,
    agent_names: &HashMap<AgentId, &str, S2>,
    divergence: Option<&SubOrgDivergenceState>,
    permits: Option<&OperatingPermitTable>,
    owned_node_count: u32,
    stacks: impl Iterator<Item = &'a AssetStack>,
    fleets: impl Iterator<Item = &'a ScalarFleetPool>,
) -> Option<OrgDetail> {
    let org = orgs.iter().copied().find(|o| o.id == org_id)?;
    let parent_name = org.parent_org_id.map(|pid| resolve_org_name(org_names, pid));
    let mut child_org_ids: Vec<(OrganisationId, String)> = orgs
        .iter()
        .copied()
        .filter(|o| o.parent_org_id == Some(org_id))
        .map(|o| (o.id, o.name.clone()))
        .collect();
    child_org_ids.sort_unstable_by_key(|(id, _)| id.0);
    let equity_shares = org
        .equity_shares
        .iter()
        .map(|&(actor, share)| EquityHolderRow {
            actor,
            label: resolve_actor_label(actor, org_names, agent_names),
            share,
        })
        .collect();
    let permit_rows = collect_permit_rows(org_id, permits, org_names);
    let asset_stack_count = stacks.filter(|s| s.key.owner_org_id == org_id).count() as u32;
    let fleet_pool_count = fleets.filter(|f| f.owner_org_id == org_id).count() as u32;
    Some(OrgDetail {
        org_id,
        parent_org_id: org.parent_org_id,
        parent_name,
        child_org_ids,
        divergence: divergence.and_then(|d| d.by_org.get(&org_id).copied()),
        equity_shares,
        permits: permit_rows,
        owned_node_count,
        asset_stack_count,
        fleet_pool_count,
    })
}

fn accumulate_stockpiles(dst: &mut StockpileGrid, src: &StockpileGrid) {
    for (d_row, s_row) in dst.cells.iter_mut().zip(src.cells.iter()) {
        for (d, s) in d_row.iter_mut().zip(s_row.iter()) {
            d.current_kt += s.current_kt;
            d.max_cap_kt += s.max_cap_kt;
            d.target_buffer_kt += s.target_buffer_kt;
            d.incoming_in_transit_kt += s.incoming_in_transit_kt;
            d.potential_spot += s.potential_spot;
            d.potential_pipeline += s.potential_pipeline;
        }
    }
}

fn normalize_stockpile_potentials(grid: &mut StockpileGrid, count: u32) {
    let inv = 1.0 / f64::from(count);
    for row in &mut grid.cells {
        for cell in row {
            cell.potential_spot *= inv;
            cell.potential_pipeline *= inv;
        }
    }
}

fn aggregate_org_assets<'a>(
    org_id: OrganisationId,
    stacks: impl Iterator<Item = &'a AssetStack>,
) -> Vec<(ClassAArchetype, u32, f32)> {
    let mut by_arch: HashMap<ClassAArchetype, (u32, f64)> = HashMap::new();
    for s in stacks {
        if s.key.owner_org_id == org_id {
            let entry = by_arch.entry(s.key.archetype).or_insert((0, 0.0));
            entry.0 = entry.0.saturating_add(s.count);
            entry.1 += f64::from(s.utilization) * f64::from(s.count);
        }
    }
    let mut out: Vec<(ClassAArchetype, u32, f32)> = by_arch
        .into_iter()
        .map(|(arch, (cnt, util_sum))| {
            let avg = if cnt == 0 { 0.0 } else { (util_sum / f64::from(cnt)) as f32 };
            (arch, cnt, avg)
        })
        .collect();
    out.sort_unstable_by_key(|(arch, _, _)| *arch as u16);
    out
}

fn collect_permit_rows<S: BuildHasher>(
    org_id: OrganisationId,
    permits: Option<&OperatingPermitTable>,
    org_names: &HashMap<OrganisationId, &str, S>,
) -> Vec<PermitSummaryRow> {
    let Some(table) = permits else { return Vec::new(); };
    table
        .permits
        .iter()
        .filter(|&(&(h, e), _)| h == org_id || e == org_id)
        .map(|(&(host, ext), &permit)| {
            let is_host = host == org_id;
            let counterpart_org_id = if is_host { ext } else { host };
            PermitSummaryRow {
                counterpart_org_id,
                counterpart_name: resolve_org_name(org_names, counterpart_org_id),
                is_host,
                permit,
            }
        })
        .collect()
}

fn resolve_actor_label<S1: BuildHasher, S2: BuildHasher>(
    actor: ActorId,
    org_names: &HashMap<OrganisationId, &str, S1>,
    agent_names: &HashMap<AgentId, &str, S2>,
) -> String {
    match actor {
        ActorId::Organisation(oid) => resolve_org_name(org_names, oid),
        ActorId::Agent(aid) => agent_names
            .get(&aid)
            .map_or_else(|| format!("AGENT #{}", aid.0), |n| (*n).to_owned()),
    }
}

fn resolve_org_name<S: BuildHasher>(
    org_names: &HashMap<OrganisationId, &str, S>,
    id: OrganisationId,
) -> String {
    org_names.get(&id).map_or_else(|| format!("ORG #{}", id.0), |n| (*n).to_owned())
}
