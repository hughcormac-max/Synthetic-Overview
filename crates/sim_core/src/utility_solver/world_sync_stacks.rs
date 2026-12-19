//! Single-pass sequential ECS extraction of `AssetStack` working records,
//! dense stack-ID writeback lookup, and per-node fuel mask marking.

use bevy_ecs::prelude::{Entity, World};

use crate::assets::{AssetStack, ClassAArchetype};
use crate::types::{AssetStackId, AstroNodeId};
use crate::utility::PowerSourceKind;
use crate::utility_solver::scratch::UtilitySolverScratch;
use crate::utility_solver::types::StackWork;

pub(super) const OVERFLOW_FUEL_BIT: u8 = 1 << 4;

pub(super) fn extract_stacks_and_fuel(world: &mut World, scratch: &mut UtilitySolverScratch) {
    let mut max_stack_id = 0u32;
    let mut is_sorted = true;
    let mut is_identity_id = true;
    let mut prev_key: Option<(AstroNodeId, u32, AssetStackId)> = None;

    let mut q = world.query::<(Entity, &AssetStack)>();
    for (entity, stack) in q.iter(world) {
        let Some(preset_idx) = scratch.lookup_preset_idx(stack.key.preset_id) else {
            continue;
        };
        let work_idx = scratch.stacks.len();
        let body_id = stack.key.node_id.body_id;
        let node_idx = stack.key.node_id.node_index;
        let key = (body_id, node_idx, stack.id);
        if let Some(prev) = prev_key
            && key < prev
        {
            is_sorted = false;
        }
        prev_key = Some(key);
        if stack.id.0 as usize != work_idx {
            is_identity_id = false;
        }
        max_stack_id = max_stack_id.max(stack.id.0);
        let preset = scratch.preset_specs[usize::from(preset_idx)];
        if preset.archetype == ClassAArchetype::PowerPlant
            && let Some(src) = preset.power_source
        {
            mark_node_fuel_mask(scratch, body_id, node_idx as usize, src);
        }
        scratch.stack_node_idx.push(node_idx);
        scratch.stacks.push(build_stack_work(entity, stack, preset_idx));
    }

    if !is_sorted {
        scratch.stacks.sort_unstable_by_key(|s| (s.body_id, s.node_idx, s.id));
        scratch.stack_node_idx.clear();
        scratch.stack_node_idx.extend(scratch.stacks.iter().map(|s| s.node_idx));
        is_identity_id = false;
    }
    scratch.stack_id_identity = is_identity_id;
    if is_identity_id {
        scratch.stack_id_dense = true;
    } else {
        build_stack_id_lookup(scratch, max_stack_id);
    }
}

fn mark_node_fuel_mask(
    scratch: &mut UtilitySolverScratch,
    body_id: AstroNodeId,
    node_idx: usize,
    src: PowerSourceKind,
) {
    let Some(cid) = scratch.fuel_map.spec_for(src).and_then(|s| s.fuel_commodity) else {
        return;
    };
    let bit = scratch.fuel_map.slot(cid).map_or(OVERFLOW_FUEL_BIT, |slot| 1u8 << slot);
    let mask_vec = scratch.node_fuel_mask.entry(body_id).or_default();
    if mask_vec.len() <= node_idx {
        mask_vec.resize(node_idx + 1, 0);
    }
    if mask_vec[node_idx] == 0 {
        scratch.fuel_mask_touched.push((body_id, node_idx));
    }
    mask_vec[node_idx] |= bit;
}

#[inline]
fn build_stack_work(entity: Entity, stack: &AssetStack, preset_idx: u16) -> StackWork {
    let health = f64::from(stack.avg_condition_health).clamp(0.0, 1.0);
    let util = stack.utilization.clamp(0.0, 1.0);
    StackWork {
        scale: f64::from(stack.count) * health,
        stored_energy_gwh: stack.stored_energy_gwh.max(0.0),
        demand_gw: 0.0,
        power_fulfillment: 1.0,
        avail_compute_gen: 0.0,
        compute_demand: 0.0,
        compute_deficit: 0.0,
        export_surplus: 0.0,
        compute_used: 0.0,
        entity,
        comms_layer: stack.key.comms_layer,
        id: stack.id,
        node_idx: stack.key.node_id.node_index,
        owner_org_id: stack.key.owner_org_id,
        prev_util: util,
        prev_compute_fulfillment: stack.compute_fulfillment.clamp(0.0, 1.0),
        compute_fulfillment: 1.0,
        next_util: util,
        body_id: stack.key.node_id.body_id,
        preset_idx,
        is_network_gateway: stack.is_network_gateway,
    }
}

fn build_stack_id_lookup(scratch: &mut UtilitySolverScratch, max_stack_id: u32) {
    let dense_limit = scratch.stacks.len().saturating_mul(4).max(65_536);
    if scratch.stacks.is_empty() || (max_stack_id as usize) > dense_limit {
        scratch.stack_id_dense = false;
        return;
    }
    let target_len = (max_stack_id as usize) + 1;
    if scratch.stack_id_to_work.len() < target_len {
        scratch.stack_id_to_work.resize(target_len, u32::MAX);
    }
    scratch.stack_id_to_work[..target_len].fill(u32::MAX);
    for (work_idx, sw) in scratch.stacks.iter().enumerate() {
        scratch.stack_id_to_work[sw.id.0 as usize] = work_idx as u32;
    }
    scratch.stack_id_dense = true;
}
