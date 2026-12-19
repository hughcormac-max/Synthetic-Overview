//! Low-population clique peeling and stack-allocated 0-drift pair projection fallback
//! for `CohortGrid::remove_grains_exact` (zero heap allocations).

use super::alloc::MAX_BUCKETS;
use super::cohort_grid::{
    COHORT_AXIS_BUCKETS, COHORT_AXIS_COUNT, CohortAxis, CohortGrid, MARGINAL_OFFSETS, PAIR_OFFSETS,
};

const SEARCH_ORDER: [usize; COHORT_AXIS_COUNT] = [
    CohortAxis::AgeBracket.index(),
    CohortAxis::Health.index(),
    CohortAxis::EmploymentStatus.index(),
    CohortAxis::CulturalIntegration.index(),
    CohortAxis::Qualification.index(),
    CohortAxis::Education.index(),
    CohortAxis::Wealth.index(),
    CohortAxis::CivicAttitude.index(),
    CohortAxis::LegalStatus.index(),
    CohortAxis::Sector.index(),
];

/// Peels exact valid 10-axis cliques from `grid` up to `target` grains.
pub(super) fn peel_clique_removals(
    grid: &mut CohortGrid,
    target: u64,
    age_w: &[f64; 5],
    health_w: &[f64; 5],
) -> u64 {
    let mut removed = 0u64;
    let mut choice = [0usize; COHORT_AXIS_COUNT];
    while removed < target {
        if !find_valid_clique(grid, 0, age_w, health_w, &mut choice) {
            break;
        }
        let step = clique_bottleneck(grid, &choice).min(target - removed);
        if step == 0 {
            break;
        }
        subtract_clique(grid, &choice, step);
        removed += step;
    }
    removed
}

fn find_valid_clique(
    grid: &CohortGrid,
    depth: usize,
    age_w: &[f64; 5],
    health_w: &[f64; 5],
    choice: &mut [usize; COHORT_AXIS_COUNT],
) -> bool {
    if depth == COHORT_AXIS_COUNT {
        return true;
    }
    let axis_idx = SEARCH_ORDER[depth];
    let k = COHORT_AXIS_BUCKETS[axis_idx];
    let mut buckets = [0usize; MAX_BUCKETS];
    let count = sorted_candidate_buckets(grid, axis_idx, age_w, health_w, &mut buckets);

    for &b in &buckets[..count.min(k)] {
        if !is_pair_compatible(grid, depth, axis_idx, b, choice) {
            continue;
        }
        choice[axis_idx] = b;
        if find_valid_clique(grid, depth + 1, age_w, health_w, choice) {
            return true;
        }
    }
    false
}

fn sorted_candidate_buckets(
    grid: &CohortGrid,
    axis_idx: usize,
    age_w: &[f64; 5],
    health_w: &[f64; 5],
    out: &mut [usize; MAX_BUCKETS],
) -> usize {
    let k = COHORT_AXIS_BUCKETS[axis_idx];
    let start = MARGINAL_OFFSETS[axis_idx];
    let mut scores = [(0.0_f64, 0usize); MAX_BUCKETS];
    let mut n = 0usize;
    for i in 0..k {
        let count = grid.cells[start + i];
        if count == 0 {
            continue;
        }
        let w = if axis_idx == CohortAxis::AgeBracket.index() {
            age_w[i] * (count as f64)
        } else if axis_idx == CohortAxis::Health.index() {
            health_w[i] * (count as f64)
        } else {
            count as f64
        };
        scores[n] = (w, i);
        n += 1;
    }
    scores[..n].sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    for idx in 0..n {
        out[idx] = scores[idx].1;
    }
    n
}

fn is_pair_compatible(
    grid: &CohortGrid,
    depth: usize,
    axis_idx: usize,
    bucket: usize,
    choice: &[usize; COHORT_AXIS_COUNT],
) -> bool {
    for &prev_axis in &SEARCH_ORDER[..depth] {
        let (lo, lo_b, hi, hi_b) = if prev_axis < axis_idx {
            (prev_axis, choice[prev_axis], axis_idx, bucket)
        } else {
            (axis_idx, bucket, prev_axis, choice[prev_axis])
        };
        let cols = COHORT_AXIS_BUCKETS[hi];
        if grid.cells[PAIR_OFFSETS[lo][hi] + lo_b * cols + hi_b] == 0 {
            return false;
        }
    }
    true
}

fn clique_bottleneck(grid: &CohortGrid, choice: &[usize; COHORT_AXIS_COUNT]) -> u64 {
    let mut min_cap = grid.cells[0];
    for a in 0..COHORT_AXIS_COUNT {
        for b in (a + 1)..COHORT_AXIS_COUNT {
            let cols = COHORT_AXIS_BUCKETS[b];
            let cell = grid.cells[PAIR_OFFSETS[a][b] + choice[a] * cols + choice[b]];
            min_cap = min_cap.min(cell);
        }
    }
    min_cap
}

fn subtract_clique(grid: &mut CohortGrid, choice: &[usize; COHORT_AXIS_COUNT], step: u64) {
    grid.cells[0] -= step;
    for a in 0..COHORT_AXIS_COUNT {
        grid.cells[MARGINAL_OFFSETS[a] + choice[a]] -= step;
    }
    for a in 0..COHORT_AXIS_COUNT {
        for b in (a + 1)..COHORT_AXIS_COUNT {
            let cols = COHORT_AXIS_BUCKETS[b];
            grid.cells[PAIR_OFFSETS[a][b] + choice[a] * cols + choice[b]] -= step;
        }
    }
}

/// Last-resort stack-allocated 0-drift projection for non-realizable synthetic grids.
pub(super) fn rebuild_pairs_from_remaining_marginals(
    grid: &mut CohortGrid,
    new_total: u64,
    rem_marg: &[[u64; MAX_BUCKETS]; COHORT_AXIS_COUNT],
) {
    grid.cells[0] = new_total;
    for a in 0..COHORT_AXIS_COUNT {
        let k = COHORT_AXIS_BUCKETS[a];
        let start = MARGINAL_OFFSETS[a];
        grid.cells[start..start + k].copy_from_slice(&rem_marg[a][..k]);
    }
    for a in 0..COHORT_AXIS_COUNT {
        for b in (a + 1)..COHORT_AXIS_COUNT {
            fill_pair_stack(grid, new_total, a, b, &rem_marg[a], &rem_marg[b]);
        }
    }
}

fn fill_pair_stack(
    grid: &mut CohortGrid,
    total: u64,
    a: usize,
    b: usize,
    row_targets: &[u64; MAX_BUCKETS],
    col_targets: &[u64; MAX_BUCKETS],
) {
    let rows = COHORT_AXIS_BUCKETS[a];
    let cols = COHORT_AXIS_BUCKETS[b];
    let base = PAIR_OFFSETS[a][b];
    let mut rem_col = *col_targets;
    let mut rem_total = total;

    for (i, &row_need) in row_targets.iter().enumerate().take(rows - 1) {
        let mut row_vals = [0u64; MAX_BUCKETS];
        let mut rems = [(0.0_f64, 0usize); MAX_BUCKETS];
        let mut rem_len = 0usize;
        let mut assigned = 0u64;

        for j in 0..cols {
            if rem_total == 0 || row_need == 0 || rem_col[j] == 0 {
                continue;
            }
            let exact = (row_need as f64) * (rem_col[j] as f64) / (rem_total as f64);
            let floor_val = (exact.floor() as u64).min(rem_col[j]);
            row_vals[j] = floor_val;
            assigned += floor_val;
            if floor_val < rem_col[j] {
                rems[rem_len] = (exact - floor_val as f64, j);
                rem_len += 1;
            }
        }
        rems[..rem_len].sort_by(|l, r| r.0.total_cmp(&l.0).then_with(|| l.1.cmp(&r.1)));
        let mut leftover = row_need - assigned;
        for &(_, j) in &rems[..rem_len] {
            if leftover == 0 {
                break;
            }
            if row_vals[j] < rem_col[j] {
                row_vals[j] += 1;
                leftover -= 1;
            }
        }
        for j in 0..cols {
            grid.cells[base + i * cols + j] = row_vals[j];
            rem_col[j] -= row_vals[j];
        }
        rem_total -= row_need;
    }

    let last = rows - 1;
    for (j, &val) in rem_col.iter().enumerate().take(cols) {
        grid.cells[base + last * cols + j] = val;
    }
}
