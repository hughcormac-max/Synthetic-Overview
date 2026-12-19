//! Exact 0-drift integer `CohortGrid` transitions: single-axis transfers, births,
//! bounded integer max-flow deaths, and derived demographic readouts.

use crate::types::SimError;

use super::alloc::{
    MAX_BUCKETS, allocate_capped_integer, apply_pair_transfer,
    build_proportional_removal_marginals, build_weighted_removal_marginals, caps_to_f64,
    compute_induced_weights, extract_pair_row,
};
use super::clique::{peel_clique_removals, rebuild_pairs_from_remaining_marginals};
use super::cohort_grid::{
    COHORT_ACTIVE_CELLS, COHORT_AXIS_BUCKETS, COHORT_AXIS_COUNT, CohortAxis, CohortGrid,
    EmploymentStatus, MARGINAL_OFFSETS,
};
use super::max_flow::try_all_pair_flows;

/// Representative wealth tier values for 5-bucket discrete Gini calculation.
const WEALTH_TIER_VALUES: [f64; 5] = [1.0, 2.5, 5.0, 10.0, 25.0];

impl CohortGrid {
    /// Transfers up to `delta_n` people from `from_bucket` to `to_bucket` along `axis`
    /// with exact 0-drift across `marginal[axis]` and all 9 connected pair matrices,
    /// leaving all 36 non-`axis` pair matrices untouched.
    pub fn transfer_along_axis(
        &mut self,
        axis: CohortAxis,
        from_bucket: usize,
        to_bucket: usize,
        delta_n: u64,
        cond: Option<(CohortAxis, &[f64])>,
    ) -> Result<u64, SimError> {
        validate_transfer_args(axis, from_bucket, to_bucket, cond)?;
        if from_bucket == to_bucket || delta_n == 0 {
            return Ok(0);
        }

        let a_idx = axis.index();
        let actual = delta_n.min(self.cells[MARGINAL_OFFSETS[a_idx] + from_bucket]);
        if actual == 0 {
            return Ok(0);
        }

        let mut cond_moved = [0u64; MAX_BUCKETS];
        if let Some((cond_axis, cond_w)) = cond {
            let c_idx = cond_axis.index();
            let c_len = COHORT_AXIS_BUCKETS[c_idx];
            let caps = extract_pair_row(self, a_idx, from_bucket, c_idx);
            let mut weights = [0.0_f64; MAX_BUCKETS];
            for z in 0..c_len {
                weights[z] = (caps[z] as f64) * cond_w[z];
            }
            cond_moved = allocate_capped_integer(actual, &caps[..c_len], &weights[..c_len]);
            apply_pair_transfer(self, a_idx, from_bucket, to_bucket, c_idx, &cond_moved);
        }

        for (z_idx, &z_len) in COHORT_AXIS_BUCKETS.iter().enumerate() {
            if z_idx == a_idx || cond.is_some_and(|(ca, _)| ca.index() == z_idx) {
                continue;
            }
            let caps = extract_pair_row(self, a_idx, from_bucket, z_idx);
            let weights = match cond {
                Some((ca, _)) => compute_induced_weights(self, ca.index(), &cond_moved, z_idx),
                None => caps_to_f64(&caps, z_len),
            };
            let moved = allocate_capped_integer(actual, &caps[..z_len], &weights[..z_len]);
            apply_pair_transfer(self, a_idx, from_bucket, to_bucket, z_idx, &moved);
        }

        let m_base = MARGINAL_OFFSETS[a_idx];
        self.cells[m_base + from_bucket] -= actual;
        self.cells[m_base + to_bucket] += actual;
        Ok(actual)
    }

    /// Adds `count` exact grains with 0-drift via a delta grid and `add_assign_exact`.
    /// Skips delta-grid heap allocation when `count == 0`.
    pub fn add_grains_exact(
        &mut self,
        count: u64,
        marginals: &[&[f64]; COHORT_AXIS_COUNT],
    ) -> Result<(), SimError> {
        for axis_idx in 0..COHORT_AXIS_COUNT {
            if marginals[axis_idx].len() != COHORT_AXIS_BUCKETS[axis_idx] {
                return Err(SimError::InvalidCohortAxis("marginal length mismatch"));
            }
            validate_positive_weights(marginals[axis_idx], "cohort_birth_weight")?;
        }
        if count == 0 {
            return Ok(());
        }
        let delta = Self::seed_from_marginals_product(count, marginals)?;
        self.add_assign_exact(&delta);
        Ok(())
    }

    /// Removes up to `count` grains with exact 0-drift across all 45 pair matrices using
    /// stack-allocated bounded integer max-flow and proportional/clique fallbacks.
    pub fn remove_grains_exact(
        &mut self,
        count: u64,
        age_weights: &[f64; 5],
        health_weights: &[f64; 5],
    ) -> Result<u64, SimError> {
        validate_positive_weights(age_weights, "death_age_weight")?;
        validate_positive_weights(health_weights, "death_health_weight")?;

        let total = self.cells[0];
        let actual = count.min(total);
        if actual == 0 {
            return Ok(0);
        }
        if actual == total {
            self.cells[..COHORT_ACTIVE_CELLS].fill(0);
            return Ok(total);
        }

        let mut delta_cells = [0u64; COHORT_ACTIVE_CELLS];
        let weighted_d = build_weighted_removal_marginals(self, actual, age_weights, health_weights);
        if try_all_pair_flows(self, actual, &weighted_d, &mut delta_cells) {
            subtract_active_cells(self, &delta_cells);
            return Ok(actual);
        }

        let prop_d = build_proportional_removal_marginals(self, actual);
        if try_all_pair_flows(self, actual, &prop_d, &mut delta_cells) {
            subtract_active_cells(self, &delta_cells);
            return Ok(actual);
        }

        let peeled = peel_clique_removals(self, actual, age_weights, health_weights);
        let leftover = actual - peeled;
        if leftover > 0 {
            reproject_leftover(self, leftover);
        }
        Ok(actual)
    }

    /// Derived labor-force unemployment rate: `Unemployed / max(1, Employed + Unemployed)`.
    pub fn derived_unemployment_rate(&self) -> f64 {
        let emp = self.marginal(CohortAxis::EmploymentStatus);
        let unemployed = emp[EmploymentStatus::Unemployed as usize];
        let employed = emp[EmploymentStatus::Employed as usize];
        let labor_force = unemployed + employed;
        if labor_force == 0 {
            return 0.0;
        }
        (unemployed as f64) / (labor_force as f64)
    }

    /// Derived normalized mean bucket score in `[0.0, 1.0]` for `axis`.
    pub fn derived_mean_axis_score(&self, axis: CohortAxis) -> f32 {
        let total = self.cells[0];
        let k = axis.bucket_count();
        if total == 0 || k <= 1 {
            return 0.0;
        }
        let marg = self.marginal(axis);
        let denom = (k - 1) as f64;
        let weighted_sum: f64 = marg
            .iter()
            .enumerate()
            .map(|(i, &c)| (c as f64) * (i as f64 / denom))
            .sum();
        (weighted_sum / (total as f64)).clamp(0.0, 1.0) as f32
    }

    /// Derived discrete Gini inequality coefficient in `[0.0, 1.0]` over `Wealth` buckets.
    pub fn derived_gini_inequality(&self) -> f32 {
        let total = self.cells[0];
        if total == 0 {
            return 0.0;
        }
        let wealth = self.marginal(CohortAxis::Wealth);
        let total_wealth: f64 = wealth
            .iter()
            .enumerate()
            .map(|(i, &c)| (c as f64) * WEALTH_TIER_VALUES[i])
            .sum();
        if total_wealth <= 0.0 {
            return 0.0;
        }

        let mut abs_diff_sum = 0.0_f64;
        for i in 0..5 {
            let ci = wealth[i] as f64;
            for j in (i + 1)..5 {
                let diff = (WEALTH_TIER_VALUES[j] - WEALTH_TIER_VALUES[i]).abs();
                abs_diff_sum += 2.0 * ci * (wealth[j] as f64) * diff;
            }
        }
        (abs_diff_sum / (2.0 * (total as f64) * total_wealth)).clamp(0.0, 1.0) as f32
    }
}

fn reproject_leftover(grid: &mut CohortGrid, leftover: u64) {
    let rem_d = build_proportional_removal_marginals(grid, leftover);
    let mut rem_marg = [[0u64; MAX_BUCKETS]; COHORT_AXIS_COUNT];
    for a in 0..COHORT_AXIS_COUNT {
        let k = COHORT_AXIS_BUCKETS[a];
        let start = MARGINAL_OFFSETS[a];
        for i in 0..k {
            rem_marg[a][i] = grid.cells[start + i] - rem_d[a][i];
        }
    }
    let new_total = grid.cells[0] - leftover;
    rebuild_pairs_from_remaining_marginals(grid, new_total, &rem_marg);
}

fn validate_transfer_args(
    axis: CohortAxis,
    from_bucket: usize,
    to_bucket: usize,
    cond: Option<(CohortAxis, &[f64])>,
) -> Result<(), SimError> {
    let k = axis.bucket_count();
    if from_bucket >= k || to_bucket >= k {
        return Err(SimError::InvalidCohortAxis("transfer bucket out of range"));
    }
    if let Some((cond_axis, weights)) = cond {
        if cond_axis == axis {
            return Err(SimError::InvalidCohortAxis(
                "conditioning axis matches transfer axis",
            ));
        }
        if weights.len() != cond_axis.bucket_count() {
            return Err(SimError::InvalidCohortAxis(
                "conditioning weight length mismatch",
            ));
        }
        if weights.iter().any(|w| !w.is_finite() || *w < 0.0) {
            return Err(SimError::NegativeOrNonFiniteValue("transfer_cond_weight"));
        }
    }
    Ok(())
}

fn validate_positive_weights(weights: &[f64], label: &'static str) -> Result<(), SimError> {
    if weights.iter().any(|w| !w.is_finite() || *w < 0.0) {
        return Err(SimError::NegativeOrNonFiniteValue(label));
    }
    if weights.iter().copied().sum::<f64>() <= 0.0 {
        return Err(SimError::InvalidCohortAxis("weights sum to zero"));
    }
    Ok(())
}

fn subtract_active_cells(grid: &mut CohortGrid, delta: &[u64; COHORT_ACTIVE_CELLS]) {
    for (cell, &d) in grid.cells.iter_mut().zip(delta.iter()) {
        *cell -= d;
    }
}
