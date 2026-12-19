//! Exact 10-Set (`[3, 8, 5, 5, 5, 5, 5, 5, 5, 3]`), 45-Pair Matrix `CohortGrid`
//! (`[u64; 1128]` = `9,024` bytes, 64-byte cache-line aligned).

use serde::{Deserialize, Serialize};

use crate::types::SimError;

/// Number of demographic axes in `CohortGrid`.
pub const COHORT_AXIS_COUNT: usize = 10;

/// Number of unique unordered axis pairs `C(10, 2) = 45`.
pub const COHORT_PAIR_COUNT: usize = 45;

/// Total active cells before cache-line padding: `1` total + `49` marginals + `1,072` pair cells.
pub const COHORT_ACTIVE_CELLS: usize = 1_122;

/// Padded array length (`1,128 * 8 = 9,024` bytes, exact multiple of 64-byte cache lines).
pub const COHORT_GRID_LEN: usize = 1_128;

/// Bucket counts for each of the 10 canonical axes.
pub const COHORT_AXIS_BUCKETS: [usize; COHORT_AXIS_COUNT] = [3, 8, 5, 5, 5, 5, 5, 5, 5, 3];

/// The `10` canonical demographic axes of `CohortGrid`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum CohortAxis {
    EmploymentStatus = 0,
    Sector = 1,
    Qualification = 2,
    Education = 3,
    Wealth = 4,
    CivicAttitude = 5,
    Health = 6,
    AgeBracket = 7,
    LegalStatus = 8,
    CulturalIntegration = 9,
}

impl CohortAxis {
    pub const ALL: [Self; COHORT_AXIS_COUNT] = [
        Self::EmploymentStatus,
        Self::Sector,
        Self::Qualification,
        Self::Education,
        Self::Wealth,
        Self::CivicAttitude,
        Self::Health,
        Self::AgeBracket,
        Self::LegalStatus,
        Self::CulturalIntegration,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn bucket_count(self) -> usize {
        COHORT_AXIS_BUCKETS[self.index()]
    }
}

/// Axis 0 (`EmploymentStatus`, 3 buckets).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum EmploymentStatus {
    Unemployed = 0,
    Employed = 1,
    Dependent = 2,
}

/// Axis 1 (`Sector`, 8 buckets).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum Sector {
    Agrarian = 0,
    Extractive = 1,
    Industrial = 2,
    Logistics = 3,
    Civic = 4,
    Corporate = 5,
    Scientific = 6,
    Military = 7,
}

impl Sector {
    pub const COUNT: usize = 8;

    pub const ALL: [Self; Self::COUNT] = [
        Self::Agrarian,
        Self::Extractive,
        Self::Industrial,
        Self::Logistics,
        Self::Civic,
        Self::Corporate,
        Self::Scientific,
        Self::Military,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }
}

/// Axis 2 (`Qualification`, 5 buckets).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum Qualification {
    Unskilled = 0,
    Operative = 1,
    Technician = 2,
    Specialist = 3,
    Apex = 4,
}

impl Qualification {
    pub const COUNT: usize = 5;

    pub const ALL: [Self; Self::COUNT] = [
        Self::Unskilled,
        Self::Operative,
        Self::Technician,
        Self::Specialist,
        Self::Apex,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }
}

const fn compute_marginal_offsets() -> [usize; COHORT_AXIS_COUNT] {
    let mut offsets = [0usize; COHORT_AXIS_COUNT];
    let mut cursor = 1usize;
    let mut i = 0usize;
    while i < COHORT_AXIS_COUNT {
        offsets[i] = cursor;
        cursor += COHORT_AXIS_BUCKETS[i];
        i += 1;
    }
    offsets
}

const fn compute_pair_offsets() -> [[usize; COHORT_AXIS_COUNT]; COHORT_AXIS_COUNT] {
    let mut offsets = [[0usize; COHORT_AXIS_COUNT]; COHORT_AXIS_COUNT];
    let mut cursor = 50usize;
    let mut a = 0usize;
    while a < COHORT_AXIS_COUNT {
        let mut b = a + 1;
        while b < COHORT_AXIS_COUNT {
            offsets[a][b] = cursor;
            cursor += COHORT_AXIS_BUCKETS[a] * COHORT_AXIS_BUCKETS[b];
            b += 1;
        }
        a += 1;
    }
    offsets
}

/// Starting offset in `CohortGrid.cells` for each axis's 1D marginal slice.
pub const MARGINAL_OFFSETS: [usize; COHORT_AXIS_COUNT] = compute_marginal_offsets();

/// Starting offset in `CohortGrid.cells` for each upper-triangular pair matrix `(a < b)`.
pub const PAIR_OFFSETS: [[usize; COHORT_AXIS_COUNT]; COHORT_AXIS_COUNT] = compute_pair_offsets();

/// Node-Primary demographic grid (`1` integer unit = `1` actual human being).
///
/// Exact size is `9,024` bytes (`[u64; 1128]`), aligned to `64` bytes.
#[repr(C, align(64))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CohortGrid {
    pub cells: [u64; COHORT_GRID_LEN],
}

impl CohortGrid {
    /// Allocates a zero-initialized `CohortGrid` directly on the heap.
    pub fn boxed_zero() -> Box<Self> {
        Box::new(Self {
            cells: [0u64; COHORT_GRID_LEN],
        })
    }

    /// Returns exact total human headcount (`cells[0]`).
    pub const fn total_headcount(&self) -> u64 {
        self.cells[0]
    }

    /// Returns the immutable 1D marginal slice for `axis`.
    pub fn marginal(&self, axis: CohortAxis) -> &[u64] {
        let start = MARGINAL_OFFSETS[axis.index()];
        let end = start + axis.bucket_count();
        &self.cells[start..end]
    }

    /// Returns the pair matrix cell count for `(a = i, b = j)`.
    pub fn pair_cell(&self, a: CohortAxis, i: usize, b: CohortAxis, j: usize) -> u64 {
        assert!(a != b, "pair_cell requires distinct axes");
        let (lo, lo_i, hi, hi_j) = if a.index() < b.index() {
            (a.index(), i, b.index(), j)
        } else {
            (b.index(), j, a.index(), i)
        };
        let cols = COHORT_AXIS_BUCKETS[hi];
        let offset = PAIR_OFFSETS[lo][hi] + lo_i * cols + hi_j;
        self.cells[offset]
    }

    /// Exact element-wise additive merge used for `Nation-Org` demographic roll-ups.
    pub fn add_assign_exact(&mut self, other: &Self) {
        for idx in 0..COHORT_ACTIVE_CELLS {
            self.cells[idx] = self.cells[idx]
                .checked_add(other.cells[idx])
                .expect("CohortGrid headcount overflow");
        }
    }

    /// Seeds a 0-drift `CohortGrid` from 10 marginal weight distributions using
    /// largest-remainder rounding for 1D marginals and remaining-capacity rounding for pairs.
    pub fn seed_from_marginals_product(
        total: u64,
        marginals: &[&[f64]; COHORT_AXIS_COUNT],
    ) -> Result<Box<Self>, SimError> {
        let mut grid = Self::boxed_zero();
        grid.cells[0] = total;

        let mut int_marginals: Vec<Vec<u64>> = Vec::with_capacity(COHORT_AXIS_COUNT);
        for axis_idx in 0..COHORT_AXIS_COUNT {
            let expected = COHORT_AXIS_BUCKETS[axis_idx];
            let weights = marginals[axis_idx];
            if weights.len() != expected {
                return Err(SimError::InvalidCohortAxis("marginal length mismatch"));
            }
            let counts = allocate_largest_remainder(total, weights)?;
            let start = MARGINAL_OFFSETS[axis_idx];
            grid.cells[start..start + expected].copy_from_slice(&counts);
            int_marginals.push(counts);
        }

        for a in 0..COHORT_AXIS_COUNT {
            for b in (a + 1)..COHORT_AXIS_COUNT {
                fill_pair_matrix(&mut grid, total, a, b, &int_marginals[a], &int_marginals[b]);
            }
        }

        grid.validate_invariants()?;
        Ok(grid)
    }

    /// Validates all 10 marginals, all 45 pair matrices, and zeroed trailing padding.
    pub fn validate_invariants(&self) -> Result<(), SimError> {
        let total = self.cells[0];
        for axis in CohortAxis::ALL {
            let sum: u64 = self.marginal(axis).iter().copied().sum();
            if sum != total {
                return Err(SimError::CohortInvariantViolation("marginal sum != total"));
            }
        }

        for a in 0..COHORT_AXIS_COUNT {
            for b in (a + 1)..COHORT_AXIS_COUNT {
                self.validate_pair_matrix(a, b)?;
            }
        }

        if self.cells[COHORT_ACTIVE_CELLS..].iter().any(|&v| v != 0) {
            return Err(SimError::CohortInvariantViolation("non-zero padding bytes"));
        }
        Ok(())
    }

    fn validate_pair_matrix(&self, a: usize, b: usize) -> Result<(), SimError> {
        let rows = COHORT_AXIS_BUCKETS[a];
        let cols = COHORT_AXIS_BUCKETS[b];
        let base = PAIR_OFFSETS[a][b];
        let marg_a = &self.cells[MARGINAL_OFFSETS[a]..MARGINAL_OFFSETS[a] + rows];
        let marg_b = &self.cells[MARGINAL_OFFSETS[b]..MARGINAL_OFFSETS[b] + cols];

        for (i, &expected_row) in marg_a.iter().enumerate() {
            let row_slice = &self.cells[base + i * cols..base + (i + 1) * cols];
            let row_sum: u64 = row_slice.iter().copied().sum();
            if row_sum != expected_row {
                return Err(SimError::CohortInvariantViolation("pair row sum != marginal"));
            }
        }

        for (j, &expected_col) in marg_b.iter().enumerate() {
            let mut col_sum = 0u64;
            for i in 0..rows {
                col_sum += self.cells[base + i * cols + j];
            }
            if col_sum != expected_col {
                return Err(SimError::CohortInvariantViolation("pair col sum != marginal"));
            }
        }
        Ok(())
    }
}

fn allocate_largest_remainder(total: u64, weights: &[f64]) -> Result<Vec<u64>, SimError> {
    if weights.iter().any(|w| !w.is_finite() || *w < 0.0) {
        return Err(SimError::NegativeOrNonFiniteValue("cohort_marginal_weight"));
    }
    let weight_sum: f64 = weights.iter().copied().sum();
    if weight_sum <= 0.0 {
        return Err(SimError::InvalidCohortAxis("marginal weights sum to zero"));
    }
    if total == 0 {
        return Ok(vec![0u64; weights.len()]);
    }

    let mut counts = Vec::with_capacity(weights.len());
    let mut rems: Vec<(f64, usize)> = Vec::with_capacity(weights.len());
    let mut assigned = 0u64;

    for (idx, &w) in weights.iter().enumerate() {
        let exact = (total as f64) * (w / weight_sum);
        let floor_val = exact.floor() as u64;
        counts.push(floor_val);
        rems.push((exact - floor_val as f64, idx));
        assigned += floor_val;
    }

    rems.sort_by(|lhs, rhs| rhs.0.total_cmp(&lhs.0).then_with(|| lhs.1.cmp(&rhs.1)));
    let leftover = (total - assigned) as usize;
    for &(_, idx) in rems.iter().take(leftover) {
        counts[idx] += 1;
    }
    Ok(counts)
}

fn fill_pair_matrix(
    grid: &mut CohortGrid,
    total: u64,
    a: usize,
    b: usize,
    row_targets: &[u64],
    col_targets: &[u64],
) {
    let rows = row_targets.len();
    let cols = col_targets.len();
    let base = PAIR_OFFSETS[a][b];
    let mut rem_col = col_targets.to_vec();
    let mut rem_total = total;

    for (i, &row_need) in row_targets.iter().enumerate().take(rows.saturating_sub(1)) {
        let mut row_vals = vec![0u64; cols];
        let mut rems: Vec<(f64, usize)> = Vec::with_capacity(cols);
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
                rems.push((exact - floor_val as f64, j));
            }
        }

        rems.sort_by(|lhs, rhs| rhs.0.total_cmp(&lhs.0).then_with(|| lhs.1.cmp(&rhs.1)));
        let mut leftover = row_need - assigned;
        for &(_, j) in &rems {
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

    if let Some(last_row) = rows.checked_sub(1) {
        for (j, &val) in rem_col.iter().enumerate() {
            grid.cells[base + last_row * cols + j] = val;
        }
    }
}
