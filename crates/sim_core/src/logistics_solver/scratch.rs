//! Reusable zero-allocation ECS scratch state, active-node extraction, and sparse writeback
//! for `step_daily_logistics`.

use std::collections::{HashMap, HashSet};

use bevy_ecs::prelude::{Entity, Resource, World};
use smallvec::SmallVec;

use crate::assets::{ClassCFleetKind, ScalarFleetPool};
use crate::logistics::{
    CargoBatch, ChokepointStatus, SurfaceLogisticsGraph, TransportMode,
};
use crate::logistics_solver::LogisticsSummaryAccum;
use crate::logistics_solver::graph_extract::{is_chokepoint_blocked, ordered_pair};
use crate::logistics_solver::types::LogisticsSolverConfig;
use crate::resources::{
    COMMODITY_TIER_COUNT, CommodityId, CommodityTier, RESOURCE_CATEGORY_COUNT, ResourceCategory,
    StockpileGrid, evaluate_potential_curve,
};
use crate::types::{
    AstroNodeId, ChokepointId, CorridorId, FleetPoolId, OrganisationId, SurfaceDomain,
    SurfaceNodeId,
};
use crate::world::{NodeEconomy, NodeEnvironment, NodeSociety, NodeSpatial};

pub(super) const CELL_COUNT: usize = RESOURCE_CATEGORY_COUNT * COMMODITY_TIER_COUNT;

#[inline]
pub(super) const fn cell_flat_idx(cat: usize, tier: usize) -> usize {
    cat * COMMODITY_TIER_COUNT + tier
}

/// Active surface node working copy cached in `LogisticsSolverScratch`.
pub(super) struct NodeWork {
    pub entity: Entity,
    pub id: SurfaceNodeId,
    pub substrate: SurfaceDomain,
    pub sovereign_org: Option<OrganisationId>,
    pub neighbors: SmallVec<[(SurfaceNodeId, f32); 8]>,
    pub stockpiles: StockpileGrid,
    pub dirty_mask: u64,
}

impl NodeWork {
    #[inline]
    pub fn mark_dirty(&mut self, cat: usize, tier: usize) {
        self.dirty_mask |= 1u64 << cell_flat_idx(cat, tier);
    }
}

/// Active `ScalarFleetPool` working snapshot for Pass 3 normalization.
#[derive(Debug, Clone, Copy)]
pub(super) struct FleetWork {
    pub id: FleetPoolId,
    pub kind: ClassCFleetKind,
    pub owner_org_id: OrganisationId,
    pub body_id: AstroNodeId,
    pub available_kt_km_day: f64,
}

/// Candidate directed commodity flow generated in Pass 2 and normalized/committed in Pass 3.
#[derive(Debug, Clone)]
pub(super) struct FlowCandidate {
    pub origin_slot: usize,
    pub dest_slot: usize,
    pub commodity: CommodityId,
    pub mode: TransportMode,
    pub corridor_idx: Option<usize>,
    pub feeder_edge_idx: Option<usize>,
    pub distance_km: f64,
    pub delay_days: u32,
    pub fleet_slot: Option<usize>,
    pub fuel_commodity: Option<CommodityId>,
    pub fuel_per_kt: f64,
    pub desired_kt: f64,
}

/// Persistent ECS scratch resource reused across daily ticks to avoid per-tick heap allocations.
#[derive(Resource, Default)]
pub(super) struct LogisticsSolverScratch {
    pub corridor_endpoints: HashSet<SurfaceNodeId>,
    pub stalled_corridors: HashSet<CorridorId>,
    pub nodes: Vec<NodeWork>,
    pub node_index: HashMap<SurfaceNodeId, usize>,
    pub fleets: Vec<FleetWork>,
    pub chokepoint_index: HashMap<ChokepointId, usize>,
    pub chokepoint_blocked: Vec<bool>,
    pub chokepoint_caps: Vec<f64>,
    pub blocked_edges: HashMap<AstroNodeId, HashSet<(u32, u32)>>,
    pub corridor_order: Vec<usize>,
    pub candidates: Vec<FlowCandidate>,
    pub feeder_edge_caps: Vec<f64>,
    pub deferred_batches: Vec<(u64, CargoBatch)>,
    pub summary_acc: LogisticsSummaryAccum,

    // Pass 3 flat normalization buffers
    pub export_sum: Vec<f64>,
    pub fuel_sum: Vec<f64>,
    pub headroom_sum: Vec<f64>,
    pub corridor_sum: Vec<f64>,
    pub feeder_edge_sum: Vec<f64>,
    pub chokepoint_sum: Vec<f64>,
    pub fleet_sum: Vec<f64>,
    pub export_scale: Vec<f64>,
    pub combined_scale: Vec<f64>,
    pub headroom_scale: Vec<f64>,
    pub corridor_scale: Vec<f64>,
    pub feeder_edge_scale: Vec<f64>,
    pub chokepoint_scale: Vec<f64>,
    pub fleet_scale: Vec<f64>,
}

impl LogisticsSolverScratch {
    pub fn begin_step(&mut self) {
        self.corridor_endpoints.clear();
        self.stalled_corridors.clear();
        self.nodes.clear();
        self.node_index.clear();
        self.fleets.clear();
        self.chokepoint_index.clear();
        self.chokepoint_blocked.clear();
        self.chokepoint_caps.clear();
        for set in self.blocked_edges.values_mut() {
            set.clear();
        }
        self.corridor_order.clear();
        self.candidates.clear();
        self.feeder_edge_caps.clear();
        self.deferred_batches.clear();
        self.summary_acc.reset();
    }

    pub fn prepare_pass3_buffers(&mut self, corridor_count: usize, cp_count: usize) {
        let nc = self.nodes.len() * CELL_COUNT;
        reset_zero(&mut self.export_sum, nc);
        reset_zero(&mut self.fuel_sum, nc);
        reset_zero(&mut self.headroom_sum, nc);
        reset_zero(&mut self.corridor_sum, corridor_count);
        reset_zero(&mut self.feeder_edge_sum, self.feeder_edge_caps.len());
        reset_zero(&mut self.chokepoint_sum, cp_count);
        reset_zero(&mut self.fleet_sum, self.fleets.len());
        reset_one(&mut self.export_scale, nc);
        reset_one(&mut self.combined_scale, nc);
        reset_one(&mut self.headroom_scale, nc);
        reset_one(&mut self.corridor_scale, corridor_count);
        reset_one(&mut self.feeder_edge_scale, self.feeder_edge_caps.len());
        reset_one(&mut self.chokepoint_scale, cp_count);
        reset_one(&mut self.fleet_scale, self.fleets.len());
    }
}

fn reset_zero(buf: &mut Vec<f64>, len: usize) {
    buf.clear();
    buf.resize(len, 0.0);
}

fn reset_one(buf: &mut Vec<f64>, len: usize) {
    buf.clear();
    buf.resize(len, 1.0);
}

/// Extracts active surface nodes (skipping empty `Hydrospheric` nodes), fleet pools,
/// chokepoint indices, and canonical corridor ordering into `scratch`.
pub(super) fn extract_active_world(
    world: &mut World,
    graph: &SurfaceLogisticsGraph,
    scratch: &mut LogisticsSolverScratch,
) {
    for c in &graph.corridors {
        scratch.corridor_endpoints.insert(c.origin);
        scratch.corridor_endpoints.insert(c.destination);
    }
    for (key, entry) in &graph.stalled_cargo {
        if !entry.batches.is_empty() {
            scratch.stalled_corridors.insert(key.corridor_id);
        }
    }

    for (idx, cp) in graph.chokepoints.iter().enumerate() {
        scratch.chokepoint_index.insert(cp.id, idx);
        let blocked = is_chokepoint_blocked(cp.status);
        scratch.chokepoint_blocked.push(blocked);
        let cap = match cp.status {
            ChokepointStatus::Open => cp.daily_cap_kt.max(0.0),
            ChokepointStatus::Restricted => (cp.daily_cap_kt * 0.5).max(0.0),
            ChokepointStatus::Closed | ChokepointStatus::Blockaded => 0.0,
        };
        scratch.chokepoint_caps.push(cap);
        if blocked {
            let body_id = cp.resolved_edge.0.body_id;
            let set = scratch.blocked_edges.entry(body_id).or_default();
            set.insert(ordered_pair(
                cp.resolved_edge.0.node_index,
                cp.resolved_edge.1.node_index,
            ));
            for &(u, v) in &cp.gated_edges {
                if u.body_id == body_id && v.body_id == body_id {
                    set.insert(ordered_pair(u.node_index, v.node_index));
                }
            }
        }
    }

    scratch.corridor_order.extend(0..graph.corridors.len());
    scratch
        .corridor_order
        .sort_unstable_by_key(|&idx| graph.corridors[idx].id);

    {
        let mut q_fleet = world.query::<&ScalarFleetPool>();
        for pool in q_fleet.iter(world) {
            scratch.fleets.push(FleetWork {
                id: pool.id,
                kind: pool.kind,
                owner_org_id: pool.owner_org_id,
                body_id: pool.body_id,
                available_kt_km_day: pool.available_capacity_kt_km_day(),
            });
        }
        scratch.fleets.sort_unstable_by_key(|f| f.id);
    }

    {
        let mut q = world.query::<(
            Entity,
            &NodeSpatial,
            &NodeEnvironment,
            Option<&NodeSociety>,
            &NodeEconomy,
        )>();
        for (entity, spatial, env, soc, econ) in q.iter(world) {
            let is_endpoint = scratch.corridor_endpoints.contains(&spatial.id);
            if env.substrate == SurfaceDomain::Hydrospheric
                && !is_endpoint
                && !has_any_active_cell(&econ.stockpiles)
            {
                continue;
            }
            if !is_endpoint && !has_any_active_cell(&econ.stockpiles) {
                continue;
            }
            let mut neighbors = spatial.neighbors.clone();
            neighbors.sort_unstable_by_key(|&(nid, _)| nid);
            scratch.nodes.push(NodeWork {
                entity,
                id: spatial.id,
                substrate: env.substrate,
                sovereign_org: soc.and_then(|s| s.sovereign_org_id),
                neighbors,
                stockpiles: (*econ.stockpiles).clone(),
                dirty_mask: 0,
            });
        }
    }

    scratch.nodes.sort_unstable_by_key(|n| n.id);
    for (slot, node) in scratch.nodes.iter().enumerate() {
        scratch.node_index.insert(node.id, slot);
    }
}

fn has_any_active_cell(grid: &StockpileGrid) -> bool {
    grid.cells.iter().flatten().any(|c| {
        c.max_cap_kt > 0.0 || c.current_kt > 0.0 || c.incoming_in_transit_kt > 0.0
    })
}

/// Refreshes potentials on all modified cells and writes dirty cells back to ECS `NodeEconomy`.
pub(super) fn writeback_world(
    world: &mut World,
    config: &LogisticsSolverConfig,
    scratch: &mut LogisticsSolverScratch,
) {
    for node in &mut scratch.nodes {
        if node.dirty_mask == 0 {
            continue;
        }
        refresh_dirty_potentials(node, config);
        if let Some(mut econ) = world.get_mut::<NodeEconomy>(node.entity) {
            for cat in ResourceCategory::ALL {
                let ci = cat.index();
                for tier in CommodityTier::ALL {
                    let ti = tier.index();
                    if (node.dirty_mask & (1u64 << cell_flat_idx(ci, ti))) != 0 {
                        econ.stockpiles.cells[ci][ti] = node.stockpiles.cells[ci][ti];
                    }
                }
            }
        }
    }
}

pub(super) fn refresh_cell_potentials(
    cell: &mut crate::resources::StockpileCell,
    cid: CommodityId,
    config: &LogisticsSolverConfig,
) {
    if cell.max_cap_kt <= 0.0 {
        return;
    }
    let params = config.potential_params(cid);
    if let Ok(spot) = evaluate_potential_curve(
        cell.current_kt.max(0.0),
        cell.max_cap_kt,
        cell.target_buffer_kt,
        params,
    ) {
        cell.potential_spot = spot;
    }
    let pipe_stock = (cell.current_kt + cell.incoming_in_transit_kt).clamp(0.0, cell.max_cap_kt);
    if let Ok(pipe) = evaluate_potential_curve(
        pipe_stock,
        cell.max_cap_kt,
        cell.target_buffer_kt,
        params,
    ) {
        cell.potential_pipeline = pipe;
    }
}

fn refresh_dirty_potentials(node: &mut NodeWork, config: &LogisticsSolverConfig) {
    for cat in ResourceCategory::ALL {
        let ci = cat.index();
        for tier in CommodityTier::ALL {
            let ti = tier.index();
            if (node.dirty_mask & (1u64 << cell_flat_idx(ci, ti))) != 0 {
                let cid = CommodityId::new(cat, tier);
                refresh_cell_potentials(&mut node.stockpiles.cells[ci][ti], cid, config);
            }
        }
    }
}
