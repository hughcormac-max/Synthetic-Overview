//! Dense fuel-slot mapping and O(touched) sparse-reset Disjoint Set Union (DSU)
//! for `step_hourly_utilities`.

use crate::resources::CommodityId;
use crate::utility::{PowerSourceKind, UtilityFuelSpec};
use crate::utility_solver::types::power_source_index;

/// Dense mapping of up to 4 distinct fuel commodities and per-source fuel specs.
#[derive(Debug, Default)]
pub(super) struct FuelMap {
    pub count: usize,
    pub commodities: [Option<CommodityId>; 4],
    pub specs_by_source: [Option<UtilityFuelSpec>; 8],
    pub has_overflow: bool,
}

impl FuelMap {
    pub fn rebuild(&mut self, fuel_specs: &[UtilityFuelSpec]) {
        self.count = 0;
        self.commodities = [None; 4];
        self.specs_by_source = [None; 8];
        self.has_overflow = false;
        for &spec in fuel_specs {
            let idx = power_source_index(spec.source);
            if self.specs_by_source[idx].is_none() {
                self.specs_by_source[idx] = Some(spec);
            }
            if let Some(cid) = spec.fuel_commodity
                && self.slot(cid).is_none()
            {
                if self.count < 4 {
                    self.commodities[self.count] = Some(cid);
                    self.count += 1;
                } else {
                    self.has_overflow = true;
                }
            }
        }
    }

    #[inline]
    pub fn slot(&self, cid: CommodityId) -> Option<usize> {
        (0..self.count).find(|&i| self.commodities[i] == Some(cid))
    }

    #[inline]
    pub fn spec_for(&self, source: PowerSourceKind) -> Option<UtilityFuelSpec> {
        self.specs_by_source[power_source_index(source)]
    }
}

/// Disjoint-set union with O(touched) sparse reset so per-org/per-enclave solves stay O(active).
#[derive(Debug, Default)]
pub(super) struct SparseDsu {
    parent: Vec<u32>,
    touched: Vec<u32>,
}

impl SparseDsu {
    pub fn ensure_len(&mut self, len: usize) {
        if self.parent.len() < len {
            let old = self.parent.len();
            self.parent.reserve(len - old);
            for i in old..len {
                self.parent.push(i as u32);
            }
        }
    }

    pub fn reset_touched(&mut self) {
        for u in self.touched.drain(..) {
            self.parent[u as usize] = u;
        }
    }

    #[inline]
    pub fn find(&mut self, x: u32) -> u32 {
        let mut root = x;
        while self.parent[root as usize] != root {
            root = self.parent[root as usize];
        }
        let mut cur = x;
        while self.parent[cur as usize] != root {
            let next = self.parent[cur as usize];
            self.parent[cur as usize] = root;
            cur = next;
        }
        root
    }

    /// Unions `a` and `b`, deterministically keeping the smaller root index.
    #[inline]
    pub fn union(&mut self, a: u32, b: u32) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return;
        }
        let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
        self.touched.push(hi);
        self.parent[hi as usize] = lo;
    }
}
