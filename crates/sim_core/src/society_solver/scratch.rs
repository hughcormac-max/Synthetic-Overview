//! Reusable zero-allocation ECS scratch buffers for `society_solver`,
//! skipping empty and `Hydrospheric` surface nodes.

use std::collections::HashMap;

use bevy_ecs::prelude::{Entity, Resource, World};

use crate::assets::{AssetStack, ClassAArchetype};
use crate::society::Sector;
use crate::types::{AssetPresetId, AssetStackId, OrganisationId, SurfaceDomain, SurfaceNodeId};
use crate::world::{NodeEconomy, NodeEnvironment, NodeSociety, NodeSpatial};

/// Per-node working record for one inhabited non-`Hydrospheric` `SurfaceNode`.
#[derive(Debug, Clone, Copy)]
pub(super) struct SocietyNodeWork {
    pub entity: Entity,
    pub node_id: SurfaceNodeId,
    pub life_support_fulfillment: f32,
    pub consumer_fulfillment: f32,
    pub household_cash: [f64; 5],
    pub stack_start: u32,
    pub stack_end: u32,
    pub school_capacity: f64,
    pub research_capacity: f64,
    pub hospital_capacity: f64,
    pub sector_demand: [f64; Sector::COUNT],
    pub sector_supply: [f64; Sector::COUNT],
}

/// Per-stack working record linked to an active inhabited `SurfaceNode`.
#[derive(Debug, Clone, Copy)]
pub(super) struct SocietyStackWork {
    pub node_work_idx: u32,
    pub id: AssetStackId,
    pub preset_id: AssetPresetId,
    pub archetype: ClassAArchetype,
    pub scale: f64,
}

/// Persistent reusable scratch buffers owned by `World` to avoid per-tick allocations.
#[derive(Resource, Debug, Default)]
pub struct SocietySolverScratch {
    pub(super) nodes: Vec<SocietyNodeWork>,
    pub(super) stacks: Vec<SocietyStackWork>,
    pub(super) node_lookup: HashMap<SurfaceNodeId, u32>,
    pub(super) rollup_order: Vec<(SurfaceNodeId, Entity, OrganisationId)>,
}

impl SocietySolverScratch {
    /// Clears transient per-tick buffers while retaining allocated capacities.
    pub(super) fn begin_step(&mut self) {
        self.nodes.clear();
        self.stacks.clear();
        self.node_lookup.clear();
    }
}

/// Extracts all inhabited non-`Hydrospheric` surface nodes and their live Class A stacks
/// in strict deterministic `SurfaceNodeId` / `AssetStackId` order.
pub(super) fn extract_society_world(world: &mut World, scratch: &mut SocietySolverScratch) {
    scratch.begin_step();
    collect_active_nodes(world, scratch);
    scratch.nodes.sort_unstable_by_key(|n| n.node_id);

    for (idx, nw) in scratch.nodes.iter().enumerate() {
        scratch.node_lookup.insert(nw.node_id, idx as u32);
    }

    collect_node_stacks(world, scratch);
    scratch
        .stacks
        .sort_unstable_by_key(|s| (s.node_work_idx, s.id));

    bind_stack_ranges_and_services(scratch);
}

fn collect_active_nodes(world: &mut World, scratch: &mut SocietySolverScratch) {
    let mut query = world.query::<(
        Entity,
        &NodeSpatial,
        &NodeSociety,
        Option<&NodeEnvironment>,
        Option<&NodeEconomy>,
    )>();

    for (entity, spatial, soc, env, econ) in query.iter(world) {
        let pop = soc.cohort.total_headcount();
        if pop == 0 {
            continue;
        }
        if env.is_some_and(|e| e.substrate == SurfaceDomain::Hydrospheric) {
            continue;
        }
        let (ls, cons, cash) = match econ {
            Some(e) => (
                e.life_support_fulfillment.clamp(0.0, 1.0),
                e.consumer_fulfillment.clamp(0.0, 1.0),
                e.household_cash.by_wealth_bucket,
            ),
            None => (1.0, 1.0, [0.0; 5]),
        };
        scratch.nodes.push(SocietyNodeWork {
            entity,
            node_id: spatial.id,
            life_support_fulfillment: ls,
            consumer_fulfillment: cons,
            household_cash: cash,
            stack_start: 0,
            stack_end: 0,
            school_capacity: 0.0,
            research_capacity: 0.0,
            hospital_capacity: 0.0,
            sector_demand: [0.0; Sector::COUNT],
            sector_supply: [0.0; Sector::COUNT],
        });
    }
}

fn collect_node_stacks(world: &mut World, scratch: &mut SocietySolverScratch) {
    let mut query = world.query::<&AssetStack>();
    for stack in query.iter(world) {
        if stack.count == 0 {
            continue;
        }
        let Some(&node_work_idx) = scratch.node_lookup.get(&stack.key.node_id) else {
            continue;
        };
        let util = f64::from(stack.utilization.clamp(0.0, 1.0));
        let health = f64::from(stack.avg_condition_health.clamp(0.0, 1.0));
        scratch.stacks.push(SocietyStackWork {
            node_work_idx,
            id: stack.id,
            preset_id: stack.key.preset_id,
            archetype: stack.key.archetype,
            scale: f64::from(stack.count) * util * health,
        });
    }
}

fn bind_stack_ranges_and_services(scratch: &mut SocietySolverScratch) {
    let mut cursor = 0usize;
    let stack_len = scratch.stacks.len();
    for (node_idx, nw) in scratch.nodes.iter_mut().enumerate() {
        let target = node_idx as u32;
        while cursor < stack_len && scratch.stacks[cursor].node_work_idx < target {
            cursor += 1;
        }
        let start = cursor;
        while cursor < stack_len && scratch.stacks[cursor].node_work_idx == target {
            let sw = scratch.stacks[cursor];
            match sw.archetype {
                ClassAArchetype::School => nw.school_capacity += sw.scale,
                ClassAArchetype::ResearchLab => nw.research_capacity += sw.scale,
                ClassAArchetype::Hospital => nw.hospital_capacity += sw.scale,
                _ => {}
            }
            cursor += 1;
        }
        nw.stack_start = start as u32;
        nw.stack_end = cursor as u32;
    }
}
