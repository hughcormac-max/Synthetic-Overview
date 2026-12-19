//! `HeavyYard` durable output delivery, ECS stack/node writeback, and newly completed
//! `AssetStack` spawning.

use bevy_ecs::prelude::{Entity, World};
use smallvec::smallvec;

use crate::assets::{
    AssetStack, AssetStackKey, ClassAArchetype, ClassCFleetKind, DurableCapKind, ScalarFleetPool,
};
use crate::types::{ActorId, AstroNodeId, OrganisationId};
use crate::utility::CommsLayer;
use crate::world::NodeEconomy;

use super::scratch::{DurableDelivery, EconomySolverScratch};
use super::{EconomySolverConfig, EconomyStepSummary};

pub(super) fn apply_durable_deliveries(world: &mut World, scratch: &mut EconomySolverScratch) {
    if scratch.durable_deliveries.is_empty() {
        return;
    }
    let mut fleet_targets: Vec<(usize, f64)> = Vec::new();
    let mut fleet_query = world.query::<(Entity, &ScalarFleetPool)>();
    let mut fleet_rows: Vec<(Entity, u32, ClassCFleetKind, OrganisationId, AstroNodeId)> =
        Vec::new();
    for (e, pool) in fleet_query.iter(world) {
        fleet_rows.push((e, pool.id.0, pool.kind, pool.owner_org_id, pool.body_id));
    }
    fleet_rows.sort_by_key(|r| r.1);

    for i in 0..scratch.durable_deliveries.len() {
        let d = scratch.durable_deliveries[i];
        match d.kind {
            DurableCapKind::MerchantFleetCap | DurableCapKind::AirFleetCap => {
                let kind = if d.kind == DurableCapKind::MerchantFleetCap {
                    ClassCFleetKind::MerchantFleetPool
                } else {
                    ClassCFleetKind::AirCargoFleetPool
                };
                if let Some(pos) = fleet_rows.iter().position(|r| {
                    r.2 == kind && r.3 == d.owner_org_id && r.4 == d.node_id.body_id
                }) {
                    fleet_targets.push((pos, d.amount));
                }
            }
            DurableCapKind::MilEquipmentGround
            | DurableCapKind::MilEquipmentNaval
            | DurableCapKind::MilEquipmentAir => {
                deliver_military_equipment(d, scratch);
            }
        }
    }

    for (pos, amount) in fleet_targets {
        if let Some(mut pool) = world.get_mut::<ScalarFleetPool>(fleet_rows[pos].0) {
            pool.capacity_kt_km_day += amount;
        }
    }
}

fn deliver_military_equipment(delivery: DurableDelivery, scratch: &mut EconomySolverScratch) {
    let mut best_work_idx: Option<usize> = None;
    let mut best_rank: (u8, u32) = (u8::MAX, u32::MAX);

    if let Some(nodes) = scratch.body_nodes.get(&delivery.node_id.body_id)
        && let Some(nw) = nodes.get(delivery.node_id.node_index as usize)
        && nw.has_stacks
    {
        let start = nw.stack_start as usize;
        let end = nw.stack_end as usize;
        for (offset, s) in scratch.stacks[start..end].iter().enumerate() {
            if s.archetype == ClassAArchetype::MilitaryBase && s.count > 0 {
                let owner_pri = u8::from(s.owner_org_id != delivery.owner_org_id);
                let rank = (owner_pri, s.id.0);
                if rank < best_rank {
                    best_rank = rank;
                    best_work_idx = Some(start + offset);
                }
            }
        }
    }

    let target_idx = best_work_idx.unwrap_or(delivery.source_stack_work_idx);
    if let Some(target) = scratch.stacks.get_mut(target_idx) {
        target.equipment_stock += delivery.amount;
        target.dirty_equip = true;
    }
}

pub(super) fn writeback_stacks_and_nodes(
    world: &mut World,
    scratch: &EconomySolverScratch,
    summary: &mut EconomyStepSummary,
) {
    for s in &scratch.stacks {
        if (s.dirty_util || s.dirty_health || s.dirty_equip)
            && let Some(mut stack) = world.get_mut::<AssetStack>(s.entity)
        {
            if s.dirty_util {
                stack.utilization = s.next_utilization;
            }
            if s.dirty_health {
                stack.avg_condition_health = s.health;
            }
            if s.dirty_equip {
                stack.equipment_stock = s.equipment_stock;
            }
        }
    }

    let mut pop_ls_sum = 0.0_f64;
    let mut pop_ls_min = f64::INFINITY;
    let mut pop_ls_cnt = 0u32;
    let mut fallback_ls_sum = 0.0_f64;
    let mut fallback_ls_min = f64::INFINITY;
    let mut fallback_ls_cnt = 0u32;

    for &(bid, nidx) in &scratch.active_nodes {
        let nw = scratch.body_nodes[&bid][nidx as usize];
        if nw.dirty_fulfillment {
            if let Some(mut econ) = world.get_mut::<NodeEconomy>(nw.entity) {
                econ.life_support_fulfillment = nw.life_support_f;
                econ.consumer_fulfillment = nw.consumer_f;
            }
            let ls = f64::from(nw.life_support_f);
            if nw.population > 0 {
                pop_ls_sum += ls;
                pop_ls_min = pop_ls_min.min(ls);
                pop_ls_cnt += 1;
            } else {
                fallback_ls_sum += ls;
                fallback_ls_min = fallback_ls_min.min(ls);
                fallback_ls_cnt += 1;
            }
        }
    }

    if pop_ls_cnt > 0 {
        summary.mean_life_support_fulfillment = pop_ls_sum / f64::from(pop_ls_cnt);
        summary.min_life_support_fulfillment = pop_ls_min;
    } else if fallback_ls_cnt > 0 {
        summary.mean_life_support_fulfillment = fallback_ls_sum / f64::from(fallback_ls_cnt);
        summary.min_life_support_fulfillment = fallback_ls_min;
    } else {
        summary.mean_life_support_fulfillment = 1.0;
        summary.min_life_support_fulfillment = 1.0;
    }
}

pub(super) fn spawn_completed_stacks(
    world: &mut World,
    config: &EconomySolverConfig,
    scratch: &EconomySolverScratch,
) {
    for rec in &scratch.spawned_stacks {
        let spec = config.presets.get(&rec.preset_id);
        world.spawn(AssetStack {
            id: rec.stack_id,
            key: AssetStackKey {
                node_id: rec.target_node,
                archetype: rec.archetype,
                preset_id: rec.preset_id,
                owner_org_id: rec.owner_org_id,
                comms_layer: CommsLayer::PublicWeb,
            },
            count: 1,
            avg_condition_health: 1.0,
            utilization: 1.0,
            power_fulfillment: 1.0,
            compute_fulfillment: 1.0,
            stored_energy_gwh: 0.0,
            equipment_stock: 0.0,
            equity_shares: smallvec![(ActorId::Organisation(rec.owner_org_id), 1.0)],
            is_network_gateway: spec.is_some_and(|s| s.is_network_gateway),
            has_civil_kyc_registry: spec.is_some_and(|s| s.has_civil_kyc_registry),
            has_kyc_banking: spec.is_some_and(|s| s.has_kyc_banking),
        });

        if let Some(nodes) = scratch.body_nodes.get(&rec.target_node.body_id)
            && let Some(nw) = nodes.get(rec.target_node.node_index as usize)
            && nw.present
            && let Some(mut econ) = world.get_mut::<NodeEconomy>(nw.entity)
        {
            econ.assets.push(rec.stack_id);
        }
    }
}
