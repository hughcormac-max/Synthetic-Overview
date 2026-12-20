//! Compact O(1) Earth caches for signed power corridors, scarcity potentials, and recipe bitmasks.

use sim_core::{
    AssetOutput, AssetStack, COMMODITY_TIER_COUNT, CorridorId, EARTH_NODE_COUNT,
    EconomySolverConfig, PowerCorridorFlow, RESOURCE_CATEGORY_COUNT, ResourceCategory,
    StockpileGrid, SurfaceNodeId, preset_commodity_io,
};
use sim_data::EARTH_ID;

use crate::overlay_state::{PotentialMetric, TierFilter};

const RATIO_SCALE_U16: f64 = 4_096.0;
const RATIO_MIN_CLAMP: f64 = 1.0 / RATIO_SCALE_U16;
const RATIO_MAX_CLAMP: f64 = 15.99;

/// Cached Earth power transmission edge with signed hourly `flow_gw`.
///
/// Sign convention: `flow_gw > 0.0` flows `node_a -> node_b`; `flow_gw < 0.0` flows `node_b -> node_a`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CachedPowerEdge {
    pub corridor_id: CorridorId,
    pub node_a: u32,
    pub node_b: u32,
    pub flow_gw: f32,
    pub capacity_gw: f32,
    pub operational: bool,
}

/// Cached Earth power grid transmission edges updated from `UtilityStepTelemetry`.
#[derive(Debug, Clone, Default)]
pub struct PowerOverlayCache {
    pub edges: Vec<CachedPowerEdge>,
}

/// Copies Earth power corridor flows from `sim_core` into `out`, reusing capacity.
pub fn sync_earth_power_edges(flows: &[PowerCorridorFlow], out: &mut PowerOverlayCache) {
    out.edges.clear();
    for f in flows {
        if f.node_a.body_id != EARTH_ID || f.node_b.body_id != EARTH_ID {
            continue;
        }
        out.edges.push(CachedPowerEdge {
            corridor_id: f.corridor_id,
            node_a: f.node_a.node_index,
            node_b: f.node_b.node_index,
            flow_gw: f.flow_gw,
            capacity_gw: f.capacity_gw,
            operational: f.operational,
        });
    }
}

/// Fixed-point `u16` (`ratio * 4096.0`, `0` = inactive) per-node scarcity potential table.
#[derive(Debug, Clone, Default)]
pub struct NodePotentialTable {
    pub spot: Vec<[[u16; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT]>,
    pub pipeline: Vec<[[u16; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT]>,
}

impl NodePotentialTable {
    /// Ensures both tables cover `EARTH_NODE_COUNT` slots.
    pub fn ensure_earth_len(&mut self) {
        let len = EARTH_NODE_COUNT as usize;
        if self.spot.len() < len {
            self.spot.resize(len, [[0u16; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT]);
        }
        if self.pipeline.len() < len {
            self.pipeline.resize(len, [[0u16; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT]);
        }
    }

    /// Writes quantized `P_spot / P_base` and `P_pipeline / P_base` ratios for one Earth node.
    pub fn set_from_economy(
        &mut self,
        node_index: usize,
        grid: &StockpileGrid,
        p_base: &[[f64; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT],
    ) {
        let Some(spot_row) = self.spot.get_mut(node_index) else {
            return;
        };
        let Some(pipe_row) = self.pipeline.get_mut(node_index) else {
            return;
        };
        for ci in 0..RESOURCE_CATEGORY_COUNT {
            for ti in 0..COMMODITY_TIER_COUNT {
                let cell = grid.cells[ci][ti];
                if cell.max_cap_kt <= 1.0e-9 {
                    spot_row[ci][ti] = 0;
                    pipe_row[ci][ti] = 0;
                    continue;
                }
                let base = p_base[ci][ti].max(1.0e-6);
                spot_row[ci][ti] = quantize_ratio(cell.potential_spot / base);
                pipe_row[ci][ti] = quantize_ratio(cell.potential_pipeline / base);
            }
        }
    }

    /// Evaluates the geometric mean scarcity ratio for one node across ticked resources & tier.
    ///
    /// If all resource checkboxes are off, falls back to evaluating all 13 categories.
    pub fn evaluate_node_ratio(
        &self,
        node_index: usize,
        metric: PotentialMetric,
        resource_enabled: &[bool; RESOURCE_CATEGORY_COUNT],
        tier_filter: TierFilter,
    ) -> Option<f32> {
        let table = match metric {
            PotentialMetric::Spot => self.spot.get(node_index)?,
            PotentialMetric::Pipeline => self.pipeline.get(node_index)?,
        };
        let use_all = !resource_enabled.iter().any(|&v| v);
        let mut log_sum = 0.0_f64;
        let mut count = 0_u32;
        for ci in 0..RESOURCE_CATEGORY_COUNT {
            if !use_all && !resource_enabled[ci] {
                continue;
            }
            for (ti, tier) in sim_core::CommodityTier::ALL.into_iter().enumerate() {
                if !tier_filter.matches(tier) {
                    continue;
                }
                let q = table[ci][ti];
                if q > 0 {
                    let ratio = f64::from(q) / RATIO_SCALE_U16;
                    log_sum += ratio.ln();
                    count += 1;
                }
            }
        }
        if count == 0 {
            return None;
        }
        Some((log_sum / f64::from(count)).exp() as f32)
    }
}

#[inline]
fn quantize_ratio(ratio: f64) -> u16 {
    if !ratio.is_finite() || ratio <= 0.0 {
        return 0;
    }
    (ratio.clamp(RATIO_MIN_CLAMP, RATIO_MAX_CLAMP) * RATIO_SCALE_U16)
        .round()
        .clamp(1.0, f64::from(u16::MAX)) as u16
}

/// 13-bit per-node recipe production/consumption category masks for `Full Chain` tracing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NodeRecipeBitmask {
    pub produced_mask: u16,
    pub consumed_mask: u16,
}

/// Cached Earth `AssetStack` recipe category connectivity.
#[derive(Debug, Clone, Default)]
pub struct EarthRecipeCache {
    pub nodes: Vec<NodeRecipeBitmask>,
    pub category_inputs: [u16; RESOURCE_CATEGORY_COUNT],
    pub category_outputs: [u16; RESOURCE_CATEGORY_COUNT],
}

impl EarthRecipeCache {
    /// Returns `true` when `node_index` produces `cat`.
    pub fn node_produces(&self, node_index: u32, cat: ResourceCategory) -> bool {
        self.nodes
            .get(node_index as usize)
            .is_some_and(|m| (m.produced_mask & (1u16 << cat.index())) != 0)
    }

    /// Returns `true` when `node_index` consumes `cat`.
    pub fn node_consumes(&self, node_index: u32, cat: ResourceCategory) -> bool {
        self.nodes
            .get(node_index as usize)
            .is_some_and(|m| (m.consumed_mask & (1u16 << cat.index())) != 0)
    }
}

/// Populates `EarthRecipeCache` from `EconomySolverConfig` and live `AssetStack` components.
pub fn sync_earth_recipes<'a>(
    config: Option<&EconomySolverConfig>,
    stacks: impl Iterator<Item = &'a AssetStack>,
    out: &mut EarthRecipeCache,
) {
    let Some(cfg) = config else {
        out.nodes.clear();
        out.category_inputs = [0; RESOURCE_CATEGORY_COUNT];
        out.category_outputs = [0; RESOURCE_CATEGORY_COUNT];
        return;
    };
    let len = EARTH_NODE_COUNT as usize;
    if out.nodes.len() < len {
        out.nodes.resize(len, NodeRecipeBitmask::default());
    }
    out.nodes.fill(NodeRecipeBitmask::default());
    out.category_inputs = [0; RESOURCE_CATEGORY_COUNT];
    out.category_outputs = [0; RESOURCE_CATEGORY_COUNT];

    for spec in cfg.presets.values() {
        let (inputs, output) = preset_commodity_io(spec);
        let Some(out_cat) = output else {
            continue;
        };
        let out_bit = 1u16 << out_cat.index();
        for in_cat in inputs {
            let in_bit = 1u16 << in_cat.index();
            out.category_inputs[out_cat.index()] |= in_bit;
            out.category_outputs[in_cat.index()] |= out_bit;
        }
    }

    for stack in stacks {
        let SurfaceNodeId { body_id, node_index } = stack.key.node_id;
        if body_id != EARTH_ID || stack.count == 0 {
            continue;
        }
        let Some(spec) = cfg.presets.get(&stack.key.preset_id) else {
            continue;
        };
        let Some(slot) = out.nodes.get_mut(node_index as usize) else {
            continue;
        };
        for inp in &spec.inputs {
            slot.consumed_mask |= 1u16 << inp.commodity.category.index();
        }
        if let AssetOutput::Stockpile(cid) = spec.output {
            slot.produced_mask |= 1u16 << cid.category.index();
        }
    }
}
