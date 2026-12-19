//! Reusable zero-allocation ECS scratch buffers and precomputed preset/topology
//! caches for `step_daily_economy`.

use std::collections::HashMap;

use bevy_ecs::prelude::{Entity, Resource};
use smallvec::SmallVec;

use crate::assets::{AssetOutput, ClassAArchetype, DurableCapKind};
use crate::neumaier::NeumaierCommodityGrid;
use crate::resources::{COMMODITY_TIER_COUNT, CommodityId, CommodityTier, ResourceCategory};
use crate::types::{
    AssetPresetId, AssetStackId, AstroNodeId, OrganisationId, SurfaceNodeId, TrialStage,
};
use crate::utility::CommsLayer;

use super::infrastructure::NodeInfraAccum;
use super::{EconomyPresetSpec, EconomyRecipeInput, EconomySolverConfig};

/// Canonical preset ID for `proc_oil_refinery_fuel_2` (emits `0.15 * output_rate` residual `Fuel T1`).
pub(super) const OIL_REFINERY_PRESET_ID: AssetPresetId = AssetPresetId(707);

/// Deposit slot index mapping for `NodeDeposits` (`0..4` volatiles, `4..8` ores, `8` coal).
pub(super) const DEPOSIT_SLOT_COUNT: usize = 9;
pub(super) const COAL_DEPOSIT_SLOT: usize = 8;

/// Flat index `0..52` into `StockpileGrid` arrays.
#[inline]
pub(super) const fn commodity_flat_idx(cid: CommodityId) -> usize {
    cid.category.index() * COMMODITY_TIER_COUNT + cid.tier.index()
}

/// Returns `true` when `spec` has no disabled `T4` outputs or inputs under `stage`.
pub(super) fn preset_is_enabled_in_stage(spec: &EconomyPresetSpec, stage: TrialStage) -> bool {
    if let AssetOutput::Stockpile(cid) = spec.output
        && !cid.tier.is_enabled_in(stage)
    {
        return false;
    }
    spec.inputs
        .iter()
        .all(|inp| inp.commodity.tier.is_enabled_in(stage))
}

/// Maps a depleting `Extractor` preset to its `NodeDeposits` slot (`0..9`), or `None` if non-depleting.
pub(super) fn deposit_slot_for_extractor(spec: &EconomyPresetSpec) -> Option<u8> {
    if spec.archetype != ClassAArchetype::Extractor {
        return None;
    }
    let AssetOutput::Stockpile(cid) = spec.output else {
        return None;
    };
    match (cid.category, cid.tier) {
        (ResourceCategory::Fuel, CommodityTier::T1) => Some(COAL_DEPOSIT_SLOT as u8),
        (ResourceCategory::Ore, tier) => Some((4 + tier.index()) as u8),
        (ResourceCategory::Volatiles, CommodityTier::T1) => None,
        (ResourceCategory::Volatiles, tier) => Some(tier.index() as u8),
        _ => None,
    }
}

/// Compact pre-parsed preset entry stored in dense scratch storage.
#[derive(Debug, Clone)]
pub(super) struct PresetEntry {
    pub archetype: ClassAArchetype,
    pub output: AssetOutput,
    pub output_rate: f64,
    pub inputs: SmallVec<[EconomyRecipeInput; 6]>,
    pub ocean_adjacency_bonus: f64,
    pub build_cap_cost: f64,
    pub enabled: bool,
    pub deposit_slot: Option<u8>,
    pub is_refinery_707: bool,
}

/// Working record for one Class A `AssetStack` during a daily economy tick.
#[derive(Debug, Clone, Copy)]
pub(super) struct EconStackWork {
    pub entity: Entity,
    pub id: AssetStackId,
    pub body_id: AstroNodeId,
    pub node_index: u32,
    pub owner_org_id: OrganisationId,
    pub archetype: ClassAArchetype,
    pub preset_id: AssetPresetId,
    pub comms_layer: CommsLayer,
    pub preset_idx: u16,
    pub count: u32,
    pub health: f32,
    pub next_utilization: f32,
    pub power_fulfillment: f32,
    pub compute_fulfillment: f32,
    pub equipment_stock: f64,
    pub dirty_util: bool,
    pub dirty_health: bool,
    pub dirty_equip: bool,
}

/// Cached immutable surface topology per body (ocean mask, coastal mask, sorted 1-hop CSR).
#[derive(Debug, Default)]
pub(super) struct BodyTopologyCache {
    pub node_count: usize,
    pub is_ocean: Vec<u8>,
    pub is_coastal: Vec<u8>,
    pub neighbor_offsets: Vec<u32>,
    pub neighbor_targets: Vec<u32>,
}

/// Working per-node metadata populated each daily tick.
#[derive(Debug, Clone, Copy)]
#[allow(clippy::struct_excessive_bools)]
pub(super) struct EconNodeWork {
    pub entity: Entity,
    pub present: bool,
    pub is_lithic: bool,
    pub is_ocean: bool,
    pub is_coastal: bool,
    pub is_build_target: bool,
    pub has_stacks: bool,
    pub fertility: f32,
    pub area_km2: f32,
    pub population: u64,
    pub stack_start: u32,
    pub stack_end: u32,
    pub build_cap_avail: f64,
    pub p0_power_hint: f32,
    pub has_p0_hint: bool,
    pub life_support_f: f32,
    pub consumer_f: f32,
    pub dirty_fulfillment: bool,
}

impl Default for EconNodeWork {
    fn default() -> Self {
        Self {
            entity: Entity::PLACEHOLDER,
            present: false,
            is_lithic: false,
            is_ocean: false,
            is_coastal: false,
            is_build_target: false,
            has_stacks: false,
            fertility: 0.0,
            area_km2: 1.0,
            population: 0,
            stack_start: 0,
            stack_end: 0,
            build_cap_avail: 0.0,
            p0_power_hint: 1.0,
            has_p0_hint: false,
            life_support_f: 1.0,
            consumer_f: 1.0,
            dirty_fulfillment: false,
        }
    }
}

/// Deferred `HeavyYard` durable output delivery applied after production.
#[derive(Debug, Clone, Copy)]
pub(super) struct DurableDelivery {
    pub kind: DurableCapKind,
    pub owner_org_id: OrganisationId,
    pub node_id: SurfaceNodeId,
    pub source_stack_work_idx: usize,
    pub amount: f64,
}

/// Newly spawned `AssetStack` produced by `ConstructionQueue` completion.
#[derive(Debug, Clone, Copy)]
pub(super) struct SpawnedStackRecord {
    pub target_node: SurfaceNodeId,
    pub stack_id: AssetStackId,
    pub archetype: ClassAArchetype,
    pub preset_id: AssetPresetId,
    pub owner_org_id: OrganisationId,
}

/// Persistent reusable scratch buffers owned by `World` to avoid per-tick allocations.
#[derive(Resource, Debug, Default)]
pub(super) struct EconomySolverScratch {
    pub presets: Vec<PresetEntry>,
    pub preset_id_to_idx: Vec<u16>,
    pub preset_overflow: HashMap<AssetPresetId, u16>,
    pub stacks: Vec<EconStackWork>,
    pub max_stack_id: u32,
    pub body_ids: Vec<AstroNodeId>,
    pub body_nodes: HashMap<AstroNodeId, Vec<EconNodeWork>>,
    pub topology: HashMap<AstroNodeId, BodyTopologyCache>,
    pub active_nodes: Vec<(AstroNodeId, u32)>,
    pub durable_deliveries: Vec<DurableDelivery>,
    pub spawned_stacks: Vec<SpawnedStackRecord>,
    pub price_ratios: Vec<f64>,
    pub grid_p0_buf: Vec<f32>,
    pub infra_accum: HashMap<AstroNodeId, Vec<NodeInfraAccum>>,
    pub consumed_acc: NeumaierCommodityGrid,
    pub produced_acc: NeumaierCommodityGrid,
}

impl EconomySolverScratch {
    /// Clears transient per-tick buffers while retaining allocated capacities.
    pub fn begin_step(&mut self, config: &EconomySolverConfig) {
        self.stacks.clear();
        self.max_stack_id = 0;
        self.body_ids.clear();
        self.active_nodes.clear();
        self.durable_deliveries.clear();
        self.spawned_stacks.clear();
        self.price_ratios.clear();
        self.grid_p0_buf.clear();
        self.consumed_acc.reset();
        self.produced_acc.reset();

        for nodes in self.body_nodes.values_mut() {
            for nw in nodes.iter_mut() {
                nw.present = false;
                nw.is_build_target = false;
                nw.has_stacks = false;
                nw.stack_start = 0;
                nw.stack_end = 0;
                nw.build_cap_avail = 0.0;
                nw.has_p0_hint = false;
                nw.dirty_fulfillment = false;
            }
        }

        self.sync_presets(config);
    }

    fn sync_presets(&mut self, config: &EconomySolverConfig) {
        self.presets.clear();
        self.preset_overflow.clear();
        self.preset_id_to_idx.fill(u16::MAX);

        let mut max_id = 0usize;
        for &pid in config.presets.keys() {
            if usize::from(pid.0) <= 8_192 {
                max_id = max_id.max(usize::from(pid.0));
            }
        }
        if self.preset_id_to_idx.len() <= max_id {
            self.preset_id_to_idx.resize(max_id + 1, u16::MAX);
        }

        let mut sorted_ids: SmallVec<[AssetPresetId; 96]> = config.presets.keys().copied().collect();
        sorted_ids.sort_unstable();

        for pid in sorted_ids {
            let spec = &config.presets[&pid];
            let idx = self.presets.len() as u16;
            self.presets.push(PresetEntry {
                archetype: spec.archetype,
                output: spec.output,
                output_rate: spec.output_rate.max(0.0),
                inputs: spec.inputs.clone(),
                ocean_adjacency_bonus: spec.ocean_adjacency_bonus.max(0.0),
                build_cap_cost: spec.build_cap_cost.max(0.0),
                enabled: preset_is_enabled_in_stage(spec, config.stage),
                deposit_slot: deposit_slot_for_extractor(spec),
                is_refinery_707: pid == OIL_REFINERY_PRESET_ID,
            });
            let id_usize = usize::from(pid.0);
            if id_usize < self.preset_id_to_idx.len() {
                self.preset_id_to_idx[id_usize] = idx;
            } else {
                self.preset_overflow.insert(pid, idx);
            }
        }
    }

    #[inline]
    pub fn lookup_preset_idx(&self, pid: AssetPresetId) -> Option<u16> {
        let id_usize = usize::from(pid.0);
        if id_usize < self.preset_id_to_idx.len() {
            let idx = self.preset_id_to_idx[id_usize];
            if idx != u16::MAX {
                return Some(idx);
            }
        }
        self.preset_overflow.get(&pid).copied()
    }
}
