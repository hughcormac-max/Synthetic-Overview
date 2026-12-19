//! Daily wear and local + 1-hop `BuildCapacity` repair & `ConstructionQueue` advancement.

use bevy_ecs::prelude::World;

use crate::assets::{AssetStack, ConstructionQueueItem};
use crate::types::{AssetStackId, AstroNodeId, SurfaceNodeId};
use crate::utility::CommsLayer;

use super::durable_writeback::{
    apply_durable_deliveries, spawn_completed_stacks, writeback_stacks_and_nodes,
};
use super::scratch::{EconomySolverScratch, SpawnedStackRecord, preset_is_enabled_in_stage};
use super::{ConstructionQueue, EconomySolverConfig, EconomyStepSummary};

const MIN_HEALTH_FLOOR: f64 = 0.15;

/// Applies daily wear, repairs worn stacks via local + 1-hop `BuildCapacity`,
/// advances `ConstructionQueue`, delivers `HeavyYard` durable outputs, and writes back ECS state.
pub(super) fn run_construction_and_writeback(
    world: &mut World,
    config: &EconomySolverConfig,
    queue: &mut ConstructionQueue,
    scratch: &mut EconomySolverScratch,
    summary: &mut EconomyStepSummary,
) {
    apply_daily_wear(config, scratch);
    repair_worn_stacks_local_and_1hop(scratch);
    advance_construction_queue(world, config, queue, scratch);
    apply_durable_deliveries(world, scratch);
    writeback_stacks_and_nodes(world, scratch, summary);
    spawn_completed_stacks(world, config, scratch);
}

fn apply_daily_wear(config: &EconomySolverConfig, scratch: &mut EconomySolverScratch) {
    let rate = config.daily_wear_rate.max(0.0);
    if rate <= 0.0 {
        return;
    }
    for s in &mut scratch.stacks {
        let preset = &scratch.presets[usize::from(s.preset_idx)];
        if s.count == 0 || !preset.enabled {
            continue;
        }
        let util = f64::from(s.next_utilization).clamp(0.0, 1.0);
        if util <= 0.0 {
            continue;
        }
        let next = (f64::from(s.health) - rate * util).max(MIN_HEALTH_FLOOR) as f32;
        if (next - s.health).abs() > 0.0 {
            s.health = next;
            s.dirty_health = true;
        }
    }
}

fn repair_worn_stacks_local_and_1hop(scratch: &mut EconomySolverScratch) {
    let active_len = scratch.active_nodes.len();
    for i in 0..active_len {
        let (bid, nidx) = scratch.active_nodes[i];
        let avail = scratch.body_nodes[&bid][nidx as usize].build_cap_avail;
        if avail <= 0.0 {
            continue;
        }
        let used = apply_repair_to_node(bid, nidx, avail, scratch);
        scratch.body_nodes.get_mut(&bid).expect("body")[nidx as usize].build_cap_avail =
            (avail - used).max(0.0);
    }

    for i in 0..active_len {
        let (bid, nidx) = scratch.active_nodes[i];
        let need = compute_node_repair_need(bid, nidx, scratch);
        if need <= 1.0e-12 {
            continue;
        }
        let pulled = pull_from_neighbors(bid, nidx, need, scratch);
        if pulled > 0.0 {
            let _ = apply_repair_to_node(bid, nidx, pulled, scratch);
        }
    }
}

fn compute_node_repair_need(
    bid: AstroNodeId,
    nidx: u32,
    scratch: &EconomySolverScratch,
) -> f64 {
    let nw = scratch.body_nodes[&bid][nidx as usize];
    let mut need = 0.0_f64;
    for s in &scratch.stacks[nw.stack_start as usize..nw.stack_end as usize] {
        if s.count == 0 || f64::from(s.health) >= 1.0 - 1.0e-7 {
            continue;
        }
        let unit_cost = scratch.presets[usize::from(s.preset_idx)]
            .build_cap_cost
            .max(1.0);
        need += (1.0 - f64::from(s.health)).max(0.0) * f64::from(s.count) * unit_cost;
    }
    need
}

fn apply_repair_to_node(
    bid: AstroNodeId,
    nidx: u32,
    budget: f64,
    scratch: &mut EconomySolverScratch,
) -> f64 {
    let need = compute_node_repair_need(bid, nidx, scratch);
    if need <= 1.0e-12 || budget <= 0.0 {
        return 0.0;
    }
    let spent = budget.min(need);
    let frac = (spent / need).clamp(0.0, 1.0);
    let nw = scratch.body_nodes[&bid][nidx as usize];
    for s in &mut scratch.stacks[nw.stack_start as usize..nw.stack_end as usize] {
        if s.count == 0 || f64::from(s.health) >= 1.0 - 1.0e-7 {
            continue;
        }
        let deficit = (1.0 - f64::from(s.health)).max(0.0);
        s.health = (f64::from(s.health) + deficit * frac).min(1.0) as f32;
        s.dirty_health = true;
    }
    spent
}

fn pull_local_and_1hop(
    node: SurfaceNodeId,
    mut want: f64,
    scratch: &mut EconomySolverScratch,
) -> f64 {
    if want <= 0.0 {
        return 0.0;
    }
    let mut pulled = 0.0_f64;
    if let Some(nodes) = scratch.body_nodes.get_mut(&node.body_id)
        && let Some(nw) = nodes.get_mut(node.node_index as usize)
        && nw.build_cap_avail > 0.0
    {
        let take = want.min(nw.build_cap_avail);
        nw.build_cap_avail -= take;
        pulled += take;
        want -= take;
    }
    if want > 1.0e-12 {
        pulled += pull_from_neighbors(node.body_id, node.node_index, want, scratch);
    }
    pulled
}

fn pull_from_neighbors(
    bid: AstroNodeId,
    nidx: u32,
    mut want: f64,
    scratch: &mut EconomySolverScratch,
) -> f64 {
    let Some(topo) = scratch.topology.get(&bid) else {
        return 0.0;
    };
    let idx = nidx as usize;
    if idx + 1 >= topo.neighbor_offsets.len() {
        return 0.0;
    }
    let start = topo.neighbor_offsets[idx] as usize;
    let end = topo.neighbor_offsets[idx + 1] as usize;
    let mut pulled = 0.0_f64;
    let Some(nodes) = scratch.body_nodes.get_mut(&bid) else {
        return 0.0;
    };
    for pos in start..end {
        if want <= 1.0e-12 {
            break;
        }
        let nbr_idx = topo.neighbor_targets[pos] as usize;
        if let Some(nbr) = nodes.get_mut(nbr_idx)
            && nbr.build_cap_avail > 0.0
        {
            let take = want.min(nbr.build_cap_avail);
            nbr.build_cap_avail -= take;
            pulled += take;
            want -= take;
        }
    }
    pulled
}

fn advance_construction_queue(
    world: &mut World,
    config: &EconomySolverConfig,
    queue: &mut ConstructionQueue,
    scratch: &mut EconomySolverScratch,
) {
    let mut write_idx = 0usize;
    for read_idx in 0..queue.items.len() {
        let mut item = queue.items[read_idx];
        let enabled = config
            .presets
            .get(&item.preset_id)
            .is_none_or(|spec| preset_is_enabled_in_stage(spec, config.stage));
        if !enabled {
            queue.items[write_idx] = item;
            write_idx += 1;
            continue;
        }

        let rem = (item.required_build_cap - item.progress_build_cap).max(0.0);
        if rem > 0.0 {
            item.progress_build_cap += pull_local_and_1hop(item.target_node, rem, scratch);
        }

        if item.progress_build_cap + 1.0e-12 >= item.required_build_cap {
            complete_construction_item(world, item, scratch);
        } else {
            queue.items[write_idx] = item;
            write_idx += 1;
        }
    }
    queue.items.truncate(write_idx);
}

fn complete_construction_item(
    world: &mut World,
    item: ConstructionQueueItem,
    scratch: &mut EconomySolverScratch,
) {
    let mut matched_entity = None;
    let mut best_rank: (u8, u32) = (u8::MAX, u32::MAX);

    if let Some(nodes) = scratch.body_nodes.get(&item.target_node.body_id)
        && let Some(nw) = nodes.get(item.target_node.node_index as usize)
        && nw.has_stacks
    {
        for s in &mut scratch.stacks[nw.stack_start as usize..nw.stack_end as usize] {
            if s.archetype == item.archetype
                && s.preset_id == item.preset_id
                && s.owner_org_id == item.owner_org_id
            {
                let layer_pri = u8::from(s.comms_layer != CommsLayer::PublicWeb);
                let rank = (layer_pri, s.id.0);
                if rank < best_rank {
                    best_rank = rank;
                    matched_entity = Some(s.entity);
                }
            }
        }
    }

    if let Some(entity) = matched_entity
        && let Some(mut stack) = world.get_mut::<AssetStack>(entity)
    {
        let old_count = f64::from(stack.count);
        stack.count = stack.count.saturating_add(1);
        let new_count = f64::from(stack.count);
        stack.avg_condition_health =
            ((f64::from(stack.avg_condition_health) * old_count + 1.0) / new_count).clamp(0.0, 1.0)
                as f32;
        if let Some(sw) = scratch.stacks.iter_mut().find(|s| s.entity == entity) {
            sw.count = stack.count;
            sw.health = stack.avg_condition_health;
            sw.dirty_health = false;
        }
        return;
    }

    scratch.max_stack_id = scratch.max_stack_id.saturating_add(1);
    scratch.spawned_stacks.push(SpawnedStackRecord {
        target_node: item.target_node,
        stack_id: AssetStackId(scratch.max_stack_id),
        archetype: item.archetype,
        preset_id: item.preset_id,
        owner_org_id: item.owner_org_id,
    });
}
