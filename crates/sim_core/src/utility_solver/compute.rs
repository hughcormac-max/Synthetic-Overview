//! Pass 2: Zero-storage 3-layer compute network solver enforcing strict
//! `AirGapped(k)` isolation, `PrivateOrg(org)` gateway-only failover, and
//! Splinternet `PublicWeb` firewall partitioning.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::types::{AstroNodeId, OrganisationId, SimError};
use crate::utility::{
    CommsCorridorEdge, CommsLayer, ComputeNetworkTelemetry, UtilitySolverConfig,
};
use crate::utility_solver::compute_match::{
    CompPools, NodeEntries, finalize_compute_telemetry, match_cross_node, match_same_node,
    solve_public_web,
};
use crate::utility_solver::types::{NodeWork, UtilitySolverScratch};

pub(super) fn solve_compute_pass(
    body_ids: &[AstroNodeId],
    config: &UtilitySolverConfig,
    comms_corridors: &[CommsCorridorEdge],
    scratch: &mut UtilitySolverScratch,
) -> Result<ComputeNetworkTelemetry, SimError> {
    init_local_compute(scratch);
    for &body_id in body_ids {
        solve_body_compute(body_id, config, comms_corridors, scratch);
    }
    finalize_compute_telemetry(scratch)
}

fn init_local_compute(scratch: &mut UtilitySolverScratch) {
    for sw in &mut scratch.stacks {
        let scale = f64::from(sw.count) * sw.health;
        let avail = sw.local_compute_gen.max(0.0) * scale * sw.power_fulfillment.clamp(0.0, 1.0);
        let demand = sw.local_compute_load.max(0.0) * scale;
        let self_served = demand.min(avail);
        sw.avail_compute_gen = avail;
        sw.compute_demand = demand;
        sw.compute_deficit = (demand - self_served).max(0.0);
        sw.export_surplus = if sw.exportable_compute { (avail - self_served).max(0.0) } else { 0.0 };
        sw.compute_used = self_served;

        if sw.is_network_gateway
            && sw.count > 0
            && sw.health > 0.0
            && sw.power_fulfillment > 0.0
            && !matches!(sw.comms_layer, CommsLayer::AirGapped(_))
            && let Some(node) = scratch.body_nodes.get_mut(&sw.body_id).and_then(|v| v.get_mut(sw.node_idx))
        {
            node.set_gateway(true);
        }
    }
}

fn solve_body_compute(
    body_id: AstroNodeId,
    config: &UtilitySolverConfig,
    comms_corridors: &[CommsCorridorEdge],
    scratch: &mut UtilitySolverScratch,
) {
    let n = scratch.body_nodes.get(&body_id).map_or(0, Vec::len);
    if n == 0 {
        return;
    }
    let mut airgap_groups: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    let mut private_groups: BTreeMap<OrganisationId, Vec<usize>> = BTreeMap::new();
    let mut public_stacks: Vec<usize> = Vec::new();
    for (s_idx, sw) in scratch.stacks.iter().enumerate() {
        if sw.body_id != body_id || sw.node_idx >= n {
            continue;
        }
        match sw.comms_layer {
            CommsLayer::AirGapped(k) => airgap_groups.entry(k).or_default().push(s_idx),
            CommsLayer::PrivateOrg(org) => private_groups.entry(org).or_default().push(s_idx),
            CommsLayer::PublicWeb => public_stacks.push(s_idx),
        }
    }

    for (enclave_id, group) in &airgap_groups {
        solve_airgapped_enclave(body_id, n, *enclave_id, group, comms_corridors, scratch);
    }
    let (pub_roots, pub_edge_cap) =
        build_public_web_map(body_id, n, comms_corridors, &config.public_web_firewalls, scratch);
    let mut failover_demands: NodeEntries = Vec::new();
    for (org, group) in &private_groups {
        solve_private_org(
            body_id, n, *org, group, comms_corridors, &pub_roots, &pub_edge_cap,
            scratch, &mut failover_demands,
        );
    }
    solve_public_web(config, &public_stacks, &failover_demands, &pub_roots, &pub_edge_cap, scratch);
}

fn solve_airgapped_enclave(
    body_id: AstroNodeId,
    n: usize,
    enclave_id: u32,
    group: &[usize],
    comms_corridors: &[CommsCorridorEdge],
    scratch: &mut UtilitySolverScratch,
) {
    scratch.dsu.ensure_len(n);
    scratch.dsu.reset_touched();
    let mut edge_cap: HashMap<usize, f64> = HashMap::new();
    for edge in comms_corridors {
        if !edge.operational || edge.capacity_compute <= 0.0 || edge.layer != CommsLayer::AirGapped(enclave_id) {
            continue;
        }
        if edge.node_a.body_id == body_id && edge.node_b.body_id == body_id {
            let (a, b) = (edge.node_a.node_index as usize, edge.node_b.node_index as usize);
            if a < n && b < n {
                scratch.dsu.union(a as u32, b as u32);
                *edge_cap.entry(a).or_insert(0.0) += edge.capacity_compute;
                *edge_cap.entry(b).or_insert(0.0) += edge.capacity_compute;
            }
        }
    }
    let comps = group_pools_by_dsu(group, scratch);
    let (mut rem_exp, mut rem_imp) = (edge_cap.clone(), edge_cap);
    for (dem, sup) in comps.values() {
        match_same_node(dem, sup, &mut scratch.stacks);
        match_cross_node(dem, sup, &mut rem_exp, &mut rem_imp, &mut scratch.stacks);
    }
    scratch.dsu.reset_touched();
}

fn group_pools_by_dsu(group: &[usize], scratch: &mut UtilitySolverScratch) -> CompPools {
    let mut comps: CompPools = BTreeMap::new();
    for &s_idx in group {
        let node = scratch.stacks[s_idx].node_idx;
        let entry = comps.entry(scratch.dsu.find(node as u32)).or_default();
        if scratch.stacks[s_idx].compute_deficit > 1.0e-12 {
            entry.0.push((s_idx, node));
        }
        if scratch.stacks[s_idx].export_surplus > 1.0e-12 {
            entry.1.push((s_idx, node));
        }
    }
    comps
}

fn build_public_web_map(
    body_id: AstroNodeId,
    n: usize,
    comms_corridors: &[CommsCorridorEdge],
    firewalls: &HashSet<OrganisationId>,
    scratch: &mut UtilitySolverScratch,
) -> (HashMap<usize, u32>, HashMap<usize, f64>) {
    scratch.dsu.ensure_len(n);
    scratch.dsu.reset_touched();
    let mut edge_cap: HashMap<usize, f64> = HashMap::new();
    let mut active_nodes: Vec<usize> = Vec::new();
    let nodes = &scratch.body_nodes[&body_id];

    for edge in comms_corridors {
        if !edge.operational || edge.capacity_compute <= 0.0 || edge.layer != CommsLayer::PublicWeb {
            continue;
        }
        if edge.node_a.body_id == body_id && edge.node_b.body_id == body_id {
            let (a, b) = (edge.node_a.node_index as usize, edge.node_b.node_index as usize);
            if a < n && b < n && is_public_edge_allowed(nodes, a, b, firewalls) {
                scratch.dsu.union(a as u32, b as u32);
                *edge_cap.entry(a).or_insert(0.0) += edge.capacity_compute;
                *edge_cap.entry(b).or_insert(0.0) += edge.capacity_compute;
                active_nodes.extend([a, b]);
            }
        }
    }
    for sw in &scratch.stacks {
        if sw.body_id == body_id && sw.node_idx < n {
            active_nodes.push(sw.node_idx);
        }
    }

    let mut pub_roots = HashMap::with_capacity(active_nodes.len());
    for node in active_nodes {
        pub_roots.insert(node, scratch.dsu.find(node as u32));
    }
    scratch.dsu.reset_touched();
    (pub_roots, edge_cap)
}

fn is_public_edge_allowed(
    nodes: &[NodeWork],
    a: usize,
    b: usize,
    firewalls: &HashSet<OrganisationId>,
) -> bool {
    let (sa, sb) = (nodes[a].sovereign, nodes[b].sovereign);
    sa == sb || !(sa.is_some_and(|o| firewalls.contains(&o)) || sb.is_some_and(|o| firewalls.contains(&o)))
}

#[allow(clippy::too_many_arguments)]
fn solve_private_org(
    body_id: AstroNodeId,
    n: usize,
    org: OrganisationId,
    group: &[usize],
    comms_corridors: &[CommsCorridorEdge],
    pub_roots: &HashMap<usize, u32>,
    pub_edge_cap: &HashMap<usize, f64>,
    scratch: &mut UtilitySolverScratch,
    failover_demands: &mut NodeEntries,
) {
    let (edge_cap, comp_gw) = union_private_topology(
        body_id, n, org, group, comms_corridors, pub_roots, pub_edge_cap, scratch,
    );
    let comps = group_pools_by_dsu(group, scratch);
    let (mut rem_exp, mut rem_imp) = (edge_cap.clone(), edge_cap);
    for (root, (dem, sup)) in &comps {
        match_same_node(dem, sup, &mut scratch.stacks);
        match_cross_node(dem, sup, &mut rem_exp, &mut rem_imp, &mut scratch.stacks);
        if let Some(&fallback_gw) = comp_gw.get(root) {
            let nodes = &scratch.body_nodes[&body_id];
            for &(s_idx, node) in dem {
                if scratch.stacks[s_idx].compute_deficit > 1.0e-12 {
                    let eff = if nodes[node].has_gateway() { node } else { fallback_gw };
                    failover_demands.push((s_idx, eff));
                }
            }
        }
    }
    scratch.dsu.reset_touched();
}

#[allow(clippy::too_many_arguments)]
fn union_private_topology(
    body_id: AstroNodeId,
    n: usize,
    org: OrganisationId,
    group: &[usize],
    comms_corridors: &[CommsCorridorEdge],
    pub_roots: &HashMap<usize, u32>,
    pub_edge_cap: &HashMap<usize, f64>,
    scratch: &mut UtilitySolverScratch,
) -> (HashMap<usize, f64>, HashMap<u32, usize>) {
    scratch.dsu.ensure_len(n);
    scratch.dsu.reset_touched();
    let mut edge_cap: HashMap<usize, f64> = HashMap::new();
    let mut touched: Vec<usize> = group.iter().map(|&i| scratch.stacks[i].node_idx).collect();
    for edge in comms_corridors {
        if !edge.operational || edge.capacity_compute <= 0.0 || edge.layer != CommsLayer::PrivateOrg(org) {
            continue;
        }
        if edge.node_a.body_id == body_id && edge.node_b.body_id == body_id {
            let (a, b) = (edge.node_a.node_index as usize, edge.node_b.node_index as usize);
            if a < n && b < n {
                scratch.dsu.union(a as u32, b as u32);
                *edge_cap.entry(a).or_insert(0.0) += edge.capacity_compute;
                *edge_cap.entry(b).or_insert(0.0) += edge.capacity_compute;
                touched.extend([a, b]);
            }
        }
    }
    touched.sort_unstable();
    touched.dedup();
    let nodes = &scratch.body_nodes[&body_id];
    let mut gw_by_pub: HashMap<u32, usize> = HashMap::new();
    for &node in &touched {
        if nodes[node].has_gateway()
            && let Some(&pr) = pub_roots.get(&node)
        {
            if let Some(&prev) = gw_by_pub.get(&pr) {
                scratch.dsu.union(prev as u32, node as u32);
            } else {
                gw_by_pub.insert(pr, node);
            }
            if let Some(&pcap) = pub_edge_cap.get(&node) {
                *edge_cap.entry(node).or_insert(0.0) += pcap;
            }
        }
    }
    let mut comp_gw: HashMap<u32, usize> = HashMap::new();
    for &node in &touched {
        if nodes[node].has_gateway() {
            let r = scratch.dsu.find(node as u32);
            comp_gw.entry(r).and_modify(|g| *g = (*g).min(node)).or_insert(node);
        }
    }
    (edge_cap, comp_gw)
}
