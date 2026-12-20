//! Zero-allocation bitset + flat-CSR regional power grid DSU partitioning
//! for Pass 1 (Power).

use std::ops::Range;

use crate::types::AstroNodeId;
use crate::utility::PowerCorridorEdge;
use crate::utility_solver::scratch::UtilitySolverScratch;
use crate::utility_solver::types::GridBuild;

pub(super) fn build_body_grids(
    body_id: AstroNodeId,
    power_corridors: &[PowerCorridorEdge],
    scratch: &mut UtilitySolverScratch,
    next_grid_id: &mut u32,
) {
    scratch.grid_builds.clear();
    scratch.grid_stack_indices.clear();
    scratch.grid_edge_indices.clear();
    let n = scratch.body_nodes.get(&body_id).map_or(0, Vec::len);
    if n == 0 {
        return;
    }
    let body_stacks = scratch.body_stack_range(body_id);
    scratch.ensure_power_scratch(n);
    union_power_corridors(body_id, n, body_stacks.clone(), power_corridors, scratch);
    let words = n.div_ceil(64);
    assign_grid_ids(body_id, words, scratch, next_grid_id);
    if !scratch.grid_builds.is_empty() {
        populate_grid_edges(body_id, n, power_corridors, scratch);
        populate_grid_stacks_csr(n, body_stacks, scratch);
    }
    reset_active_bits_and_locals(words, scratch);
    scratch.dsu.reset_touched();
}

fn union_power_corridors(
    body_id: AstroNodeId,
    n: usize,
    body_stacks: Range<usize>,
    power_corridors: &[PowerCorridorEdge],
    scratch: &mut UtilitySolverScratch,
) {
    scratch.dsu.ensure_len(n);
    scratch.dsu.reset_touched();
    let bits = &mut scratch.active_power_bits;
    for edge in power_corridors {
        if !edge.operational || edge.capacity_gw <= 0.0 {
            continue;
        }
        if edge.node_a.body_id == body_id && edge.node_b.body_id == body_id {
            let (a, b) = (edge.node_a.node_index as usize, edge.node_b.node_index as usize);
            if a < n && b < n {
                scratch.dsu.union(a as u32, b as u32);
                bits[a >> 6] |= 1u64 << (a & 63);
                bits[b >> 6] |= 1u64 << (b & 63);
            }
        }
    }
    for &node_u32 in &scratch.stack_node_idx[body_stacks] {
        let idx = node_u32 as usize;
        if idx < n {
            bits[idx >> 6] |= 1u64 << (idx & 63);
        }
    }
}

fn assign_grid_ids(
    body_id: AstroNodeId,
    words: usize,
    scratch: &mut UtilitySolverScratch,
    next_grid_id: &mut u32,
) {
    let nodes = scratch.body_nodes.get_mut(&body_id).expect("body exists");
    for word_idx in 0..words {
        let mut w = scratch.active_power_bits[word_idx];
        while w != 0 {
            let bit = w.trailing_zeros() as usize;
            w &= w - 1;
            let idx = (word_idx << 6) | bit;
            let root = scratch.dsu.find(idx as u32);
            let r_idx = root as usize;
            let local = if scratch.root_to_local[r_idx] == u32::MAX {
                let gid = *next_grid_id;
                *next_grid_id += 1;
                let new_local = scratch.grid_builds.len() as u32;
                scratch.root_to_local[r_idx] = new_local;
                scratch.root_to_local_touched.push(root);
                scratch.grid_builds.push(GridBuild { grid_id: gid, ..GridBuild::default() });
                new_local
            } else {
                scratch.root_to_local[r_idx]
            };
            scratch.node_grid_local[idx] = local;
            nodes[idx].set_active_power(true);
            nodes[idx].grid_id = scratch.grid_builds[local as usize].grid_id;
        }
    }
    for root in scratch.root_to_local_touched.drain(..) {
        scratch.root_to_local[root as usize] = u32::MAX;
    }
}

fn populate_grid_edges(
    body_id: AstroNodeId,
    n: usize,
    power_corridors: &[PowerCorridorEdge],
    scratch: &mut UtilitySolverScratch,
) {
    scratch.edge_grid_local.clear();
    scratch.edge_grid_local.resize(power_corridors.len(), u32::MAX);
    for (e_idx, edge) in power_corridors.iter().enumerate() {
        if !edge.operational || edge.capacity_gw <= 0.0 {
            continue;
        }
        if edge.node_a.body_id == body_id && edge.node_b.body_id == body_id {
            let (a, b) = (edge.node_a.node_index as usize, edge.node_b.node_index as usize);
            if a < n && b < n {
                let local = scratch.node_grid_local[a];
                if local != u32::MAX {
                    scratch.edge_grid_local[e_idx] = local;
                    let gb = &mut scratch.grid_builds[local as usize];
                    gb.edge_dist_cap_sum += edge.distance_km.max(0.0) * edge.capacity_gw;
                    gb.edge_cap_sum += edge.capacity_gw;
                    gb.edge_len += 1;
                }
            }
        }
    }

    let grid_count = scratch.grid_builds.len();
    let mut offset = 0usize;
    scratch.grid_write_cursor.clear();
    scratch.grid_write_cursor.reserve(grid_count);
    for gb in &mut scratch.grid_builds {
        gb.edge_start = offset;
        scratch.grid_write_cursor.push(offset);
        offset += gb.edge_len;
    }
    scratch.grid_edge_indices.resize(offset, 0);
    for (e_idx, &local) in scratch.edge_grid_local.iter().enumerate() {
        if local != u32::MAX {
            let l = local as usize;
            let pos = scratch.grid_write_cursor[l];
            scratch.grid_edge_indices[pos] = e_idx;
            scratch.grid_write_cursor[l] = pos + 1;
        }
    }
}

fn populate_grid_stacks_csr(
    n: usize,
    body_stacks: Range<usize>,
    scratch: &mut UtilitySolverScratch,
) {
    let grid_count = scratch.grid_builds.len();
    scratch.grid_seen_node.clear();
    scratch.grid_seen_node.resize(grid_count, usize::MAX);
    scratch.stack_grid_local.clear();
    scratch.stack_grid_local.reserve(body_stacks.len());

    for &node_u32 in &scratch.stack_node_idx[body_stacks.clone()] {
        let node_idx = node_u32 as usize;
        let local = if node_idx < n { scratch.node_grid_local[node_idx] } else { u32::MAX };
        scratch.stack_grid_local.push(local);
        if local != u32::MAX {
            let l = local as usize;
            let gb = &mut scratch.grid_builds[l];
            gb.stack_len += 1;
            if scratch.grid_seen_node[l] != node_idx {
                scratch.grid_seen_node[l] = node_idx;
                gb.active_nodes += 1;
            }
        }
    }

    let mut offset = 0usize;
    scratch.grid_write_cursor.clear();
    scratch.grid_write_cursor.reserve(grid_count);
    for gb in &mut scratch.grid_builds {
        gb.stack_start = offset;
        scratch.grid_write_cursor.push(offset);
        offset += gb.stack_len;
    }
    scratch.grid_stack_indices.resize(offset, 0);

    let base_s = body_stacks.start;
    for (rel, &local) in scratch.stack_grid_local.iter().enumerate() {
        if local != u32::MAX {
            let l = local as usize;
            let pos = scratch.grid_write_cursor[l];
            scratch.grid_stack_indices[pos] = base_s + rel;
            scratch.grid_write_cursor[l] = pos + 1;
        }
    }
}

fn reset_active_bits_and_locals(words: usize, scratch: &mut UtilitySolverScratch) {
    for word_idx in 0..words {
        let mut w = scratch.active_power_bits[word_idx];
        if w != 0 {
            scratch.active_power_bits[word_idx] = 0;
            while w != 0 {
                let bit = w.trailing_zeros() as usize;
                w &= w - 1;
                scratch.node_grid_local[(word_idx << 6) | bit] = u32::MAX;
            }
        }
    }
}
