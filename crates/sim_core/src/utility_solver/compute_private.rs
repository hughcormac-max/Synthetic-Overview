//! `AirGapped(k)` enclave isolation and `PrivateOrg(org)` gateway-only compute
//! topology resolution for Pass 2 (Compute).

use std::collections::BTreeMap;

use crate::types::AstroNodeId;
use crate::utility_solver::compute_match::{CompPools, match_cross_node, match_same_node};
use crate::utility_solver::scratch::UtilitySolverScratch;

pub(super) type EdgeSliceItem = (usize, usize, f64);

pub(super) fn solve_airgapped_enclave(
    n: usize,
    group: &[usize],
    edges: &[EdgeSliceItem],
    scratch: &mut UtilitySolverScratch,
) {
    scratch.dsu.ensure_len(n);
    scratch.dsu.reset_touched();
    for &(a, b, cap) in edges {
        scratch.dsu.union(a as u32, b as u32);
        scratch.comp.add_rem_exp(a, cap);
        scratch.comp.add_rem_exp(b, cap);
    }
    scratch.comp.mirror_exp_to_imp();
    let comps = group_pools_by_dsu(group, scratch);
    for (dem, sup) in comps.values() {
        match_same_node(dem, sup, &mut scratch.stacks, &mut scratch.comp);
        match_cross_node(dem, sup, &mut scratch.stacks, &mut scratch.comp);
    }
    scratch.comp.reset_rem_bw();
    scratch.dsu.reset_touched();
}

fn group_pools_by_dsu(group: &[usize], scratch: &mut UtilitySolverScratch) -> CompPools {
    let mut comps: CompPools = BTreeMap::new();
    for &s_idx in group {
        let node = scratch.stacks[s_idx].node_idx as usize;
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

pub(super) fn solve_private_org(
    body_id: AstroNodeId,
    n: usize,
    group: &[usize],
    edges: &[EdgeSliceItem],
    scratch: &mut UtilitySolverScratch,
) {
    union_private_topology(body_id, n, group, edges, scratch);
    let comps = group_pools_by_dsu(group, scratch);
    for (&root, (dem, sup)) in &comps {
        match_same_node(dem, sup, &mut scratch.stacks, &mut scratch.comp);
        match_cross_node(dem, sup, &mut scratch.stacks, &mut scratch.comp);
        let fallback_gw = scratch.comp.comp_gw[root as usize];
        if fallback_gw != usize::MAX {
            let nodes = &scratch.body_nodes[&body_id];
            for &(s_idx, node) in dem {
                if scratch.stacks[s_idx].compute_deficit > 1.0e-12 {
                    let eff = if nodes[node].has_gateway() { node } else { fallback_gw };
                    scratch.comp.failover_demands.push((s_idx, eff));
                }
            }
        }
    }
    scratch.comp.reset_rem_bw();
    scratch.comp.reset_private_gw();
    scratch.dsu.reset_touched();
}

fn union_private_topology(
    body_id: AstroNodeId,
    n: usize,
    group: &[usize],
    edges: &[EdgeSliceItem],
    scratch: &mut UtilitySolverScratch,
) {
    scratch.dsu.ensure_len(n);
    scratch.dsu.reset_touched();
    scratch.comp.priv_touched.clear();
    scratch.comp.priv_touched.extend(group.iter().map(|&i| scratch.stacks[i].node_idx as usize));
    for &(a, b, cap) in edges {
        scratch.dsu.union(a as u32, b as u32);
        scratch.comp.add_rem_exp(a, cap);
        scratch.comp.add_rem_exp(b, cap);
        scratch.comp.priv_touched.push(a);
        scratch.comp.priv_touched.push(b);
    }
    scratch.comp.priv_touched.sort_unstable();
    scratch.comp.priv_touched.dedup();
    link_private_gateways(body_id, scratch);
}

fn link_private_gateways(body_id: AstroNodeId, scratch: &mut UtilitySolverScratch) {
    let nodes = &scratch.body_nodes[&body_id];
    for i in 0..scratch.comp.priv_touched.len() {
        let node = scratch.comp.priv_touched[i];
        if nodes[node].has_gateway() {
            let pr = scratch.comp.pub_roots[node];
            if pr != u32::MAX {
                let pr_idx = pr as usize;
                let prev = scratch.comp.gw_by_pub[pr_idx];
                if prev == usize::MAX {
                    scratch.comp.gw_by_pub[pr_idx] = node;
                    scratch.comp.gw_by_pub_touched.push(pr_idx);
                } else {
                    scratch.dsu.union(prev as u32, node as u32);
                }
                let pcap = scratch.comp.pub_edge_cap[node];
                scratch.comp.add_rem_exp(node, pcap);
            }
        }
    }
    scratch.comp.mirror_exp_to_imp();

    for i in 0..scratch.comp.priv_touched.len() {
        let node = scratch.comp.priv_touched[i];
        if nodes[node].has_gateway() {
            let r = scratch.dsu.find(node as u32) as usize;
            let cur = scratch.comp.comp_gw[r];
            if cur == usize::MAX {
                scratch.comp.comp_gw[r] = node;
                scratch.comp.comp_gw_touched.push(r);
            } else {
                scratch.comp.comp_gw[r] = cur.min(node);
            }
        }
    }
}
