//! Capacity-capped integer allocation and induced cross-axis weight helpers
//! for `CohortGrid` transitions (zero heap allocations).

use super::cohort_grid::{
    COHORT_AXIS_BUCKETS, COHORT_AXIS_COUNT, CohortAxis, CohortGrid, MARGINAL_OFFSETS, PAIR_OFFSETS,
};

pub(super) const MAX_BUCKETS: usize = 8;

pub(super) fn extract_pair_row(
    grid: &CohortGrid,
    a_idx: usize,
    a_bucket: usize,
    z_idx: usize,
) -> [u64; MAX_BUCKETS] {
    let mut out = [0u64; MAX_BUCKETS];
    let z_len = COHORT_AXIS_BUCKETS[z_idx];
    if a_idx < z_idx {
        let base = PAIR_OFFSETS[a_idx][z_idx] + a_bucket * z_len;
        out[..z_len].copy_from_slice(&grid.cells[base..base + z_len]);
    } else {
        let cols = COHORT_AXIS_BUCKETS[a_idx];
        let base = PAIR_OFFSETS[z_idx][a_idx];
        for (z, slot) in out.iter_mut().enumerate().take(z_len) {
            *slot = grid.cells[base + z * cols + a_bucket];
        }
    }
    out
}

pub(super) fn apply_pair_transfer(
    grid: &mut CohortGrid,
    a_idx: usize,
    from_b: usize,
    to_b: usize,
    z_idx: usize,
    moved: &[u64; MAX_BUCKETS],
) {
    let z_len = COHORT_AXIS_BUCKETS[z_idx];
    if a_idx < z_idx {
        let base = PAIR_OFFSETS[a_idx][z_idx];
        for (z, &m) in moved.iter().enumerate().take(z_len) {
            grid.cells[base + from_b * z_len + z] -= m;
            grid.cells[base + to_b * z_len + z] += m;
        }
    } else {
        let cols = COHORT_AXIS_BUCKETS[a_idx];
        let base = PAIR_OFFSETS[z_idx][a_idx];
        for (z, &m) in moved.iter().enumerate().take(z_len) {
            grid.cells[base + z * cols + from_b] -= m;
            grid.cells[base + z * cols + to_b] += m;
        }
    }
}

pub(super) fn compute_induced_weights(
    grid: &CohortGrid,
    c_idx: usize,
    cond_moved: &[u64; MAX_BUCKETS],
    z_idx: usize,
) -> [f64; MAX_BUCKETS] {
    let mut w = [0.0_f64; MAX_BUCKETS];
    let c_len = COHORT_AXIS_BUCKETS[c_idx];
    let z_len = COHORT_AXIS_BUCKETS[z_idx];
    let c_marg_base = MARGINAL_OFFSETS[c_idx];

    for (c, &mc) in cond_moved.iter().enumerate().take(c_len) {
        let c_total = grid.cells[c_marg_base + c];
        if mc == 0 || c_total == 0 {
            continue;
        }
        let scale = (mc as f64) / (c_total as f64);
        let row = extract_pair_row(grid, c_idx, c, z_idx);
        for z in 0..z_len {
            w[z] += scale * (row[z] as f64);
        }
    }
    w
}

pub(super) fn caps_to_f64(caps: &[u64; MAX_BUCKETS], len: usize) -> [f64; MAX_BUCKETS] {
    let mut out = [0.0_f64; MAX_BUCKETS];
    for i in 0..len {
        out[i] = caps[i] as f64;
    }
    out
}

/// Capacity-capped exact integer allocator using water-filling + proportional fallback.
/// Guarantees `0 <= moved[i] <= caps[i]` and `sum(moved) == total_to_move` when `sum(caps) >= total_to_move`.
pub(super) fn allocate_capped_integer(
    total_to_move: u64,
    caps: &[u64],
    weights: &[f64],
) -> [u64; MAX_BUCKETS] {
    let len = caps.len();
    let mut moved = [0u64; MAX_BUCKETS];
    let mut rem_cap = [0u64; MAX_BUCKETS];
    rem_cap[..len].copy_from_slice(caps);

    let mut rem = water_fill_weighted(total_to_move, len, &mut rem_cap, weights, &mut moved);
    if rem > 0 {
        let fallback_w = caps_to_f64(&rem_cap, len);
        rem = water_fill_weighted(rem, len, &mut rem_cap, &fallback_w[..len], &mut moved);
    }
    for i in 0..len {
        if rem == 0 {
            break;
        }
        let take = rem.min(rem_cap[i]);
        moved[i] += take;
        rem_cap[i] -= take;
        rem -= take;
    }
    moved
}

fn water_fill_weighted(
    mut rem: u64,
    len: usize,
    rem_cap: &mut [u64; MAX_BUCKETS],
    weights: &[f64],
    moved: &mut [u64; MAX_BUCKETS],
) -> u64 {
    for _ in 0..len {
        if rem == 0 {
            break;
        }
        let w_sum: f64 = (0..len)
            .filter(|&i| rem_cap[i] > 0 && weights[i] > 0.0)
            .map(|i| weights[i])
            .sum();
        if w_sum <= 0.0 {
            break;
        }
        let mut saturated = false;
        for i in 0..len {
            if rem_cap[i] > 0 && weights[i] > 0.0 {
                let exact = (rem as f64) * (weights[i] / w_sum);
                if exact >= rem_cap[i] as f64 {
                    let take = rem_cap[i].min(rem);
                    moved[i] += take;
                    rem_cap[i] -= take;
                    rem -= take;
                    saturated = true;
                }
            }
        }
        if !saturated {
            return distribute_largest_remainder(rem, len, rem_cap, weights, w_sum, moved);
        }
    }
    rem
}

fn distribute_largest_remainder(
    mut rem: u64,
    len: usize,
    rem_cap: &mut [u64; MAX_BUCKETS],
    weights: &[f64],
    w_sum: f64,
    moved: &mut [u64; MAX_BUCKETS],
) -> u64 {
    let mut rems = [(0.0_f64, 0usize); MAX_BUCKETS];
    let mut r_len = 0usize;
    let initial_rem = rem;

    for i in 0..len {
        if rem_cap[i] == 0 || weights[i] <= 0.0 {
            continue;
        }
        let exact = (initial_rem as f64) * (weights[i] / w_sum);
        let floor_val = (exact.floor() as u64).min(rem_cap[i]).min(rem);
        moved[i] += floor_val;
        rem_cap[i] -= floor_val;
        rem -= floor_val;
        if rem_cap[i] > 0 {
            rems[r_len] = (exact - floor_val as f64, i);
            r_len += 1;
        }
    }
    rems[..r_len].sort_by(|l, r| r.0.total_cmp(&l.0).then_with(|| l.1.cmp(&r.1)));
    for &(_, idx) in &rems[..r_len] {
        if rem == 0 {
            break;
        }
        if rem_cap[idx] > 0 {
            moved[idx] += 1;
            rem_cap[idx] -= 1;
            rem -= 1;
        }
    }
    rem
}

pub(super) fn build_weighted_removal_marginals(
    grid: &CohortGrid,
    actual: u64,
    age_w: &[f64; 5],
    health_w: &[f64; 5],
) -> [[u64; MAX_BUCKETS]; COHORT_AXIS_COUNT] {
    let mut d = [[0u64; MAX_BUCKETS]; COHORT_AXIS_COUNT];
    let age_idx = CohortAxis::AgeBracket.index();
    let health_idx = CohortAxis::Health.index();

    let age_marg = grid.marginal(CohortAxis::AgeBracket);
    let age_eff = [
        (age_marg[0] as f64) * age_w[0],
        (age_marg[1] as f64) * age_w[1],
        (age_marg[2] as f64) * age_w[2],
        (age_marg[3] as f64) * age_w[3],
        (age_marg[4] as f64) * age_w[4],
    ];
    d[age_idx] = allocate_capped_integer(actual, age_marg, &age_eff);

    for a_b in 0..5 {
        let count_a = d[age_idx][a_b];
        if count_a == 0 {
            continue;
        }
        let caps = extract_pair_row(grid, age_idx, a_b, health_idx);
        let hw = [
            (caps[0] as f64) * health_w[0],
            (caps[1] as f64) * health_w[1],
            (caps[2] as f64) * health_w[2],
            (caps[3] as f64) * health_w[3],
            (caps[4] as f64) * health_w[4],
        ];
        let moved_h = allocate_capped_integer(count_a, &caps[..5], &hw);
        for h in 0..5 {
            d[health_idx][h] += moved_h[h];
        }
    }

    for z_idx in 0..COHORT_AXIS_COUNT {
        if z_idx == age_idx || z_idx == health_idx {
            continue;
        }
        let z_len = COHORT_AXIS_BUCKETS[z_idx];
        let w_age = compute_induced_weights(grid, age_idx, &d[age_idx], z_idx);
        let w_health = compute_induced_weights(grid, health_idx, &d[health_idx], z_idx);
        let mut combined = [0.0_f64; MAX_BUCKETS];
        for z in 0..z_len {
            combined[z] = 0.5 * (w_age[z] + w_health[z]);
        }
        let z_marg = &grid.cells[MARGINAL_OFFSETS[z_idx]..MARGINAL_OFFSETS[z_idx] + z_len];
        d[z_idx] = allocate_capped_integer(actual, z_marg, &combined[..z_len]);
    }
    d
}

pub(super) fn build_proportional_removal_marginals(
    grid: &CohortGrid,
    actual: u64,
) -> [[u64; MAX_BUCKETS]; COHORT_AXIS_COUNT] {
    let mut d = [[0u64; MAX_BUCKETS]; COHORT_AXIS_COUNT];
    for a in 0..COHORT_AXIS_COUNT {
        let len = COHORT_AXIS_BUCKETS[a];
        let marg = &grid.cells[MARGINAL_OFFSETS[a]..MARGINAL_OFFSETS[a] + len];
        let mut w = [0.0_f64; MAX_BUCKETS];
        for i in 0..len {
            w[i] = marg[i] as f64;
        }
        d[a] = allocate_capped_integer(actual, marg, &w[..len]);
    }
    d
}
