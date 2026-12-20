//! Deterministic daily production, stockpile transformation, hybrid construction,
//! `HeavyYard` durable capacity, zero double-truth `NodeInfrastructure`, and dual
//! demand-gradient potentials (`P_spot` / `P_pipeline`).

mod construction;
mod durable_writeback;
mod extract;
mod fulfillment;
mod infrastructure;
mod potentials;
mod production;
mod production_apply;
mod scratch;

use std::collections::HashMap;

use bevy_ecs::prelude::{Resource, World};
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::assets::{AssetOutput, ClassAArchetype, ConstructionQueueItem};
use crate::resources::{COMMODITY_TIER_COUNT, CommodityId, RESOURCE_CATEGORY_COUNT, ResourceCategory};
use crate::types::{AssetPresetId, SimError, TrialStage};
use crate::world::NodeEconomy;

use construction::run_construction_and_writeback;
use extract::extract_economy_world;
use infrastructure::{recompute_all_node_infrastructure, recompute_node_infrastructure_with_scratch};
use potentials::{
    compute_median_ratio, refresh_all_node_potentials, refresh_grid_potentials,
    validate_potential_config,
};
use production::run_production_pass;
use scratch::EconomySolverScratch;

/// ECS resource holding pending Class A facility construction orders fed by local + 1-hop `BuildCapacity`.
#[derive(Resource, Debug, Clone, Default)]
pub struct ConstructionQueue {
    pub items: Vec<ConstructionQueueItem>,
}

/// Single commodity input rate consumed per day by one unit of a facility preset.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EconomyRecipeInput {
    pub commodity: CommodityId,
    pub rate_kt_day: f64,
}

/// Minimal pure-`sim_core` projection of an asset preset required by the daily economy solver.
#[derive(Debug, Clone, PartialEq)]
pub struct EconomyPresetSpec {
    pub preset_id: AssetPresetId,
    pub archetype: ClassAArchetype,
    pub output: AssetOutput,
    pub output_rate: f64,
    pub inputs: SmallVec<[EconomyRecipeInput; 6]>,
    pub ocean_adjacency_bonus: f64,
    pub build_cap_cost: f64,
    pub is_network_gateway: bool,
    pub has_civil_kyc_registry: bool,
    pub has_kyc_banking: bool,
}

/// Zero-I/O ECS configuration resource driving `step_daily_economy`,
/// `refresh_node_potentials`, and `recompute_node_infrastructure`.
#[derive(Resource, Debug, Clone)]
pub struct EconomySolverConfig {
    pub stage: TrialStage,
    pub eps_deadband: f64,
    pub p_min_ratio: f64,
    pub p_max_ratio: f64,
    pub t1_self_build_floor_per_day: f64,
    pub terminal_buffer_multipliers: [f64; 3],
    pub p_base: [[f64; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT],
    pub presets: HashMap<AssetPresetId, EconomyPresetSpec>,
    pub daily_wear_rate: f64,
}

impl Default for EconomySolverConfig {
    fn default() -> Self {
        Self {
            stage: TrialStage::Trial1a,
            eps_deadband: 0.02,
            p_min_ratio: 0.35,
            p_max_ratio: 4.0,
            t1_self_build_floor_per_day: 0.05,
            terminal_buffer_multipliers: [1.0, 4.0, 10.0],
            p_base: default_p_base_table(),
            presets: HashMap::new(),
            daily_wear_rate: 0.0005,
        }
    }
}

/// Canonical `13 x 4` baseline commodity prices matching `assets/balance/commodities.ron`.
const fn default_p_base_table() -> [[f64; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT] {
    [
        [12.0, 65.0, 110.0, 950.0],        // Volatiles
        [15.0, 55.0, 260.0, 1100.0],       // Ore
        [45.0, 80.0, 140.0, 420.0],        // Crop
        [95.0, 150.0, 260.0, 680.0],       // Livestock
        [110.0, 180.0, 480.0, 1900.0],     // Synthetics
        [130.0, 280.0, 850.0, 4200.0],     // Metal
        [35.0, 145.0, 210.0, 12000.0],     // Fuel
        [85.0, 150.0, 290.0, 760.0],       // Food
        [210.0, 520.0, 1450.0, 6800.0],    // Aid
        [320.0, 740.0, 2100.0, 9500.0],    // Components
        [160.0, 390.0, 920.0, 3400.0],     // Structures
        [440.0, 1250.0, 3800.0, 15500.0],  // Electronics
        [260.0, 680.0, 1750.0, 6200.0],    // Goods
    ]
}

/// Deterministic daily summary returned by `step_daily_economy`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EconomyStepSummary {
    pub produced_by_commodity_kt: [[f64; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT],
    pub consumed_by_commodity_kt: [[f64; COMMODITY_TIER_COUNT]; RESOURCE_CATEGORY_COUNT],
    pub total_produced_kt: f64,
    pub total_consumed_kt: f64,
    pub total_build_cap_emitted: f64,
    pub total_durable_cap_emitted: f64,
    pub mean_life_support_fulfillment: f64,
    pub min_life_support_fulfillment: f64,
    pub median_price_ratio: f64,
    pub active_nodes: u32,
    pub active_stacks: u32,
}

/// Advances all active surface nodes through one deterministic daily economy tick:
/// production/consumption with pro-rata contention and headroom caps, deposit depletion,
/// hybrid local + 1-hop construction/repair, `HeavyYard` durable deliveries, zero double-truth
/// `NodeInfrastructure` recomputation, and dual demand-gradient potential updates.
pub fn step_daily_economy(world: &mut World) -> Result<EconomyStepSummary, SimError> {
    let had_config = world.contains_resource::<EconomySolverConfig>();
    let config = world
        .remove_resource::<EconomySolverConfig>()
        .unwrap_or_default();
    let had_queue = world.contains_resource::<ConstructionQueue>();
    let mut queue = world
        .remove_resource::<ConstructionQueue>()
        .unwrap_or_default();
    let mut scratch = world
        .remove_resource::<EconomySolverScratch>()
        .unwrap_or_default();

    let result = run_daily_economy_step(world, &config, &mut queue, &mut scratch);

    if had_config {
        world.insert_resource(config);
    }
    if had_queue {
        world.insert_resource(queue);
    }
    world.insert_resource(scratch);
    result
}

fn run_daily_economy_step(
    world: &mut World,
    config: &EconomySolverConfig,
    queue: &mut ConstructionQueue,
    scratch: &mut EconomySolverScratch,
) -> Result<EconomyStepSummary, SimError> {
    validate_potential_config(config)?;
    scratch.begin_step(config);
    extract_economy_world(world, queue, scratch);

    let mut summary = EconomyStepSummary {
        active_nodes: scratch.active_nodes.len() as u32,
        ..EconomyStepSummary::default()
    };

    run_production_pass(world, config, scratch, &mut summary)?;
    run_construction_and_writeback(world, config, queue, scratch, &mut summary);
    recompute_node_infrastructure_with_scratch(world, config, &mut scratch.infra_accum);

    for &(bid, nidx) in &scratch.active_nodes {
        let entity = scratch.body_nodes[&bid][nidx as usize].entity;
        if let Some(mut econ) = world.get_mut::<NodeEconomy>(entity) {
            refresh_grid_potentials(
                &mut econ.stockpiles,
                config,
                Some(&mut scratch.price_ratios),
            )?;
        }
    }
    summary.median_price_ratio = compute_median_ratio(&mut scratch.price_ratios);
    Ok(summary)
}

/// Refreshes `potential_spot` and `potential_pipeline` across every `NodeEconomy` cell
/// with `max_cap_kt > 0.0` and validates `StockpileGrid` invariants.
pub fn refresh_node_potentials(
    world: &mut World,
    config: &EconomySolverConfig,
) -> Result<(), SimError> {
    refresh_all_node_potentials(world, config, None)
}

/// Returns unique consumed input categories and optional produced stockpile output category.
pub fn preset_commodity_io(
    spec: &EconomyPresetSpec,
) -> (SmallVec<[ResourceCategory; 6]>, Option<ResourceCategory>) {
    let mut inputs: SmallVec<[ResourceCategory; 6]> = SmallVec::new();
    for inp in &spec.inputs {
        let cat = inp.commodity.category;
        if !inputs.contains(&cat) {
            inputs.push(cat);
        }
    }
    let output = match spec.output {
        AssetOutput::Stockpile(cid) => Some(cid.category),
        _ => None,
    };
    (inputs, output)
}

/// Recomputes `NodeInfrastructure` on every `SurfaceNode` strictly from live Class A `AssetStack`s.
pub fn recompute_node_infrastructure(world: &mut World, config: &EconomySolverConfig) {
    recompute_all_node_infrastructure(world, config);
}
