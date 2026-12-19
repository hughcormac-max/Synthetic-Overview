//! Flat-CSR `PublicWeb` Provider-Directed Failover and zero-storage compute
//! telemetry finalization for Pass 2 (Compute).

use std::collections::BTreeMap;

use crate::assets::ClassAArchetype;
use crate::types::{AstroNodeId, OrganisationId, SimError};
use crate::utility::{CommsLayer, ComputeNetworkTelemetry, UtilitySolverConfig};
use crate::utility_solver::compute_match::{NodeEntries, match_cross_node, match_same_node};
use crate::utility_solver::scratch::{ComputeScratch, UtilitySolverScratch};
use crate::utility_solver::types::{NodeWork, StackWork};

const COMPUTE_OVERUSE_TOL: f64 = 1.0e-9;

pub(super) fn solve_public_web(
    config: &UtilitySolverConfig,
    scratch: &mut UtilitySolverScratch,
) {
    let comp_count = build_public_web_csr(scratch);
    let n_cap = scratch.comp.pub_edge_cap_touched.len();
    for i in 0..n_cap {
        let u = scratch.comp.pub_edge_cap_touched[i];
        let cap = scratch.comp.pub_edge_cap[u];
        scratch.comp.rem_exp[u] = cap;
        scratch.comp.rem_imp[u] = cap;
    }

    for c in 0..comp_count {
        let (ds, dl) = scratch.comp.pub_comp_dem_ranges[c];
        let (ss, sl) = scratch.comp.pub_comp_sup_ranges[c];
        if dl == 0 || sl == 0 {
            continue;
        }
        resolve_provider_failover(
            config,
            &scratch.pub_comp_dem_entries[ds..ds + dl],
            &scratch.pub_comp_sup_entries[ss..ss + sl],
            &mut scratch.stacks,
            &mut scratch.comp,
        );
    }

    for i in 0..n_cap {
        let u = scratch.comp.pub_edge_cap_touched[i];
        scratch.comp.rem_exp[u] = 0.0;
        scratch.comp.rem_imp[u] = 0.0;
    }
    scratch.comp.reset_pub_comps();
}

fn build_public_web_csr(scratch: &mut UtilitySolverScratch) -> usize {
    tag_public_web_entries(scratch);
    scatter_public_web_entries(scratch)
}

fn tag_public_web_entries(scratch: &mut UtilitySolverScratch) {
    let c = &mut scratch.comp;
    let stacks = &scratch.stacks;
    c.pub_stack_tags.clear();
    c.pub_stack_tags.reserve(c.public_stacks.len() + c.failover_demands.len());

    for i in 0..c.public_stacks.len() {
        let s_idx = c.public_stacks[i];
        let sw = &stacks[s_idx];
        let node = sw.node_idx as usize;
        let pr = c.pub_roots[node];
        let r = if pr == u32::MAX { node as u32 } else { pr };
        let local = c.intern_pub_comp(r);
        let mut flags = 0u8;
        if sw.compute_deficit > 1.0e-12 {
            c.pub_comp_dem_counts[local] += 1;
            flags |= 1;
        }
        if sw.export_surplus > 1.0e-12 {
            c.pub_comp_sup_counts[local] += 1;
            flags |= 2;
        }
        c.pub_stack_tags.push((s_idx, node, local as u32, flags));
    }
    for i in 0..c.failover_demands.len() {
        let (s_idx, eff_node) = c.failover_demands[i];
        let pr = c.pub_roots[eff_node];
        let r = if pr == u32::MAX { eff_node as u32 } else { pr };
        let local = c.intern_pub_comp(r);
        c.pub_comp_dem_counts[local] += 1;
        c.pub_stack_tags.push((s_idx, eff_node, local as u32, 1));
    }
}

fn scatter_public_web_entries(scratch: &mut UtilitySolverScratch) -> usize {
    let c = &mut scratch.comp;
    let comp_count = c.pub_comp_roots.len();
    c.pub_comp_dem_ranges.clear();
    c.pub_comp_sup_ranges.clear();
    c.pub_comp_cursor.clear();
    let (mut d_off, mut s_off) = (0usize, 0usize);
    for local in 0..comp_count {
        let dc = c.pub_comp_dem_counts[local];
        let sc = c.pub_comp_sup_counts[local];
        c.pub_comp_dem_ranges.push((d_off, dc));
        c.pub_comp_sup_ranges.push((s_off, sc));
        c.pub_comp_cursor.push(d_off);
        d_off += dc;
        s_off += sc;
    }
    scratch.pub_comp_dem_entries.resize(d_off, (0, 0));
    scratch.pub_comp_sup_entries.resize(s_off, (0, 0));

    for &(s_idx, node, local_u32, flags) in &c.pub_stack_tags {
        if (flags & 1) != 0 {
            let local = local_u32 as usize;
            let pos = c.pub_comp_cursor[local];
            scratch.pub_comp_dem_entries[pos] = (s_idx, node);
            c.pub_comp_cursor[local] = pos + 1;
        }
    }
    for local in 0..comp_count {
        c.pub_comp_cursor[local] = c.pub_comp_sup_ranges[local].0;
    }
    for &(s_idx, node, local_u32, flags) in &c.pub_stack_tags {
        if (flags & 2) != 0 {
            let local = local_u32 as usize;
            let pos = c.pub_comp_cursor[local];
            scratch.pub_comp_sup_entries[pos] = (s_idx, node);
            c.pub_comp_cursor[local] = pos + 1;
        }
    }
    comp_count
}

fn resolve_provider_failover(
    config: &UtilitySolverConfig,
    dem: &[(usize, usize)],
    sup: &[(usize, usize)],
    stacks: &mut [StackWork],
    comp: &mut ComputeScratch,
) {
    let first_org = stacks[dem[0].0].owner_org_id;
    let single_org = dem.iter().all(|&(s, _)| stacks[s].owner_org_id == first_org)
        && sup.iter().all(|&(s, _)| stacks[s].owner_org_id == first_org);
    if single_org && !config.provider_contracts.contains_key(&first_org) {
        match_same_node(dem, sup, stacks, comp);
        match_cross_node(dem, sup, stacks, comp);
        return;
    }

    let mut sup_by_org: BTreeMap<OrganisationId, NodeEntries> = BTreeMap::new();
    let mut dem_by_org: BTreeMap<OrganisationId, NodeEntries> = BTreeMap::new();
    for &(s_idx, node) in sup {
        sup_by_org.entry(stacks[s_idx].owner_org_id).or_default().push((s_idx, node));
    }
    for &(s_idx, node) in dem {
        dem_by_org.entry(stacks[s_idx].owner_org_id).or_default().push((s_idx, node));
    }
    for (org, org_dem) in &dem_by_org {
        if let Some(org_sup) = sup_by_org.get(org) {
            match_same_node(org_dem, org_sup, stacks, comp);
            match_cross_node(org_dem, org_sup, stacks, comp);
        }
    }
    if !config.provider_contracts.is_empty() {
        for (org, org_dem) in &dem_by_org {
            if let Some(prov) = config.provider_contracts.get(org)
                && let Some(prov_sup) = sup_by_org.get(prov)
            {
                match_same_node(org_dem, prov_sup, stacks, comp);
                match_cross_node(org_dem, prov_sup, stacks, comp);
            }
        }
    }
    match_same_node(dem, sup, stacks, comp);
    match_cross_node(dem, sup, stacks, comp);
}

pub(super) fn finalize_compute_telemetry(
    scratch: &mut UtilitySolverScratch,
) -> Result<ComputeNetworkTelemetry, SimError> {
    let (mut avail_compute, mut used_compute) = (0.0_f64, 0.0_f64);
    let mut cached_id: Option<AstroNodeId> = None;
    let mut cached_nodes: Option<&mut [NodeWork]> = None;
    let presets = &scratch.preset_specs;

    for sw in &mut scratch.stacks {
        sw.compute_fulfillment = if sw.compute_demand > 0.0 {
            ((sw.compute_demand - sw.compute_deficit) / sw.compute_demand).clamp(0.0, 1.0) as f32
        } else {
            1.0
        };
        let p = &presets[usize::from(sw.preset_idx)];
        if p.archetype == ClassAArchetype::ComputeNode {
            let max_cap = p.local_compute_gen.max(0.0) * sw.scale;
            sw.next_util = if max_cap > 0.0 {
                (sw.compute_used / max_cap).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
        }
        if sw.avail_compute_gen == 0.0 && sw.compute_demand == 0.0 {
            continue;
        }
        avail_compute += sw.avail_compute_gen;
        used_compute += sw.compute_used;
        if cached_id != Some(sw.body_id) {
            cached_id = Some(sw.body_id);
            cached_nodes = scratch.body_nodes.get_mut(&sw.body_id).map(Vec::as_mut_slice);
        }
        if let Some(node) = cached_nodes.as_deref_mut().and_then(|v| v.get_mut(sw.node_idx as usize))
        {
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
