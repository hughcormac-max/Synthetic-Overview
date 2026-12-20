//! Deterministic zero-allocation DC power flow solver (Jacobi-PCG on the graph Laplacian)
//! emitting per-edge signed `flow_gw` with Kirchhoff current conservation.

use crate::types::AstroNodeId;
use crate::utility::{PowerCorridorEdge, PowerCorridorFlow};
use crate::utility_solver::scratch::UtilitySolverScratch;
use crate::utility_solver::types::GridBuild;

const ZERO_POWER_EPS: f64 = 1.0e-12;
const PCG_TOL_REL: f64 = 1.0e-7;
const PCG_RZ_EPS: f64 = 1.0e-24;
const PCG_MAX_ITERS_CAP: usize = 96;

/// Solves balanced DC power flow on one connected regional grid and writes signed `flow_gw`.
///
/// Sign convention: `flow_gw > 0.0` flows `node_a -> node_b`; `flow_gw < 0.0` flows `node_b -> node_a`.
pub(super) fn solve_grid_edge_flows(
    body_id: AstroNodeId,
    grid: GridBuild,
    power_corridors: &[PowerCorridorEdge],
    scratch: &mut UtilitySolverScratch,
    flows_out: &mut [PowerCorridorFlow],
) {
    if grid.edge_len == 0 {
        return;
    }
    let edge_range = grid.edge_start..(grid.edge_start + grid.edge_len);
    let v_count = collect_grid_vertices(edge_range.clone(), power_corridors, scratch);
    if v_count < 2 {
        reset_global_to_local(scratch);
        return;
    }

    let (sum_g, sum_d) = build_balanced_rhs(body_id, v_count, scratch);
    if sum_g <= ZERO_POWER_EPS || sum_d <= ZERO_POWER_EPS {
        reset_global_to_local(scratch);
        return;
    }

    if v_count == 2 {
        write_two_node_flows(edge_range, power_corridors, scratch, flows_out);
        reset_global_to_local(scratch);
        return;
    }

    assemble_diagonal(v_count, edge_range.clone(), power_corridors, scratch);
    run_jacobi_pcg(v_count, edge_range.clone(), power_corridors, scratch);
    write_solved_edge_flows(edge_range, power_corridors, scratch, flows_out);
    reset_global_to_local(scratch);
}

fn collect_grid_vertices(
    edge_range: std::ops::Range<usize>,
    power_corridors: &[PowerCorridorEdge],
    scratch: &mut UtilitySolverScratch,
) -> usize {
    scratch.flow_node_global.clear();
    for &e_idx in &scratch.grid_edge_indices[edge_range] {
        let edge = &power_corridors[e_idx];
        for node_idx in [edge.node_a.node_index, edge.node_b.node_index] {
            let slot = node_idx as usize;
            if scratch.flow_global_to_local[slot] == u32::MAX {
                scratch.flow_global_to_local[slot] = 0;
                scratch.flow_node_global.push(node_idx);
            }
        }
    }
    scratch.flow_node_global.sort_unstable();
    for (local, &node_idx) in scratch.flow_node_global.iter().enumerate() {
        scratch.flow_global_to_local[node_idx as usize] = local as u32;
    }
    scratch.flow_node_global.len()
}

fn build_balanced_rhs(
    body_id: AstroNodeId,
    v_count: usize,
    scratch: &mut UtilitySolverScratch,
) -> (f64, f64) {
    let nodes = &scratch.body_nodes[&body_id];
    scratch.flow_rhs.clear();
    scratch.flow_rhs.reserve(v_count);
    let mut sum_g = 0.0_f64;
    let mut sum_d = 0.0_f64;
    for &node_idx in &scratch.flow_node_global {
        let nw = &nodes[node_idx as usize];
        let g = nw.power_gen_gw.max(0.0);
        let d = (nw.power_served_gw + nw.power_charge_gw).max(0.0);
        sum_g += g;
        sum_d += d;
    }
    if sum_g <= ZERO_POWER_EPS || sum_d <= ZERO_POWER_EPS {
        return (sum_g, sum_d);
    }
    let gen_scale = sum_d / sum_g;
    for &node_idx in &scratch.flow_node_global {
        let nw = &nodes[node_idx as usize];
        let g = nw.power_gen_gw.max(0.0);
        let d = (nw.power_served_gw + nw.power_charge_gw).max(0.0);
        scratch.flow_rhs.push(g * gen_scale - d);
    }
    // Ground local vertex 0 (theta[0] = 0.0).
    scratch.flow_rhs[0] = 0.0;
    (sum_g, sum_d)
}

#[inline]
fn edge_conductance(edge: &PowerCorridorEdge) -> f64 {
    edge.capacity_gw.max(0.0) / edge.distance_km.max(1.0)
}

fn write_two_node_flows(
    edge_range: std::ops::Range<usize>,
    power_corridors: &[PowerCorridorEdge],
    scratch: &UtilitySolverScratch,
    flows_out: &mut [PowerCorridorFlow],
) {
    let mut w_sum = 0.0_f64;
    for &e_idx in &scratch.grid_edge_indices[edge_range.clone()] {
        w_sum += edge_conductance(&power_corridors[e_idx]);
    }
    if w_sum <= ZERO_POWER_EPS {
        return;
    }
    // flow_rhs[1] is injection at local node 1; net flow 0 -> 1 is -flow_rhs[1].
    let total_0_to_1 = -scratch.flow_rhs[1];
    for &e_idx in &scratch.grid_edge_indices[edge_range] {
        let edge = &power_corridors[e_idx];
        let u = scratch.flow_global_to_local[edge.node_a.node_index as usize];
        let v = scratch.flow_global_to_local[edge.node_b.node_index as usize];
        if u == v {
            continue;
        }
        let share = total_0_to_1 * (edge_conductance(edge) / w_sum);
        let signed = if u == 0 { share } else { -share };
        if signed.is_finite() {
            flows_out[e_idx].flow_gw = signed as f32;
        }
    }
}

fn assemble_diagonal(
    v_count: usize,
    edge_range: std::ops::Range<usize>,
    power_corridors: &[PowerCorridorEdge],
    scratch: &mut UtilitySolverScratch,
) {
    scratch.flow_diag.clear();
    scratch.flow_diag.resize(v_count, 0.0);
    for &e_idx in &scratch.grid_edge_indices[edge_range] {
        let edge = &power_corridors[e_idx];
        let u = scratch.flow_global_to_local[edge.node_a.node_index as usize] as usize;
        let v = scratch.flow_global_to_local[edge.node_b.node_index as usize] as usize;
        if u == v {
            continue;
        }
        let w = edge_conductance(edge);
        if u != 0 {
            scratch.flow_diag[u] += w;
        }
        if v != 0 {
            scratch.flow_diag[v] += w;
        }
    }
}

fn run_jacobi_pcg(
    v_count: usize,
    edge_range: std::ops::Range<usize>,
    power_corridors: &[PowerCorridorEdge],
    scratch: &mut UtilitySolverScratch,
) {
    scratch.flow_x.clear();
    scratch.flow_x.resize(v_count, 0.0);
    scratch.flow_r.clear();
    scratch.flow_r.extend_from_slice(&scratch.flow_rhs);
    scratch.flow_z.clear();
    scratch.flow_z.resize(v_count, 0.0);
    scratch.flow_p.clear();
    scratch.flow_p.resize(v_count, 0.0);
    scratch.flow_ap.clear();
    scratch.flow_ap.resize(v_count, 0.0);

    let b_norm_sq: f64 = scratch.flow_rhs.iter().map(|&v| v * v).sum();
    if b_norm_sq <= PCG_RZ_EPS {
        return;
    }
    let tol_sq = b_norm_sq * PCG_TOL_REL * PCG_TOL_REL;

    let mut rz_old = 0.0_f64;
    for i in 1..v_count {
        let d = scratch.flow_diag[i];
        let z = if d > ZERO_POWER_EPS { scratch.flow_r[i] / d } else { 0.0 };
        scratch.flow_z[i] = z;
        scratch.flow_p[i] = z;
        rz_old += scratch.flow_r[i] * z;
    }
    if rz_old <= PCG_RZ_EPS {
        return;
    }

    let max_iters = (v_count + 24).min(PCG_MAX_ITERS_CAP);
    for _ in 0..max_iters {
        apply_grounded_laplacian(v_count, edge_range.clone(), power_corridors, scratch);
        let mut p_ap = 0.0_f64;
        for i in 1..v_count {
            p_ap += scratch.flow_p[i] * scratch.flow_ap[i];
        }
        if p_ap <= PCG_RZ_EPS || !p_ap.is_finite() {
            break;
        }
        let alpha = rz_old / p_ap;
        let mut r_norm_sq = 0.0_f64;
        for i in 1..v_count {
            scratch.flow_x[i] += alpha * scratch.flow_p[i];
            scratch.flow_r[i] -= alpha * scratch.flow_ap[i];
            r_norm_sq += scratch.flow_r[i] * scratch.flow_r[i];
        }
        if r_norm_sq <= tol_sq || !r_norm_sq.is_finite() {
            break;
        }
        let mut rz_new = 0.0_f64;
        for i in 1..v_count {
            let d = scratch.flow_diag[i];
            let z = if d > ZERO_POWER_EPS { scratch.flow_r[i] / d } else { 0.0 };
            scratch.flow_z[i] = z;
            rz_new += scratch.flow_r[i] * z;
        }
        if rz_new <= PCG_RZ_EPS || !rz_new.is_finite() {
            break;
        }
        let beta = rz_new / rz_old;
        for i in 1..v_count {
            scratch.flow_p[i] = scratch.flow_z[i] + beta * scratch.flow_p[i];
        }
        rz_old = rz_new;
    }
}

fn apply_grounded_laplacian(
    v_count: usize,
    edge_range: std::ops::Range<usize>,
    power_corridors: &[PowerCorridorEdge],
    scratch: &mut UtilitySolverScratch,
) {
    scratch.flow_ap[..v_count].fill(0.0);
    for &e_idx in &scratch.grid_edge_indices[edge_range] {
        let edge = &power_corridors[e_idx];
        let u = scratch.flow_global_to_local[edge.node_a.node_index as usize] as usize;
        let v = scratch.flow_global_to_local[edge.node_b.node_index as usize] as usize;
        if u == v {
            continue;
        }
        let flux = edge_conductance(edge) * (scratch.flow_p[u] - scratch.flow_p[v]);
        if u != 0 {
            scratch.flow_ap[u] += flux;
        }
        if v != 0 {
            scratch.flow_ap[v] -= flux;
        }
    }
}

fn write_solved_edge_flows(
    edge_range: std::ops::Range<usize>,
    power_corridors: &[PowerCorridorEdge],
    scratch: &UtilitySolverScratch,
    flows_out: &mut [PowerCorridorFlow],
) {
    for &e_idx in &scratch.grid_edge_indices[edge_range] {
        let edge = &power_corridors[e_idx];
        let u = scratch.flow_global_to_local[edge.node_a.node_index as usize] as usize;
        let v = scratch.flow_global_to_local[edge.node_b.node_index as usize] as usize;
        if u == v {
            flows_out[e_idx].flow_gw = 0.0;
            continue;
        }
        let flux = edge_conductance(edge) * (scratch.flow_x[u] - scratch.flow_x[v]);
        flows_out[e_idx].flow_gw = if flux.is_finite() { flux as f32 } else { 0.0 };
    }
}

fn reset_global_to_local(scratch: &mut UtilitySolverScratch) {
    for node_idx in scratch.flow_node_global.drain(..) {
        scratch.flow_global_to_local[node_idx as usize] = u32::MAX;
    }
}
