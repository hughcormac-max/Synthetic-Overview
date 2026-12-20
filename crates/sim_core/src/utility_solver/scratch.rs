//! Reusable scratch buffers eliminating per-hour heap allocations in `step_hourly_utilities`.

use std::collections::HashMap;
use std::ops::Range;

use bevy_ecs::prelude::Resource;

use crate::neumaier::NeumaierSum;
use crate::resources::CommodityId;
use crate::types::{AssetPresetId, AstroNodeId};
use crate::utility::{UtilityPresetSpec, UtilitySolverConfig};
use crate::utility_solver::dsu::{FuelMap, SparseDsu};
use crate::utility_solver::types::{GridBuild, NodeFuel, NodeWork, StackWork};

const MAX_DENSE_PRESET_ID: usize = 4_096;

/// Reusable dense sparse-reset scratch buffers for Pass 2 (Compute).
#[derive(Debug, Default)]
pub(super) struct ComputeScratch {
    pub public_stacks: Vec<usize>,
    pub failover_demands: Vec<(usize, usize)>,
    pub pub_roots: Vec<u32>,
    pub pub_roots_touched: Vec<usize>,
    pub pub_edge_cap: Vec<f64>,
    pub pub_edge_cap_touched: Vec<usize>,
    pub rem_exp: Vec<f64>,
    pub rem_imp: Vec<f64>,
    pub rem_bw_touched: Vec<usize>,
    pub gw_by_pub: Vec<usize>,
    pub gw_by_pub_touched: Vec<usize>,
    pub comp_gw: Vec<usize>,
    pub comp_gw_touched: Vec<usize>,
    pub priv_touched: Vec<usize>,
    pub match_dem_raw: Vec<f64>,
    pub match_dem_eff: Vec<f64>,
    pub match_dem_touched: Vec<usize>,
    pub match_sup_raw: Vec<f64>,
    pub match_sup_eff: Vec<f64>,
    pub match_sup_touched: Vec<usize>,
    pub pub_comp_map: Vec<u32>,
    pub pub_comp_roots: Vec<u32>,
    pub pub_comp_dem_counts: Vec<usize>,
    pub pub_comp_sup_counts: Vec<usize>,
    pub pub_comp_dem_ranges: Vec<(usize, usize)>,
    pub pub_comp_sup_ranges: Vec<(usize, usize)>,
    pub pub_comp_cursor: Vec<usize>,
    pub pub_stack_tags: Vec<(usize, usize, u32, u8)>,
}

impl ComputeScratch {
    pub fn ensure_len(&mut self, n: usize) {
        if self.pub_roots.len() < n {
            self.pub_roots.resize(n, u32::MAX);
            self.pub_edge_cap.resize(n, 0.0);
            self.rem_exp.resize(n, 0.0);
            self.rem_imp.resize(n, 0.0);
            self.gw_by_pub.resize(n, usize::MAX);
            self.comp_gw.resize(n, usize::MAX);
            self.match_dem_raw.resize(n, 0.0);
            self.match_dem_eff.resize(n, 0.0);
            self.match_sup_raw.resize(n, 0.0);
            self.match_sup_eff.resize(n, 0.0);
            self.pub_comp_map.resize(n, u32::MAX);
        }
    }

    #[inline]
    pub fn add_pub_edge_cap(&mut self, node: usize, cap: f64) {
        if self.pub_edge_cap[node] == 0.0 {
            self.pub_edge_cap_touched.push(node);
        }
        self.pub_edge_cap[node] += cap;
    }

    #[inline]
    pub fn mark_pub_active(&mut self, node: usize) {
        if self.pub_roots[node] == u32::MAX {
            self.pub_roots[node] = 0;
            self.pub_roots_touched.push(node);
        }
    }

    #[inline]
    pub fn add_rem_exp(&mut self, node: usize, cap: f64) {
        if cap <= 0.0 {
            return;
        }
        if self.rem_exp[node] == 0.0 {
            self.rem_bw_touched.push(node);
        }
        self.rem_exp[node] += cap;
    }

    pub fn mirror_exp_to_imp(&mut self) {
        for &u in &self.rem_bw_touched {
            self.rem_imp[u] = self.rem_exp[u];
        }
    }

    pub fn reset_rem_bw(&mut self) {
        for u in self.rem_bw_touched.drain(..) {
            self.rem_exp[u] = 0.0;
            self.rem_imp[u] = 0.0;
        }
    }

    pub fn reset_private_gw(&mut self) {
        for u in self.gw_by_pub_touched.drain(..) {
            self.gw_by_pub[u] = usize::MAX;
        }
        for u in self.comp_gw_touched.drain(..) {
            self.comp_gw[u] = usize::MAX;
        }
        self.priv_touched.clear();
    }

    pub fn reset_public_web(&mut self) {
        for u in self.pub_roots_touched.drain(..) {
            self.pub_roots[u] = u32::MAX;
        }
        for u in self.pub_edge_cap_touched.drain(..) {
            self.pub_edge_cap[u] = 0.0;
        }
    }

    #[inline]
    pub fn intern_pub_comp(&mut self, root: u32) -> usize {
        let r = root as usize;
        let cur = self.pub_comp_map[r];
        if cur == u32::MAX {
            let local = self.pub_comp_roots.len();
            self.pub_comp_map[r] = local as u32;
            self.pub_comp_roots.push(root);
            self.pub_comp_dem_counts.push(0);
            self.pub_comp_sup_counts.push(0);
            local
        } else {
            cur as usize
        }
    }

    pub fn reset_pub_comps(&mut self) {
        for root in self.pub_comp_roots.drain(..) {
            self.pub_comp_map[root as usize] = u32::MAX;
        }
        self.pub_comp_dem_counts.clear();
        self.pub_comp_sup_counts.clear();
    }
}

/// Reusable scratch resource avoiding per-hour heap allocations on 32k Earth ticks.
#[derive(Resource, Debug, Default)]
pub(crate) struct UtilitySolverScratch {
    pub body_nodes: HashMap<AstroNodeId, Vec<NodeWork>>,
    pub body_fuel: HashMap<AstroNodeId, Vec<NodeFuel>>,
    pub node_fuel_mask: HashMap<AstroNodeId, Vec<u8>>,
    pub fuel_mask_touched: Vec<(AstroNodeId, usize)>,
    pub coastal_cache: HashMap<AstroNodeId, Vec<u8>>,
    pub stacks: Vec<StackWork>,
    pub stack_node_idx: Vec<u32>,
    pub stack_grid_local: Vec<u32>,
    pub stack_id_to_work: Vec<u32>,
    pub stack_id_dense: bool,
    pub stack_id_identity: bool,
    pub preset_specs: Vec<UtilityPresetSpec>,
    pub preset_idx_lut: Vec<u16>,
    pub preset_idx_map: HashMap<AssetPresetId, u16>,
    pub preset_lut_dense: bool,
    pub fuel_map: FuelMap,
    pub fuel_pool_overflow: HashMap<(AstroNodeId, usize, CommodityId), f64>,
    pub fuel_burned_overflow: HashMap<(AstroNodeId, usize, CommodityId), f64>,
    pub fuel_burned_acc: [NeumaierSum; 4],
    pub dsu: SparseDsu,
    pub active_power_bits: Vec<u64>,
    pub node_grid_local: Vec<u32>,
    pub grid_builds: Vec<GridBuild>,
    pub grid_stack_indices: Vec<usize>,
    pub grid_edge_indices: Vec<usize>,
    pub edge_grid_local: Vec<u32>,
    pub flow_node_global: Vec<u32>,
    pub flow_global_to_local: Vec<u32>,
    pub flow_diag: Vec<f64>,
    pub flow_rhs: Vec<f64>,
    pub flow_x: Vec<f64>,
    pub flow_r: Vec<f64>,
    pub flow_z: Vec<f64>,
    pub flow_p: Vec<f64>,
    pub flow_ap: Vec<f64>,
    pub root_to_local: Vec<u32>,
    pub root_to_local_touched: Vec<u32>,
    pub grid_seen_node: Vec<usize>,
    pub grid_write_cursor: Vec<usize>,
    pub grid_dispatch_stacks: [Vec<usize>; 5],
    pub grid_storage_stacks: Vec<usize>,
    pub dispatch_caps: Vec<(usize, f64)>,
    pub charge_caps: Vec<(usize, f64, f64, f64)>,
    pub node_cap_sum: Vec<f64>,
    pub node_cap_touched: Vec<usize>,
    pub grid_f: Vec<f32>,
    pub pub_comp_dem_entries: Vec<(usize, usize)>,
    pub pub_comp_sup_entries: Vec<(usize, usize)>,
    pub comp: ComputeScratch,
}

impl UtilitySolverScratch {
    pub fn begin_step(&mut self, config: &UtilitySolverConfig) {
        self.stacks.clear();
        self.stack_node_idx.clear();
        self.dsu.reset_touched();
        for (bid, idx) in self.fuel_mask_touched.drain(..) {
            if let Some(v) = self.node_fuel_mask.get_mut(&bid)
                && idx < v.len()
            {
                v[idx] = 0;
            }
        }
        self.fuel_map.rebuild(&config.fuel_specs);
        self.fuel_pool_overflow.clear();
        self.fuel_burned_overflow.clear();
        self.fuel_burned_acc = [NeumaierSum::new(); 4];
        self.rebuild_preset_table(config);
    }

    fn rebuild_preset_table(&mut self, config: &UtilitySolverConfig) {
        self.preset_specs.clear();
        self.preset_idx_map.clear();
        let Some(max_id) = config.presets.keys().map(|k| k.0 as usize).max() else {
            self.preset_idx_lut.clear();
            self.preset_lut_dense = true;
            return;
        };
        if max_id <= MAX_DENSE_PRESET_ID {
            let target_len = max_id + 1;
            if self.preset_idx_lut.len() < target_len {
                self.preset_idx_lut.resize(target_len, u16::MAX);
            }
            self.preset_idx_lut[..target_len].fill(u16::MAX);
            for (&pid, &spec) in &config.presets {
                let idx = self.preset_specs.len() as u16;
                self.preset_specs.push(spec);
                self.preset_idx_lut[pid.0 as usize] = idx;
            }
            self.preset_lut_dense = true;
        } else {
            self.preset_idx_lut.clear();
            for (&pid, &spec) in &config.presets {
                let idx = self.preset_specs.len() as u16;
                self.preset_specs.push(spec);
                self.preset_idx_map.insert(pid, idx);
            }
            self.preset_lut_dense = false;
        }
    }

    #[inline]
    pub fn lookup_preset_idx(&self, pid: AssetPresetId) -> Option<u16> {
        if self.preset_lut_dense {
            let v = self.preset_idx_lut.get(pid.0 as usize).copied().unwrap_or(u16::MAX);
            (v != u16::MAX).then_some(v)
        } else {
            self.preset_idx_map.get(&pid).copied()
        }
    }

    pub fn ensure_power_scratch(&mut self, n: usize) {
        let words = n.div_ceil(64);
        if self.active_power_bits.len() < words {
            self.active_power_bits.resize(words, 0);
        }
        if self.node_grid_local.len() < n {
            self.node_grid_local.resize(n, u32::MAX);
        }
        if self.root_to_local.len() < n {
            self.root_to_local.resize(n, u32::MAX);
        }
        if self.node_cap_sum.len() < n {
            self.node_cap_sum.resize(n, 0.0);
        }
        if self.flow_global_to_local.len() < n {
            self.flow_global_to_local.resize(n, u32::MAX);
        }
    }

    /// Returns the contiguous slice range in `self.stacks` belonging to `body_id`.
    pub fn body_stack_range(&self, body_id: AstroNodeId) -> Range<usize> {
        let start = self.stacks.partition_point(|s| s.body_id < body_id);
        let end = start + self.stacks[start..].partition_point(|s| s.body_id == body_id);
        start..end
    }
}
