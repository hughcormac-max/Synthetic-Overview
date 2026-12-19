//! Deterministic node-local production, consumption, pro-rata contention,
//! deposit depletion, and refinery residual `Fuel T1`.

use bevy_ecs::prelude::World;

use crate::assets::{AssetOutput, ClassAArchetype};
use crate::neumaier::NeumaierCommodityGrid;
use crate::resources::{COMMODITY_TIER_COUNT, CommodityId, CommodityTier, ResourceCategory};
use crate::types::{AstroNodeId, SimError, SurfaceNodeId};
use crate::world::{NodeDeposits, NodeEconomy};

use super::fulfillment::{
    FOOD_T1_IDX, FulfillmentTracker, WATER_T1_IDX, finalize_fulfillment,
    update_no_stack_fulfillment,
};
use super::production_apply::apply_stacks_pass;
use super::scratch::{
    COAL_DEPOSIT_SLOT, DEPOSIT_SLOT_COUNT, EconNodeWork, EconStackWork, EconomySolverScratch,
    PresetEntry, commodity_flat_idx,
};
use super::{EconomySolverConfig, EconomyStepSummary};

pub(super) const CELL_COUNT: usize = 52;
const FUEL_T1_IDX: usize =
    commodity_flat_idx(CommodityId::new(ResourceCategory::Fuel, CommodityTier::T1));

pub(super) struct NodeLocalBuffers {
    pub avail_stock: [f64; CELL_COUNT],
    pub rem_headroom: [f64; CELL_COUNT],
    pub total_in: [f64; CELL_COUNT],
    pub total_out: [f64; CELL_COUNT],
    pub in_ratio: [f64; CELL_COUNT],
    pub out_ratio: [f64; CELL_COUNT],
    pub node_consumed: [f64; CELL_COUNT],
    pub node_produced: [f64; CELL_COUNT],
    pub rem_dep: [f64; DEPOSIT_SLOT_COUNT],
    pub total_dep: [f64; DEPOSIT_SLOT_COUNT],
    pub dep_ratio: [f64; DEPOSIT_SLOT_COUNT],
    pub dep_grades: [f32; DEPOSIT_SLOT_COUNT],
}

impl Default for NodeLocalBuffers {
    fn default() -> Self {
        Self {
            avail_stock: [0.0; CELL_COUNT],
            rem_headroom: [0.0; CELL_COUNT],
            total_in: [0.0; CELL_COUNT],
            total_out: [0.0; CELL_COUNT],
            in_ratio: [1.0; CELL_COUNT],
            out_ratio: [1.0; CELL_COUNT],
            node_consumed: [0.0; CELL_COUNT],
            node_produced: [0.0; CELL_COUNT],
            rem_dep: [0.0; DEPOSIT_SLOT_COUNT],
            total_dep: [0.0; DEPOSIT_SLOT_COUNT],
            dep_ratio: [1.0; DEPOSIT_SLOT_COUNT],
            dep_grades: [0.0; DEPOSIT_SLOT_COUNT],
        }
    }
}

/// Runs deterministic daily production and consumption across all active nodes.
pub(super) fn run_production_pass(
    world: &mut World,
    config: &EconomySolverConfig,
    scratch: &mut EconomySolverScratch,
    summary: &mut EconomyStepSummary,
) -> Result<(), SimError> {
    let active_len = scratch.active_nodes.len();
    for i in 0..active_len {
        let (bid, nidx) = scratch.active_nodes[i];
        process_single_node(world, bid, nidx, config, scratch, summary)?;
    }
    summary.total_consumed_kt =
        scratch.consumed_acc.finalize(&mut summary.consumed_by_commodity_kt);
    summary.total_produced_kt =
        scratch.produced_acc.finalize(&mut summary.produced_by_commodity_kt);
    Ok(())
}

fn process_single_node(
    world: &mut World,
    bid: AstroNodeId,
    nidx: u32,
    config: &EconomySolverConfig,
    scratch: &mut EconomySolverScratch,
    summary: &mut EconomyStepSummary,
) -> Result<(), SimError> {
    let nw = scratch.body_nodes[&bid][nidx as usize];
    let node_id = SurfaceNodeId { body_id: bid, node_index: nidx };

    let mut emitted_build_cap =
        if nw.is_lithic && (nw.has_stacks || nw.population > 0 || nw.is_build_target) {
            config.t1_self_build_floor_per_day.max(0.0)
        } else {
            0.0
        };

    let stack_start = nw.stack_start as usize;
    let stack_end = nw.stack_end as usize;
    if stack_start >= stack_end {
        let nw_mut = &mut scratch.body_nodes.get_mut(&bid).expect("body")[nidx as usize];
        nw_mut.build_cap_avail = emitted_build_cap;
        summary.total_build_cap_emitted += emitted_build_cap;
        if nw.population > 0 {
            update_no_stack_fulfillment(world, nw_mut);
        }
        return Ok(());
    }

    let mut buf = NodeLocalBuffers::default();
    load_node_stock_and_deposits(world, nw.entity, &mut buf)?;

    let presets = &scratch.presets;
    let stacks = &mut scratch.stacks[stack_start..stack_end];
    accumulate_node_demands(stacks, presets, &nw, &mut buf);
    compute_pro_rata_ratios(&mut buf);

    let mut ft = FulfillmentTracker::default();
    let mut refinery_desired_res = 0.0_f64;

    apply_stacks_pass(
        stacks,
        stack_start,
        presets,
        &nw,
        node_id,
        &mut buf,
        &mut ft,
        &mut emitted_build_cap,
        &mut refinery_desired_res,
        &mut scratch.durable_deliveries,
        summary,
    );

    if refinery_desired_res > 0.0 && buf.rem_headroom[FUEL_T1_IDX] > 0.0 {
        let add = refinery_desired_res.min(buf.rem_headroom[FUEL_T1_IDX]);
        buf.rem_headroom[FUEL_T1_IDX] -= add;
        buf.node_produced[FUEL_T1_IDX] += add;
    }

    commit_node_stock_and_deposits(
        world,
        nw.entity,
        &buf,
        &mut scratch.consumed_acc,
        &mut scratch.produced_acc,
    )?;

    let (ls_f, cons_f) =
        finalize_fulfillment(&nw, &ft, buf.avail_stock[FOOD_T1_IDX], buf.avail_stock[WATER_T1_IDX]);
    let nw_mut = &mut scratch.body_nodes.get_mut(&bid).expect("body")[nidx as usize];
    nw_mut.build_cap_avail = emitted_build_cap;
    nw_mut.life_support_f = ls_f;
    nw_mut.consumer_f = cons_f;
    nw_mut.dirty_fulfillment = true;
    summary.total_build_cap_emitted += emitted_build_cap;
    Ok(())
}

fn load_node_stock_and_deposits(
    world: &World,
    entity: bevy_ecs::prelude::Entity,
    buf: &mut NodeLocalBuffers,
) -> Result<(), SimError> {
    if let Some(econ) = world.get::<NodeEconomy>(entity) {
        econ.stockpiles.validate_invariants()?;
        for cat in 0..13 {
            for tier in 0..COMMODITY_TIER_COUNT {
                let idx = cat * COMMODITY_TIER_COUNT + tier;
                let cell = &econ.stockpiles.cells[cat][tier];
                buf.avail_stock[idx] = cell.current_kt.max(0.0);
                buf.rem_headroom[idx] =
                    (cell.max_cap_kt - cell.current_kt - cell.incoming_in_transit_kt).max(0.0);
            }
        }
    }
    if let Some(deps) = world.get::<NodeDeposits>(entity) {
        for t in 0..4 {
            buf.rem_dep[t] = deps.volatiles[t].proven_reserve_kt.max(0.0);
            buf.dep_grades[t] = deps.volatiles[t].richness_grade;
            buf.rem_dep[4 + t] = deps.ores[t].proven_reserve_kt.max(0.0);
            buf.dep_grades[4 + t] = deps.ores[t].richness_grade;
        }
        buf.rem_dep[COAL_DEPOSIT_SLOT] = deps.coal.proven_reserve_kt.max(0.0);
        buf.dep_grades[COAL_DEPOSIT_SLOT] = deps.coal.richness_grade;
    }
    Ok(())
}

#[inline]
pub(super) fn stack_base_scale(s: &EconStackWork) -> f64 {
    f64::from(s.count)
        * f64::from(s.health)
        * f64::from(s.power_fulfillment)
        * f64::from(s.compute_fulfillment)
}

#[inline]
pub(super) fn stack_env_multiplier(
    preset: &PresetEntry,
    nw: &EconNodeWork,
    buf: &NodeLocalBuffers,
) -> f64 {
    let ocean = if nw.is_coastal {
        1.0 + preset.ocean_adjacency_bonus
    } else {
        1.0
    };
    let fert = if preset.archetype == ClassAArchetype::AgriProducer {
        0.5 + 0.5 * f64::from(nw.fertility)
    } else {
        1.0
    };
    let grade = if let Some(slot) = preset.deposit_slot {
        let s_idx = usize::from(slot);
        if buf.rem_dep[s_idx] <= 0.0 {
            0.0
        } else {
            0.5 + 0.5 * f64::from(buf.dep_grades[s_idx]).clamp(0.0, 2.0)
        }
    } else {
        1.0
    };
    ocean * fert * grade
}

fn accumulate_node_demands(
    stacks: &[EconStackWork],
    presets: &[PresetEntry],
    nw: &EconNodeWork,
    buf: &mut NodeLocalBuffers,
) {
    for s in stacks {
        let preset = &presets[usize::from(s.preset_idx)];
        if s.count == 0 || !preset.enabled || preset.archetype == ClassAArchetype::PowerPlant {
            continue;
        }
        let base = stack_base_scale(s);
        if base <= 0.0 {
            continue;
        }
        for inp in &preset.inputs {
            let cidx = commodity_flat_idx(inp.commodity);
            buf.total_in[cidx] += base * inp.rate_kt_day.max(0.0);
        }
        if let AssetOutput::Stockpile(cid) = preset.output {
            let env_mult = stack_env_multiplier(preset, nw, buf);
            let out_kt = base * env_mult * preset.output_rate;
            if out_kt > 0.0 {
                let cidx = commodity_flat_idx(cid);
                buf.total_out[cidx] += out_kt;
                if let Some(slot) = preset.deposit_slot {
                    buf.total_dep[usize::from(slot)] += out_kt;
                }
            }
        }
    }
}

fn compute_pro_rata_ratios(buf: &mut NodeLocalBuffers) {
    for i in 0..CELL_COUNT {
        buf.in_ratio[i] = if buf.total_in[i] > 0.0 {
            (buf.avail_stock[i] / buf.total_in[i]).clamp(0.0, 1.0)
        } else {
            1.0
        };
        buf.out_ratio[i] = if buf.total_out[i] > 0.0 {
            (buf.rem_headroom[i] / buf.total_out[i]).clamp(0.0, 1.0)
        } else {
            1.0
        };
    }
    for d in 0..DEPOSIT_SLOT_COUNT {
        buf.dep_ratio[d] = if buf.total_dep[d] > 0.0 {
            (buf.rem_dep[d] / buf.total_dep[d]).clamp(0.0, 1.0)
        } else {
            1.0
        };
    }
}

fn commit_node_stock_and_deposits(
    world: &mut World,
    entity: bevy_ecs::prelude::Entity,
    buf: &NodeLocalBuffers,
    consumed_acc: &mut NeumaierCommodityGrid,
    produced_acc: &mut NeumaierCommodityGrid,
) -> Result<(), SimError> {
    if let Some(mut econ) = world.get_mut::<NodeEconomy>(entity) {
        for cat in 0..13 {
            for tier in 0..COMMODITY_TIER_COUNT {
                let idx = cat * COMMODITY_TIER_COUNT + tier;
                let cons = buf.node_consumed[idx];
                let prod = buf.node_produced[idx];
                if cons > 0.0 || prod > 0.0 {
                    let cell = &mut econ.stockpiles.cells[cat][tier];
                    let before = cell.current_kt;
                    let after_cons = before - cons;
                    let actual_cons = before - after_cons;
                    let after_prod = after_cons + prod;
                    let actual_prod = after_prod - after_cons;
                    cell.current_kt = after_prod;
                    if actual_cons > 0.0 {
                        consumed_acc.add(cat, tier, actual_cons);
                    }
                    if actual_prod > 0.0 {
                        produced_acc.add(cat, tier, actual_prod);
                    }
                }
            }
        }
        econ.stockpiles.validate_invariants()?;
    }
    if let Some(mut deps) = world.get_mut::<NodeDeposits>(entity) {
        for t in 0..4 {
            deps.volatiles[t].proven_reserve_kt = buf.rem_dep[t];
            deps.ores[t].proven_reserve_kt = buf.rem_dep[4 + t];
        }
        deps.coal.proven_reserve_kt = buf.rem_dep[COAL_DEPOSIT_SLOT];
    }
    Ok(())
}
