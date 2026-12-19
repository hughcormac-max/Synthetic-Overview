//! Zero-allocation deterministic proportional same-node and cross-node compute matching.

use std::collections::BTreeMap;

use crate::utility_solver::scratch::ComputeScratch;
use crate::utility_solver::types::StackWork;

pub(super) type NodeEntries = Vec<(usize, usize)>;
pub(super) type CompPools = BTreeMap<u32, (NodeEntries, NodeEntries)>;

/// Matches demanders `(stack_idx, eff_node)` against suppliers `(stack_idx, eff_node)`
/// strictly on the same effective node (zero corridor bandwidth consumed).
pub(super) fn match_same_node(
    demanders: &[(usize, usize)],
    suppliers: &[(usize, usize)],
    stacks: &mut [StackWork],
    comp: &mut ComputeScratch,
) {
    if demanders.is_empty() || suppliers.is_empty() {
        return;
    }
    for &(s_idx, node) in demanders {
        let def = stacks[s_idx].compute_deficit;
        if def > 1.0e-12 {
            if comp.match_dem_raw[node] == 0.0 {
                comp.match_dem_touched.push(node);
            }
            comp.match_dem_raw[node] += def;
        }
    }
    for &(s_idx, node) in suppliers {
        let sur = stacks[s_idx].export_surplus;
        if comp.match_dem_raw[node] > 0.0 && sur > 1.0e-12 {
            if comp.match_sup_raw[node] == 0.0 {
                comp.match_sup_touched.push(node);
            }
            comp.match_sup_raw[node] += sur;
        }
    }
    if !comp.match_sup_touched.is_empty() {
        apply_same_node_ratios(
            demanders, suppliers, stacks, &comp.match_dem_raw, &comp.match_sup_raw,
        );
    }
    for u in comp.match_dem_touched.drain(..) {
        comp.match_dem_raw[u] = 0.0;
    }
    for u in comp.match_sup_touched.drain(..) {
        comp.match_sup_raw[u] = 0.0;
    }
}

fn apply_same_node_ratios(
    demanders: &[(usize, usize)],
    suppliers: &[(usize, usize)],
    stacks: &mut [StackWork],
    dem_raw: &[f64],
    sup_raw: &[f64],
) {
    for &(s_idx, node) in demanders {
        let (dem, sup) = (dem_raw[node], sup_raw[node]);
        if dem > 0.0 && sup > 0.0 {
            let ratio = (dem.min(sup) / dem).min(1.0);
            let sw = &mut stacks[s_idx];
            sw.compute_deficit = (sw.compute_deficit * (1.0 - ratio)).max(0.0);
        }
    }
    for &(s_idx, node) in suppliers {
        let (dem, sup) = (dem_raw[node], sup_raw[node]);
        if dem > 0.0 && sup > 0.0 {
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
    stacks: &mut [StackWork],
    comp: &mut ComputeScratch,
) {
    if demanders.is_empty() || suppliers.is_empty() {
        return;
    }
    let total_dem = collect_capped_totals(
        demanders, &comp.rem_imp, stacks, true,
        &mut comp.match_dem_raw, &mut comp.match_dem_eff, &mut comp.match_dem_touched,
    );
    if total_dem <= 1.0e-12 {
        for u in comp.match_dem_touched.drain(..) {
            comp.match_dem_raw[u] = 0.0;
            comp.match_dem_eff[u] = 0.0;
        }
        return;
    }
    let total_sup = collect_capped_totals(
        suppliers, &comp.rem_exp, stacks, false,
        &mut comp.match_sup_raw, &mut comp.match_sup_eff, &mut comp.match_sup_touched,
    );
    let flow = total_dem.min(total_sup);
    if flow > 1.0e-12 {
        let (dem_scale, sup_scale) = (flow / total_dem, flow / total_sup);
        apply_cross_side(
            demanders, &comp.match_dem_raw, &comp.match_dem_eff, &comp.match_dem_touched,
            dem_scale, &mut comp.rem_imp, stacks, true,
        );
        apply_cross_side(
            suppliers, &comp.match_sup_raw, &comp.match_sup_eff, &comp.match_sup_touched,
            sup_scale, &mut comp.rem_exp, stacks, false,
        );
    }
    for u in comp.match_dem_touched.drain(..) {
        comp.match_dem_raw[u] = 0.0;
        comp.match_dem_eff[u] = 0.0;
    }
    for u in comp.match_sup_touched.drain(..) {
        comp.match_sup_raw[u] = 0.0;
        comp.match_sup_eff[u] = 0.0;
    }
}

fn collect_capped_totals(
    entries: &[(usize, usize)],
    bw_slice: &[f64],
    stacks: &[StackWork],
    is_demand: bool,
    raw: &mut [f64],
    eff: &mut [f64],
    touched: &mut Vec<usize>,
) -> f64 {
    for &(s_idx, node) in entries {
        let amt = if is_demand {
            stacks[s_idx].compute_deficit
        } else {
            stacks[s_idx].export_surplus
        };
        if amt > 1.0e-12 {
            if raw[node] == 0.0 {
                touched.push(node);
            }
            raw[node] += amt;
        }
    }
    let mut total = 0.0_f64;
    for &node in touched.iter() {
        let c = raw[node].min(bw_slice[node].max(0.0));
        if c > 1.0e-12 {
            eff[node] = c;
            total += c;
        }
    }
    total
}

#[allow(clippy::too_many_arguments)]
fn apply_cross_side(
    entries: &[(usize, usize)],
    raw_slice: &[f64],
    eff_slice: &[f64],
    touched: &[usize],
    scale: f64,
    bw_slice: &mut [f64],
    stacks: &mut [StackWork],
    is_demand: bool,
) {
    for &(s_idx, node) in entries {
        let (raw, eff) = (raw_slice[node], eff_slice[node]);
        if raw > 0.0 && eff > 0.0 {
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
    for &node in touched {
        let eff = eff_slice[node];
        if eff > 0.0 {
            bw_slice[node] = (bw_slice[node] - eff * scale).max(0.0);
        }
    }
}
