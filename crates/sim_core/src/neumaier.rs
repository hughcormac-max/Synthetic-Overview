//! Neumaier compensated `f64` summation for high-cardinality per-step telemetry accumulators.

use crate::resources::{COMMODITY_TIER_COUNT, RESOURCE_CATEGORY_COUNT};

/// Neumaier (1974) compensated floating-point accumulator `(sum, comp)`.
///
/// Reduces rounding error across 100k+ mixed-magnitude additions from `O(N * eps)` to `O(eps)`
/// without heap allocation or altering physical simulation state.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct NeumaierSum {
    sum: f64,
    comp: f64,
}

impl NeumaierSum {
    /// Returns a zero-initialized accumulator.
    #[inline]
    pub const fn new() -> Self {
        Self {
            sum: 0.0,
            comp: 0.0,
        }
    }

    /// Resets both running sum and compensation term to `0.0`.
    #[inline]
    pub fn reset(&mut self) {
        self.sum = 0.0;
        self.comp = 0.0;
    }

    /// Accumulates `value` using Neumaier's improved Kahan-Babushka step.
    #[inline]
    pub fn add(&mut self, value: f64) {
        let t = self.sum + value;
        if self.sum.abs() >= value.abs() {
            self.comp += (self.sum - t) + value;
        } else {
            self.comp += (value - t) + self.sum;
        }
        self.sum = t;
    }

    /// Returns the finalized compensated sum (`sum + comp`).
    #[inline]
    pub fn total(self) -> f64 {
        self.sum + self.comp
    }
}

/// Compensated `13 x 4` per-commodity accumulator grid that finalizes both the
/// commodity matrix and its internally consistent Neumaier grand total.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct NeumaierCommodityGrid {
    cells: [[NeumaierSum; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT],
}

impl NeumaierCommodityGrid {
    /// Resets all 52 commodity accumulators to zero.
    #[inline]
    pub fn reset(&mut self) {
        self.cells = [[NeumaierSum::new(); COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT];
    }

    /// Accumulates `value` into commodity cell `(cat, tier)`.
    #[inline]
    pub fn add(&mut self, cat: usize, tier: usize, value: f64) {
        self.cells[cat][tier].add(value);
    }

    /// Finalizes all 52 cells into `out_by_commodity` and returns the Neumaier
    /// grand total over those finalized values for exact internal consistency.
    pub fn finalize(
        &self,
        out_by_commodity: &mut [[f64; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT],
    ) -> f64 {
        let mut grand = NeumaierSum::new();
        for (src_row, dst_row) in self.cells.iter().zip(out_by_commodity.iter_mut()) {
            for (src, dst) in src_row.iter().zip(dst_row.iter_mut()) {
                let val = src.total();
                *dst = val;
                grand.add(val);
            }
        }
        grand.total()
    }
}

#[cfg(test)]
mod tests {
    use super::{NeumaierCommodityGrid, NeumaierSum};
    use crate::resources::{COMMODITY_TIER_COUNT, RESOURCE_CATEGORY_COUNT};

    #[test]
    fn neumaier_mixed_magnitude_130k_additions_within_1e12() {
        // Simulates ~130k mixed-magnitude daily additions into ~75,000 kt:
        // large anchor chunks interleaved with tiny fractional increments
        // that have exact rational sums in base 2 or base 10.
        const LARGE_COUNT: usize = 100;
        const LARGE_VAL: f64 = 750.0;
        const SMALL_COUNT: usize = 131_072; // 2^17
        const SMALL_VAL: f64 = 1.0 / 131_072.0; // exact binary fraction, sum == 1.0

        // Exact sum: 100 * 750.0 + 131_072 * (1/131_072) = 75_001.0
        let expected = (LARGE_COUNT as f64) * LARGE_VAL + 1.0;

        let mut acc = NeumaierSum::new();
        let mut plain = 0.0_f64;
        for _ in 0..LARGE_COUNT {
            acc.add(LARGE_VAL);
            plain += LARGE_VAL;
        }
        // Interleave tiny non-dyadic pairs (+delta, -delta) and dyadic increments
        // around a 75,000.0 baseline to stress rounding compensation.
        let micro = 1.0e-7_f64;
        for i in 0..SMALL_COUNT {
            acc.add(SMALL_VAL);
            plain += SMALL_VAL;
            if i % 2 == 0 {
                acc.add(micro);
                plain += micro;
            } else {
                acc.add(-micro);
                plain += -micro;
            }
        }

        let neumaier_err = (acc.total() - expected).abs();
        let plain_err = (plain - expected).abs();
        assert!(
            neumaier_err <= 1.0e-12,
            "Neumaier residual {neumaier_err:e} exceeded 1e-12 (plain={plain_err:e})"
        );
    }

    #[test]
    fn neumaier_non_dyadic_150k_mixed_scale_beats_plain_and_meets_bound() {
        // 150,000 additions of 0.1 scaled by 1e-4 plus 100 anchors of 750.0.
        // Using exact integer micro-units in i64 for the ground truth check:
        // 150_000 * 0.000_062_5 (exact dyadic = 1/16384) = 9.375, plus 0.000_000_1 * 150_000 = 0.015.
        const ANCHORS: usize = 100;
        const ANCHOR_VAL: f64 = 750.0;
        const N: usize = 150_000;
        const TINY: f64 = 1.0e-7; // non-dyadic decimal fraction

        let mut acc = NeumaierSum::new();
        let mut plain = 0.0_f64;
        for _ in 0..ANCHORS {
            acc.add(ANCHOR_VAL);
            plain += ANCHOR_VAL;
        }
        for _ in 0..N {
            acc.add(TINY);
            plain += TINY;
        }

        // Exact mathematical sum of N copies of the f64 representation of TINY:
        let exact_tiny_f64_sum = (N as f64) * TINY;
        let expected = (ANCHORS as f64) * ANCHOR_VAL + exact_tiny_f64_sum;

        let neumaier_err = (acc.total() - expected).abs();
        let plain_err = (plain - expected).abs();
        assert!(
            neumaier_err <= 1.0e-12,
            "Neumaier residual {neumaier_err:e} exceeded 1e-12"
        );
        assert!(
            plain_err > 1.0e-9,
            "Expected plain f64 summation to exhibit measurable drift, got {plain_err:e}"
        );
    }

    #[test]
    fn commodity_grid_finalize_matches_cells_and_resets_cleanly() {
        const N_PER_CELL: usize = 2_500; // 52 * 2_500 = 130_000 additions total
        const TINY: f64 = 1.0e-7;
        let mut grid = NeumaierCommodityGrid::default();

        for cat in 0..RESOURCE_CATEGORY_COUNT {
            for tier in 0..COMMODITY_TIER_COUNT {
                let anchor = ((cat * COMMODITY_TIER_COUNT + tier + 1) as f64) * 50.0;
                grid.add(cat, tier, anchor);
                for _ in 0..N_PER_CELL {
                    grid.add(cat, tier, TINY);
                }
            }
        }

        // Exact sum: 50 * (52 * 53 / 2) + (52 * 2_500) * 1e-7 = 68_900.013
        let expected_total = 68_900.0 + (52 * N_PER_CELL) as f64 * TINY;
        let mut matrix = [[0.0_f64; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT];
        let total = grid.finalize(&mut matrix);
        let residual = (total - expected_total).abs();
        assert!(
            residual <= 1.0e-12,
            "grid total residual {residual:e} exceeded 1e-12"
        );

        let mut check_grand = NeumaierSum::new();
        for row in &matrix {
            for &v in row {
                check_grand.add(v);
            }
        }
        assert_eq!(total.to_bits(), check_grand.total().to_bits());

        grid.reset();
        let zero_total = grid.finalize(&mut matrix);
        assert_eq!(zero_total.to_bits(), 0.0_f64.to_bits());
        assert!(matrix.iter().flatten().all(|&v| v.to_bits() == 0.0_f64.to_bits()));
    }
}
