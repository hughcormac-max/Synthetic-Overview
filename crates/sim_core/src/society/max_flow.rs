//! Stack-allocated bounded integer max-flow solver (`<= 18` vertices, zero heap allocations)
//! over `CohortGrid` pair matrices for exact 0-drift removals.

use super::alloc::MAX_BUCKETS;
use super::cohort_grid::{
    COHORT_ACTIVE_CELLS, COHORT_AXIS_BUCKETS, COHORT_AXIS_COUNT, CohortGrid, MARGINAL_OFFSETS,
    PAIR_OFFSETS,
};

const MAX_VERTICES: usize = 18;
const UNVISITED: u8 = u8::MAX;

/// Pair-matrix removal flow problem specification (`S -> rows -> cols -> T`).
pub(super) struct PairFlowSpec<'a> {
    pub rows: usize,
    pub cols: usize,
    pub target: u64,
    pub marg_a: &'a [u64],
    pub d_a: &'a [u64],
    pub d_b: &'a [u64],
    pub pair_cells: &'a [u64],
}

/// Solves bounded integer max-flow on a single pair matrix with proportional warm-start
/// followed by Edmonds-Karp BFS augmenting paths. Writes exact flow matrix into `out_pair`.
pub(super) fn solve_pair_removal_flow(spec: &PairFlowSpec<'_>, out_pair: &mut [u64]) -> bool {
    let v_count = 2 + spec.rows + spec.cols;
    debug_assert!(v_count <= MAX_VERTICES);
    let src = 0usize;
    let sink = 1 + spec.rows + spec.cols;

    let mut res = [[0u64; MAX_VERTICES]; MAX_VERTICES];
    let mut total_flow = init_warm_start_residual(spec, &mut res, src, sink);

    let mut parent = [UNVISITED; MAX_VERTICES];
    while total_flow < spec.target {
        let Some(push) = bfs_augmenting_path(&res, v_count, src, sink, &mut parent) else {
            return false;
        };
        augment_residual(&mut res, &parent, src, sink, push);
        total_flow += push;
    }

    for i in 0..spec.rows {
        for j in 0..spec.cols {
            out_pair[i * spec.cols + j] = res[1 + spec.rows + j][1 + i];
        }
    }
    true
}

fn init_warm_start_residual(
    spec: &PairFlowSpec<'_>,
    res: &mut [[u64; MAX_VERTICES]; MAX_VERTICES],
    src: usize,
    sink: usize,
) -> u64 {
    let mut rem_row = [0u64; MAX_BUCKETS];
    let mut rem_col = [0u64; MAX_BUCKETS];
    rem_row[..spec.rows].copy_from_slice(&spec.d_a[..spec.rows]);
    rem_col[..spec.cols].copy_from_slice(&spec.d_b[..spec.cols]);

    let mut total_flow = 0u64;
    for (i, rem_r) in rem_row.iter_mut().enumerate().take(spec.rows) {
        let r_node = 1 + i;
        let row_marg = spec.marg_a[i];
        for (j, rem_c) in rem_col.iter_mut().enumerate().take(spec.cols) {
            let c_node = 1 + spec.rows + j;
            let cap = spec.pair_cells[i * spec.cols + j];
            let ideal = if row_marg > 0 {
                ((u128::from(spec.d_a[i]) * u128::from(cap)) / u128::from(row_marg)) as u64
            } else {
                0
            };
            let push = ideal.min(*rem_r).min(*rem_c).min(cap);
            *rem_r -= push;
            *rem_c -= push;
            total_flow += push;
            res[r_node][c_node] = cap - push;
            res[c_node][r_node] = push;
        }
    }

    for i in 0..spec.rows {
        res[src][1 + i] = rem_row[i];
        res[1 + i][src] = spec.d_a[i] - rem_row[i];
    }
    for j in 0..spec.cols {
        res[1 + spec.rows + j][sink] = rem_col[j];
        res[sink][1 + spec.rows + j] = spec.d_b[j] - rem_col[j];
    }
    total_flow
}

fn bfs_augmenting_path(
    res: &[[u64; MAX_VERTICES]; MAX_VERTICES],
    v_count: usize,
    src: usize,
    sink: usize,
    parent: &mut [u8; MAX_VERTICES],
) -> Option<u64> {
    parent[..v_count].fill(UNVISITED);
    parent[src] = src as u8;

    let mut queue = [0u8; MAX_VERTICES];
    let mut flow_to = [0u64; MAX_VERTICES];
    flow_to[src] = u64::MAX;
    let mut head = 0usize;
    let mut tail = 0usize;
    queue[tail] = src as u8;
    tail += 1;

    while head < tail {
        let u = usize::from(queue[head]);
        head += 1;
        for v in 0..v_count {
            if parent[v] == UNVISITED && res[u][v] > 0 {
                parent[v] = u as u8;
                let bottleneck = flow_to[u].min(res[u][v]);
                if v == sink {
                    return Some(bottleneck);
                }
                flow_to[v] = bottleneck;
                queue[tail] = v as u8;
                tail += 1;
            }
        }
    }
    None
}

fn augment_residual(
    res: &mut [[u64; MAX_VERTICES]; MAX_VERTICES],
    parent: &[u8; MAX_VERTICES],
    src: usize,
    sink: usize,
    push: u64,
) {
    let mut cur = sink;
    while cur != src {
        let prev = usize::from(parent[cur]);
        res[prev][cur] -= push;
        res[cur][prev] += push;
        cur = prev;
    }
}

/// Attempts to solve bounded integer max-flow across all 45 pair matrices for candidate marginals.
pub(super) fn try_all_pair_flows(
    grid: &CohortGrid,
    target: u64,
    d_marg: &[[u64; MAX_BUCKETS]; COHORT_AXIS_COUNT],
    out_cells: &mut [u64; COHORT_ACTIVE_CELLS],
) -> bool {
    out_cells[0] = target;
    for a in 0..COHORT_AXIS_COUNT {
        let k = COHORT_AXIS_BUCKETS[a];
        let start = MARGINAL_OFFSETS[a];
        out_cells[start..start + k].copy_from_slice(&d_marg[a][..k]);
    }

    for a in 0..COHORT_AXIS_COUNT {
        let rows = COHORT_AXIS_BUCKETS[a];
        let marg_a = &grid.cells[MARGINAL_OFFSETS[a]..MARGINAL_OFFSETS[a] + rows];
        for b in (a + 1)..COHORT_AXIS_COUNT {
            let cols = COHORT_AXIS_BUCKETS[b];
            let base = PAIR_OFFSETS[a][b];
            let len = rows * cols;
            let spec = PairFlowSpec {
                rows,
                cols,
                target,
                marg_a,
                d_a: &d_marg[a][..rows],
                d_b: &d_marg[b][..cols],
                pair_cells: &grid.cells[base..base + len],
            };
            if !solve_pair_removal_flow(&spec, &mut out_cells[base..base + len]) {
                return false;
            }
        }
    }
    true
}
