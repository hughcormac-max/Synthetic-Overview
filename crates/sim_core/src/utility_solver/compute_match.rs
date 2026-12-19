//! Deterministic proportional same-node / cross-node compute matching,
//! `PublicWeb` Provider-Directed Failover, and zero-storage telemetry finalization.

use std::collections::{BTreeMap, HashMap};

use crate::assets::ClassAArchetype;
use crate::types::{OrganisationId, SimError};
use crate::utility::{CommsLayer, ComputeNetworkTelemetry, UtilitySolverConfig};
use crate::utility_solver::types::{StackWork, UtilitySolverScratch};

const COMPUTE_OVERUSE_TOL: f64 = 1.0e-9;

pub(super) type NodeEntries = Vec<(usize, usize)>;
pub(super) type CompPools = BTreeMap<u32, (NodeEntries, NodeEntries)>;

/// Matches demanders `(stack_idx, eff_node)` against suppliers `(stack_idx, eff_node)`
/// strictly on the same effective node (zero corridor bandwidth consumed).
pub(super) fn match_same_node(
    demanders: &[(usize, usize)],
    suppliers: &[(usize, usize)],
    stacks: &mut [StackWork],
) {
    if demanders.is_empty() || suppliers.is_empty() {
        return;
    }
    let mut node_dem: HashMap<usize, f64> = HashMap::new();
    for &(s_idx, node) in demanders {
        if stacks[s_idx].compute_deficit > 1.0e-12 {
            *node_dem.entry(node).or_insert(0.0) += stacks[s_idx].compute_deficit;
        }
    }
    let mut node_sup: HashMap<usize, f64> = HashMap::new();
    for &(s_idx, node) in suppliers {
        if node_dem.contains_key(&node) && stacks[s_idx].export_surplus > 1.0e-12 {
            *node_sup.entry(node).or_insert(0.0) += stacks[s_idx].export_surplus;
        }
    }
    if node_sup.is_empty() {
        return;
    }

    for &(s_idx, node) in demanders {
        if let (Some(&dem), Some(&sup)) = (node_dem.get(&node), node_sup.get(&node))
            && dem > 0.0
            && sup > 0.0
        {
            let ratio = (dem.min(sup) / dem).min(1.0);
            let sw = &mut stacks[s_idx];
            sw.compute_deficit = (sw.compute_deficit * (1.0 - ratio)).max(0.0);
        }
    }
    for &(s_idx, node) in suppliers {
        if let (Some(&dem), Some(&sup)) = (node_dem.get(&node), node_sup.get(&node))
            && dem > 0.0
            && sup > 0.0
        {
            let ratio = (dem.min(sup) / sup).min(1.0);
            let sw = &mut stacks[s_idx];
            let used = sw.export_surplus * ratio;
            sw.export_surplus = (sw.export_surplus - used).max(0.0);
            sw.compute_used += used;
        }
    }
}

/// Matches remaining demanders against suppliers across nodes within a connected
/// component, capping per-node exports and imports by remaining corridor bandwidth.
pub(super) fn match_cross_node(
    demanders: &[(usize, usize)],
    suppliers: &[(usize, usize)],
    rem_export_bw: &mut HashMap<usize, f64>,
    rem_import_bw: &mut HashMap<usize, f64>,
    stacks: &mut [StackWork],
) {
    if demanders.is_empty() || suppliers.is_empty() {
        return;
    }
    let (dem_raw, dem_eff, total_dem) = collect_capped_totals(demanders, rem_import_bw, stacks, true);
    let (sup_raw, sup_eff, total_sup) = collect_capped_totals(suppliers, rem_export_bw, stacks, false);
    let flow = total_dem.min(total_sup);
    if flow <= 1.0e-12 {
        return;
    }

    let (dem_scale, sup_scale) = (flow / total_dem, flow / total_sup);
    apply_cross_side(demanders, &dem_raw, &dem_eff, dem_scale, rem_import_bw, stacks, true);
    apply_cross_side(suppliers, &sup_raw, &sup_eff, sup_scale, rem_export_bw, stacks, false);
}

fn collect_capped_totals(
    entries: &[(usize, usize)],
    bw_map: &HashMap<usize, f64>,
    stacks: &[StackWork],
    is_demand: bool,
) -> (HashMap<usize, f64>, HashMap<usize, f64>, f64) {
    let mut raw: HashMap<usize, f64> = HashMap::new();
    for &(s_idx, node) in entries {
        let amt = if is_demand { stacks[s_idx].compute_deficit } else { stacks[s_idx].export_surplus };
        if amt > 1.0e-12 {
            *raw.entry(node).or_insert(0.0) += amt;
        }
    }
    let mut eff = HashMap::with_capacity(raw.len());
    let mut total = 0.0_f64;
    for (&node, &r) in &raw {
        let c = r.min(bw_map.get(&node).copied().unwrap_or(0.0).max(0.0));
        if c > 1.0e-12 {
            eff.insert(node, c);
            total += c;
        }
    }
    (raw, eff, total)
}

fn apply_cross_side(
    entries: &[(usize, usize)],
    raw_map: &HashMap<usize, f64>,
    eff_map: &HashMap<usize, f64>,
    scale: f64,
    bw_map: &mut HashMap<usize, f64>,
    stacks: &mut [StackWork],
    is_demand: bool,
) {
    for &(s_idx, node) in entries {
        if let (Some(&raw), Some(&eff)) = (raw_map.get(&node), eff_map.get(&node))
            && raw > 0.0
        {
            let ratio = ((eff * scale) / raw).min(1.0);
            let sw = &mut stacks[s_idx];
            if is_demand {
                sw.compute_deficit = (sw.compute_deficit * (1.0 - ratio)).max(0.0);
            } else {
                let used = sw.export_surplus * ratio;
                sw.export_surplus = (sw.export_surplus - used).max(0.0);
                sw.compute_used += used;
            }
        }
    }
    for (&node, &eff) in eff_map {
        if let Some(bw) = bw_map.get_mut(&node) {
            *bw = (*bw - eff * scale).max(0.0);
        }
    }
}

pub(super) fn solve_public_web(
    config: &UtilitySolverConfig,
    public_stacks: &[usize],
    failover_demands: &[(usize, usize)],
    pub_roots: &HashMap<usize, u32>,
    pub_edge_cap: &HashMap<usize, f64>,
    scratch: &mut UtilitySolverScratch,
) {
    let mut comps: CompPools = BTreeMap::new();
    for &s_idx in public_stacks {
        let node = scratch.stacks[s_idx].node_idx;
        let r = pub_roots.get(&node).copied().unwrap_or(node as u32);
        let entry = comps.entry(r).or_default();
        if scratch.stacks[s_idx].compute_deficit > 1.0e-12 {
            entry.0.push((s_idx, node));
        }
        if scratch.stacks[s_idx].export_surplus > 1.0e-12 {
            entry.1.push((s_idx, node));
        }
    }
    for &(s_idx, eff_node) in failover_demands {
        let r = pub_roots.get(&eff_node).copied().unwrap_or(eff_node as u32);
        comps.entry(r).or_default().0.push((s_idx, eff_node));
    }

    let (mut rem_exp, mut rem_imp) = (pub_edge_cap.clone(), pub_edge_cap.clone());
    for (dem, sup) in comps.values() {
        if !dem.is_empty() && !sup.is_empty() {
            resolve_provider_failover(config, dem, sup, &mut rem_exp, &mut rem_imp, scratch);
        }
    }
}

fn resolve_provider_failover(
    config: &UtilitySolverConfig,
    dem: &[(usize, usize)],
    sup: &[(usize, usize)],
    rem_exp: &mut HashMap<usize, f64>,
    rem_imp: &mut HashMap<usize, f64>,
    scratch: &mut UtilitySolverScratch,
) {
    let mut sup_by_org: BTreeMap<OrganisationId, NodeEntries> = BTreeMap::new();
    let mut dem_by_org: BTreeMap<OrganisationId, NodeEntries> = BTreeMap::new();
    for &(s_idx, node) in sup {
        sup_by_org.entry(scratch.stacks[s_idx].owner_org_id).or_default().push((s_idx, node));
    }
    for &(s_idx, node) in dem {
        dem_by_org.entry(scratch.stacks[s_idx].owner_org_id).or_default().push((s_idx, node));
    }

    // Stage 1: Owning Org -> Stage 2: Primary Contracted Provider -> Stage 3: Spot Failover.
    for (org, org_dem) in &dem_by_org {
        if let Some(org_sup) = sup_by_org.get(org) {
            match_same_node(org_dem, org_sup, &mut scratch.stacks);
            match_cross_node(org_dem, org_sup, rem_exp, rem_imp, &mut scratch.stacks);
        }
    }
    for (org, org_dem) in &dem_by_org {
        if let Some(prov) = config.provider_contracts.get(org)
            && let Some(prov_sup) = sup_by_org.get(prov)
        {
            match_same_node(org_dem, prov_sup, &mut scratch.stacks);
            match_cross_node(org_dem, prov_sup, rem_exp, rem_imp, &mut scratch.stacks);
        }
    }
    match_same_node(dem, sup, &mut scratch.stacks);
    match_cross_node(dem, sup, rem_exp, rem_imp, &mut scratch.stacks);
}

pub(super) fn finalize_compute_telemetry(
    scratch: &mut UtilitySolverScratch,
) -> Result<ComputeNetworkTelemetry, SimError> {
    let (mut avail_compute, mut used_compute) = (0.0_f64, 0.0_f64);
    for sw in &mut scratch.stacks {
        sw.compute_fulfillment = if sw.compute_demand > 0.0 {
            ((sw.compute_demand - sw.compute_deficit) / sw.compute_demand).clamp(0.0, 1.0)
        } else {
            1.0
        };
        if sw.archetype == ClassAArchetype::ComputeNode {
            let max_cap = sw.local_compute_gen.max(0.0) * f64::from(sw.count) * sw.health;
            sw.next_util = if max_cap > 0.0 { (sw.compute_used / max_cap).clamp(0.0, 1.0) } else { 0.0 };
        }
        avail_compute += sw.avail_compute_gen;
        used_compute += sw.compute_used;
        if let Some(node) = scratch.body_nodes.get_mut(&sw.body_id).and_then(|v| v.get_mut(sw.node_idx)) {
            node.compute_gen += sw.avail_compute_gen;
            node.compute_load += sw.compute_demand;
            node.compute_served += (sw.compute_demand - sw.compute_deficit).max(0.0);
            let l_idx = match sw.comms_layer {
                CommsLayer::PublicWeb => 0,
                CommsLayer::PrivateOrg(_) => 1,
                CommsLayer::AirGapped(_) => 2,
            };
            node.layer_weights[l_idx] += sw.compute_demand + sw.avail_compute_gen;
        }
    }

    let telem = ComputeNetworkTelemetry { avail_compute, used_compute, air_gap_violations: 0 };
    let overuse = telem.overuse();
    if !overuse.is_finite() || overuse > COMPUTE_OVERUSE_TOL {
        return Err(SimError::ConservationViolation {
            domain: "compute_network",
            residual: overuse,
            tolerance: COMPUTE_OVERUSE_TOL,
        });
    }
    Ok(telem)
}
