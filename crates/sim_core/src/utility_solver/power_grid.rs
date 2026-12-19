//! Connected regional power grid DSU partitioning for Pass 1 (Power).

use std::collections::HashMap;

use crate::types::AstroNodeId;
use crate::utility::PowerCorridorEdge;
use crate::utility_solver::types::UtilitySolverScratch;

pub(super) struct GridBuild {
    pub grid_id: u32,
    pub edge_dist_cap_sum: f64,
    pub edge_cap_sum: f64,
    pub active_nodes: u32,
    pub stack_indices: Vec<usize>,
}

pub(super) fn build_body_grids(
    body_id: AstroNodeId,
    power_corridors: &[PowerCorridorEdge],
    scratch: &mut UtilitySolverScratch,
    next_grid_id: &mut u32,
) -> Vec<GridBuild> {
    let n = scratch.body_nodes.get(&body_id).map_or(0, Vec::len);
    if n == 0 {
        return Vec::new();
    }
    union_power_corridors(body_id, n, power_corridors, scratch);
    let (root_to_local, mut grids) = assign_grid_ids(body_id, scratch, next_grid_id);
    populate_grid_edges_and_stacks(body_id, n, power_corridors, scratch, &root_to_local, &mut grids);
    grids
}

fn union_power_corridors(
    body_id: AstroNodeId,
    n: usize,
    power_corridors: &[PowerCorridorEdge],
    scratch: &mut UtilitySolverScratch,
) {
    let nodes = scratch.body_nodes.get_mut(&body_id).expect("body exists");
    scratch.dsu.ensure_len(n);
    scratch.dsu.reset_touched();
    for edge in power_corridors {
        if !edge.operational || edge.capacity_gw <= 0.0 {
            continue;
        }
        if edge.node_a.body_id == body_id && edge.node_b.body_id == body_id {
            let (a, b) = (edge.node_a.node_index as usize, edge.node_b.node_index as usize);
            if a < n && b < n {
                scratch.dsu.union(a as u32, b as u32);
                nodes[a].set_active_power(true);
                nodes[b].set_active_power(true);
            }
        }
    }
    for sw in &scratch.stacks {
        if sw.body_id == body_id && sw.node_idx < n {
            nodes[sw.node_idx].set_active_power(true);
        }
    }
}

fn assign_grid_ids(
    body_id: AstroNodeId,
    scratch: &mut UtilitySolverScratch,
    next_grid_id: &mut u32,
) -> (HashMap<u32, usize>, Vec<GridBuild>) {
    let nodes = scratch.body_nodes.get_mut(&body_id).expect("body exists");
    let mut root_to_local = HashMap::new();
    let mut grids: Vec<GridBuild> = Vec::new();
    for (idx, node) in nodes.iter_mut().enumerate() {
        if !node.has_active_power() {
            node.grid_id = u32::MAX;
            continue;
        }
        let root = scratch.dsu.find(idx as u32);
        let local = *root_to_local.entry(root).or_insert_with(|| {
            let gid = *next_grid_id;
            *next_grid_id += 1;
            grids.push(GridBuild {
                grid_id: gid,
                edge_dist_cap_sum: 0.0,
                edge_cap_sum: 0.0,
                active_nodes: 0,
                stack_indices: Vec::new(),
            });
            grids.len() - 1
        });
        node.grid_id = grids[local].grid_id;
    }
    (root_to_local, grids)
}

fn populate_grid_edges_and_stacks(
    body_id: AstroNodeId,
    n: usize,
    power_corridors: &[PowerCorridorEdge],
    scratch: &mut UtilitySolverScratch,
    root_to_local: &HashMap<u32, usize>,
    grids: &mut [GridBuild],
) {
    for edge in power_corridors {
        if !edge.operational || edge.capacity_gw <= 0.0 {
            continue;
        }
        if edge.node_a.body_id == body_id && edge.node_b.body_id == body_id {
            let (a, b) = (edge.node_a.node_index as usize, edge.node_b.node_index as usize);
            if a < n && b < n {
                let root = scratch.dsu.find(a as u32);
                if let Some(&local) = root_to_local.get(&root) {
                    grids[local].edge_dist_cap_sum += edge.distance_km.max(0.0) * edge.capacity_gw;
                    grids[local].edge_cap_sum += edge.capacity_gw;
                }
            }
        }
    }

    let mut seen_node: Vec<usize> = vec![usize::MAX; grids.len()];
    for (s_idx, sw) in scratch.stacks.iter().enumerate() {
        if sw.body_id != body_id || sw.node_idx >= n {
            continue;
        }
        let root = scratch.dsu.find(sw.node_idx as u32);
        if let Some(&local) = root_to_local.get(&root) {
            grids[local].stack_indices.push(s_idx);
            if seen_node[local] != sw.node_idx {
                seen_node[local] = sw.node_idx;
                grids[local].active_nodes += 1;
            }
        }
    }
}
