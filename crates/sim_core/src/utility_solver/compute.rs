//! Pass 2: Zero-storage 3-layer compute network orchestrator and single-pass
//! corridor scanner for `AirGapped`, `PrivateOrg`, and `PublicWeb` layers.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use crate::types::{AstroNodeId, OrganisationId, SimError};
use crate::utility::{
    CommsCorridorEdge, CommsLayer, ComputeNetworkTelemetry, UtilitySolverConfig,
};
use crate::utility_solver::compute_private::{
    EdgeSliceItem, solve_airgapped_enclave, solve_private_org,
};
use crate::utility_solver::compute_public::{finalize_compute_telemetry, solve_public_web};
use crate::utility_solver::scratch::UtilitySolverScratch;
use crate::utility_solver::types::{NodeWork, StackWork};

struct LayerBuckets {
    airgap_groups: BTreeMap<u32, Vec<usize>>,
    private_groups: BTreeMap<OrganisationId, Vec<usize>>,
    has_public_deficit: bool,
}

pub(super) fn solve_compute_pass(
    body_ids: &[AstroNodeId],
    config: &UtilitySolverConfig,
    comms_corridors: &[CommsCorridorEdge],
    scratch: &mut UtilitySolverScratch,
) -> Result<ComputeNetworkTelemetry, SimError> {
    for &body_id in body_ids {
        solve_body_compute(body_id, config, comms_corridors, scratch);
    }
    finalize_compute_telemetry(scratch)
}

fn solve_body_compute(
    body_id: AstroNodeId,
    config: &UtilitySolverConfig,
    comms_corridors: &[CommsCorridorEdge],
    scratch: &mut UtilitySolverScratch,
) {
    let body_stacks = scratch.body_stack_range(body_id);
    if body_stacks.is_empty() {
        return;
    }
    let n = scratch.body_nodes.get(&body_id).map_or(0, Vec::len);
    let buckets = init_and_bucket_body_stacks(body_id, n, body_stacks.clone(), scratch);
    if n == 0 {
        return;
    }

    let need_airgap =
        buckets.airgap_groups.values().any(|g| has_deficit_and_surplus(g, &scratch.stacks));
    let need_private = buckets.private_groups.values().any(|g| has_deficit(g, &scratch.stacks));
    let need_public_map = need_private || buckets.has_public_deficit;
    if !need_airgap && !need_public_map {
        return;
    }

    scratch.comp.ensure_len(n);
    let mut airgap_edges: HashMap<u32, Vec<EdgeSliceItem>> = HashMap::new();
    let mut private_edges: HashMap<OrganisationId, Vec<EdgeSliceItem>> = HashMap::new();
    scan_body_comms_corridors(
        body_id, n, body_stacks, comms_corridors, &config.public_web_firewalls,
        need_public_map, need_airgap, need_private, &buckets,
        &mut airgap_edges, &mut private_edges, scratch,
    );

    for (enclave_id, group) in &buckets.airgap_groups {
        if has_deficit_and_surplus(group, &scratch.stacks) {
            let edges = airgap_edges.get(enclave_id).map_or(&[][..], Vec::as_slice);
            solve_airgapped_enclave(n, group, edges, scratch);
        }
    }
    for (org, group) in &buckets.private_groups {
        if has_deficit(group, &scratch.stacks) {
            let edges = private_edges.get(org).map_or(&[][..], Vec::as_slice);
            solve_private_org(body_id, n, group, edges, scratch);
        }
    }
    if buckets.has_public_deficit || !scratch.comp.failover_demands.is_empty() {
        solve_public_web(config, scratch);
    }
    scratch.comp.reset_public_web();
}

fn init_and_bucket_body_stacks(
    body_id: AstroNodeId,
    n: usize,
    body_stacks: Range<usize>,
    scratch: &mut UtilitySolverScratch,
) -> LayerBuckets {
    let mut airgap_groups: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    let mut private_groups: BTreeMap<OrganisationId, Vec<usize>> = BTreeMap::new();
    scratch.comp.public_stacks.clear();
    scratch.comp.failover_demands.clear();
    let mut has_public_deficit = false;
    let presets = &scratch.preset_specs;
    let mut nodes = scratch.body_nodes.get_mut(&body_id).map(Vec::as_mut_slice);

    for s_idx in body_stacks {
        let sw = &mut scratch.stacks[s_idx];
        let p = &presets[usize::from(sw.preset_idx)];
        let avail = p.local_compute_gen.max(0.0) * sw.scale * sw.power_fulfillment.clamp(0.0, 1.0);
        let demand = p.local_compute_load.max(0.0) * sw.scale;
        let self_served = demand.min(avail);
        sw.avail_compute_gen = avail;
        sw.compute_demand = demand;
        sw.compute_deficit = (demand - self_served).max(0.0);
        sw.export_surplus = if p.exportable_compute { (avail - self_served).max(0.0) } else { 0.0 };
        sw.compute_used = self_served;

        let node_idx = sw.node_idx as usize;
        if node_idx >= n {
            continue;
        }
        if sw.is_network_gateway
            && sw.scale > 0.0
            && sw.power_fulfillment > 0.0
            && !matches!(sw.comms_layer, CommsLayer::AirGapped(_))
            && let Some(node) = nodes.as_deref_mut().and_then(|v| v.get_mut(node_idx))
        {
            node.set_gateway(true);
        }
        match sw.comms_layer {
            CommsLayer::AirGapped(k) => airgap_groups.entry(k).or_default().push(s_idx),
            CommsLayer::PrivateOrg(org) => private_groups.entry(org).or_default().push(s_idx),
            CommsLayer::PublicWeb => {
                let has_def = sw.compute_deficit > 1.0e-12;
                if has_def || sw.export_surplus > 1.0e-12 {
                    has_public_deficit |= has_def;
                    scratch.comp.public_stacks.push(s_idx);
                }
            }
        }
    }
    LayerBuckets { airgap_groups, private_groups, has_public_deficit }
}

#[inline]
fn has_deficit(group: &[usize], stacks: &[StackWork]) -> bool {
    group.iter().any(|&i| stacks[i].compute_deficit > 1.0e-12)
}

#[inline]
fn has_deficit_and_surplus(group: &[usize], stacks: &[StackWork]) -> bool {
    let (mut dem, mut sup) = (false, false);
    for &i in group {
        dem |= stacks[i].compute_deficit > 1.0e-12;
        sup |= stacks[i].export_surplus > 1.0e-12;
        if dem && sup {
            return true;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn scan_body_comms_corridors(
    body_id: AstroNodeId,
    n: usize,
    body_stacks: Range<usize>,
    comms_corridors: &[CommsCorridorEdge],
    firewalls: &HashSet<OrganisationId>,
    need_public_map: bool,
    need_airgap: bool,
    need_private: bool,
    buckets: &LayerBuckets,
    airgap_edges: &mut HashMap<u32, Vec<EdgeSliceItem>>,
    private_edges: &mut HashMap<OrganisationId, Vec<EdgeSliceItem>>,
    scratch: &mut UtilitySolverScratch,
) {
    if need_public_map {
        scratch.dsu.ensure_len(n);
        scratch.dsu.reset_touched();
    }
    let has_firewalls = !firewalls.is_empty();
    let nodes = &scratch.body_nodes[&body_id];
    for edge in comms_corridors {
        if !edge.operational
            || edge.capacity_compute <= 0.0
            || edge.node_a.body_id != body_id
            || edge.node_b.body_id != body_id
        {
            continue;
        }
        let (a, b) = (edge.node_a.node_index as usize, edge.node_b.node_index as usize);
        if a >= n || b >= n {
            continue;
        }
        match edge.layer {
            CommsLayer::PublicWeb if need_public_map => {
                if !has_firewalls || is_public_edge_allowed(nodes, a, b, firewalls) {
                    scratch.dsu.union(a as u32, b as u32);
                    scratch.comp.add_pub_edge_cap(a, edge.capacity_compute);
                    scratch.comp.add_pub_edge_cap(b, edge.capacity_compute);
                    scratch.comp.mark_pub_active(a);
                    scratch.comp.mark_pub_active(b);
                }
            }
            CommsLayer::AirGapped(k) if need_airgap && buckets.airgap_groups.contains_key(&k) => {
                airgap_edges.entry(k).or_default().push((a, b, edge.capacity_compute));
            }
            CommsLayer::PrivateOrg(org)
                if need_private && buckets.private_groups.contains_key(&org) =>
            {
                private_edges.entry(org).or_default().push((a, b, edge.capacity_compute));
            }
            _ => {}
        }
    }
    if need_public_map {
        finalize_pub_roots(n, body_stacks, need_private, scratch);
    }
}

fn finalize_pub_roots(
    n: usize,
    body_stacks: Range<usize>,
    need_private: bool,
    scratch: &mut UtilitySolverScratch,
) {
    if need_private {
        for &node_u32 in &scratch.stack_node_idx[body_stacks] {
            let node = node_u32 as usize;
            if node < n {
                scratch.comp.mark_pub_active(node);
            }
        }
    } else {
        for i in 0..scratch.comp.public_stacks.len() {
            let node = scratch.stack_node_idx[scratch.comp.public_stacks[i]] as usize;
            if node < n {
                scratch.comp.mark_pub_active(node);
            }
        }
    }
    for i in 0..scratch.comp.pub_roots_touched.len() {
        let node = scratch.comp.pub_roots_touched[i];
        scratch.comp.pub_roots[node] = scratch.dsu.find(node as u32);
    }
    scratch.dsu.reset_touched();
}

#[inline]
fn is_public_edge_allowed(
    nodes: &[NodeWork],
    a: usize,
    b: usize,
    firewalls: &HashSet<OrganisationId>,
) -> bool {
    let (sa, sb) = (nodes[a].sovereign, nodes[b].sovereign);
    sa == sb
        || !(sa.is_some_and(|o| firewalls.contains(&o))
            || sb.is_some_and(|o| firewalls.contains(&o)))
}
