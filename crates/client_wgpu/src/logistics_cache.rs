//! Cached Earth Layer 2 logistics overlay data, per-node stockpile snapshots, and inspector formatting.

use std::collections::HashMap;

use glam::DVec3;
use sim_core::{
    ChokepointId, ChokepointKind, ChokepointStatus, CommodityId, CommodityTier, CorridorId,
    EARTH_NODE_COUNT, LogisticsStepTelemetry, NodeEconomy, OrganisationId, ResourceCategory,
    StockpileGrid, SurfaceLogisticsGraph, SurfaceNodeId, TransportMode,
};
use sim_data::{EARTH_ID, lat_lon_deg_to_unit_pos};

use crate::corridors::slerp_unit;
use crate::radar_picking::nearest_surface_node;
use crate::spatial_grid::BodySpatialGrid;

/// Maximum number of top stockpile cells retained per node for inspector telemetry.
pub const TOP_STOCKPILE_LIMIT: usize = 3;

/// Directional per-commodity flux along a cached Layer 2 corridor (`origin -> dest` = forward).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CorridorCommodityFlow {
    pub commodity: CommodityId,
    pub forward_kt: f64,
    pub reverse_kt: f64,
}

/// Cached daily directed `LocalFeeder` transfer on Earth.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CachedFeederFlow {
    pub origin: u32,
    pub dest: u32,
    pub commodity: CommodityId,
    pub mass_kt: f64,
}

/// Cached Layer 2 transport corridor on Earth for O(1) per-frame rendering and flow dashes.
#[derive(Debug, Clone, PartialEq)]
pub struct CachedCorridor {
    pub id: CorridorId,
    pub mode: TransportMode,
    pub origin_node: u32,
    pub dest_node: u32,
    pub path_nodes: Vec<u32>,
    pub distance_km: f64,
    pub delay_days: u32,
    pub in_transit_kt: f64,
    pub flows: Vec<CorridorCommodityFlow>,
}

/// Cached Earth maritime chokepoint anchor and operational state.
#[derive(Debug, Clone, PartialEq)]
pub struct CachedChokepoint {
    pub id: ChokepointId,
    pub slug: String,
    pub anchor_lat_deg: f64,
    pub anchor_lon_deg: f64,
    pub unit_pos: DVec3,
    pub kind: ChokepointKind,
    pub status: ChokepointStatus,
    pub sovereign_orgs: Vec<OrganisationId>,
    pub resolved_edge: (u32, u32),
}

/// Cached sparse blockade-stalled cargo marker anchored at `last_unblocked_node`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CachedStalledCargo {
    pub node_index: u32,
    pub corridor_id: CorridorId,
    pub mass_kt: f64,
    pub stalled_since_day: u64,
}

/// Cached Earth Layer 2 logistics overlay extracted from `SurfaceLogisticsGraph`.
#[derive(Debug, Clone, Default)]
pub struct LogisticsOverlayCache {
    pub corridors: Vec<CachedCorridor>,
    pub feeder_flows: Vec<CachedFeederFlow>,
    pub chokepoints: Vec<CachedChokepoint>,
    pub stalled_cargo: Vec<CachedStalledCargo>,
}

/// Read-only summary of one active `(ResourceCategory, CommodityTier)` stockpile cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StockpileSummaryCell {
    pub category: ResourceCategory,
    pub tier: CommodityTier,
    pub current_kt: f64,
    pub max_cap_kt: f64,
    pub potential_spot: f64,
    pub potential_pipeline: f64,
}

/// Attached Layer 2 trunk corridor counts grouped by conveyance mode (`R/P/M/A`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CorridorModeCounts {
    pub rail: u16,
    pub pipeline: u16,
    pub maritime: u16,
    pub air_cargo: u16,
}

impl CorridorModeCounts {
    pub const fn total(self) -> u32 {
        (self.rail as u32)
            + (self.pipeline as u32)
            + (self.maritime as u32)
            + (self.air_cargo as u32)
    }

    pub fn increment(&mut self, mode: TransportMode) {
        match mode {
            TransportMode::Rail => self.rail = self.rail.saturating_add(1),
            TransportMode::Pipeline => self.pipeline = self.pipeline.saturating_add(1),
            TransportMode::Maritime => self.maritime = self.maritime.saturating_add(1),
            TransportMode::AirCargo => self.air_cargo = self.air_cargo.saturating_add(1),
            TransportMode::LocalFeeder => {}
        }
    }
}

/// Per-node read-only economy and logistics snapshot for the node inspector.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeLogisticsSnapshot {
    pub top_stockpiles: Vec<StockpileSummaryCell>,
    pub local_logistics_throughput: f32,
    pub life_support_fulfillment: f32,
    pub consumer_fulfillment: f32,
    pub corridor_counts: CorridorModeCounts,
    pub chokepoint: Option<(String, ChokepointStatus)>,
    pub stalled_cargo_kt: f64,
}

impl NodeLogisticsSnapshot {
    /// Returns `true` when this node carries any non-trivial economy or logistics telemetry.
    pub fn has_telemetry(&self) -> bool {
        !self.top_stockpiles.is_empty()
            || self.local_logistics_throughput > 0.0
            || self.corridor_counts.total() > 0
            || self.chokepoint.is_some()
            || self.stalled_cargo_kt > 1.0e-6
    }

    /// Populates the node-local economy fields from a `NodeEconomy` component.
    pub fn set_from_economy(&mut self, econ: &NodeEconomy) {
        self.top_stockpiles = extract_top_stockpiles(&econ.stockpiles);
        self.local_logistics_throughput = econ.local_logistics_throughput;
        self.life_support_fulfillment = econ.life_support_fulfillment;
        self.consumer_fulfillment = econ.consumer_fulfillment;
    }
}

/// Snaps a 2-node great-circle `AirCargo` corridor onto the body's Fibonacci `SurfaceNode`s.
pub fn snap_air_cargo_path_nodes(
    origin: u32,
    dest: u32,
    unit_positions: &[DVec3],
    spatial_grid: &BodySpatialGrid,
    radius_km: f64,
) -> Vec<u32> {
    if origin == dest {
        return vec![origin];
    }
    let (Some(&u_start), Some(&u_end)) = (
        unit_positions.get(origin as usize),
        unit_positions.get(dest as usize),
    ) else {
        return vec![origin, dest];
    };
    let arc_km = u_start.dot(u_end).clamp(-1.0, 1.0).acos() * radius_km.max(1.0);
    let steps = ((arc_km / 110.0).ceil() as usize).clamp(2, 192);
    let mut snapped = Vec::with_capacity(steps + 1);
    snapped.push(origin);
    let node_count = unit_positions.len() as u32;
    for s in 1..steps {
        let t = s as f64 / steps as f64;
        let sample = slerp_unit(u_start, u_end, t);
        if let Some((idx, _)) = nearest_surface_node(sample, spatial_grid, node_count)
            && snapped.last().copied() != Some(idx)
        {
            snapped.push(idx);
        }
    }
    if snapped.last().copied() != Some(dest) {
        snapped.push(dest);
    }
    snapped
}

/// Optional Earth lattice context used to snap compact 2-node `AirCargo` paths to Fibonacci nodes.
pub type AirSnapContext<'a> = (&'a [DVec3], &'a BodySpatialGrid, f64);

/// Extracts Earth's corridors, directional flows, feeders, chokepoints, and stalled cargo into `out`.
pub fn extract_logistics_overlay(
    graph: &SurfaceLogisticsGraph,
    out: &mut LogisticsOverlayCache,
) {
    extract_logistics_overlay_with_telemetry(graph, None, None, out);
}

/// Extracts Earth's logistics overlay including daily `LogisticsStepTelemetry` and `AirCargo` snapping.
pub fn extract_logistics_overlay_with_telemetry(
    graph: &SurfaceLogisticsGraph,
    telemetry: Option<&LogisticsStepTelemetry>,
    snap_ctx: Option<AirSnapContext<'_>>,
    out: &mut LogisticsOverlayCache,
) {
    out.corridors.clear();
    out.feeder_flows.clear();
    out.chokepoints.clear();
    out.stalled_cargo.clear();

    let daily_by_corridor = telemetry.map_or_else(HashMap::new, |telem| {
        out.feeder_flows = collect_earth_feeder_flows(telem);
        collect_daily_corridor_flows(telem)
    });

    for corridor in &graph.corridors {
        if let Some(cached) = build_cached_corridor(corridor, &daily_by_corridor, snap_ctx) {
            out.corridors.push(cached);
        }
    }

    extract_chokepoints_and_stalled(graph, out);
}

fn collect_earth_feeder_flows(telemetry: &LogisticsStepTelemetry) -> Vec<CachedFeederFlow> {
    let mut feeder_map: HashMap<(u32, u32, CommodityId), f64> = HashMap::new();
    for ff in &telemetry.feeder_flows {
        if ff.origin.body_id != EARTH_ID || ff.destination.body_id != EARTH_ID {
            continue;
        }
        *feeder_map
            .entry((ff.origin.node_index, ff.destination.node_index, ff.commodity))
            .or_insert(0.0) += ff.mass_kt;
    }
    let mut items: Vec<CachedFeederFlow> = feeder_map
        .into_iter()
        .filter(|(_, m)| *m > 0.0)
        .map(|((origin, dest, commodity), mass_kt)| CachedFeederFlow {
            origin,
            dest,
            commodity,
            mass_kt,
        })
        .collect();
    items.sort_by_key(|f| (f.origin, f.dest, f.commodity));
    items
}

fn collect_daily_corridor_flows(
    telemetry: &LogisticsStepTelemetry,
) -> HashMap<CorridorId, Vec<(u32, CommodityId, f64)>> {
    let mut map: HashMap<CorridorId, Vec<(u32, CommodityId, f64)>> = HashMap::new();
    for rec in &telemetry.corridor_daily_flows {
        if rec.origin.body_id == EARTH_ID && rec.destination.body_id == EARTH_ID {
            map.entry(rec.corridor_id)
                .or_default()
                .push((rec.origin.node_index, rec.commodity, rec.mass_kt));
        }
    }
    map
}

fn build_cached_corridor(
    corridor: &sim_core::TransportCorridor,
    daily_by_corridor: &HashMap<CorridorId, Vec<(u32, CommodityId, f64)>>,
    snap_ctx: Option<AirSnapContext<'_>>,
) -> Option<CachedCorridor> {
    if corridor.origin.body_id != EARTH_ID || corridor.destination.body_id != EARTH_ID {
        return None;
    }
    let origin_node = corridor.origin.node_index;
    let dest_node = corridor.destination.node_index;
    let mut path_nodes: Vec<u32> = corridor
        .path
        .iter()
        .filter(|n| n.body_id == EARTH_ID)
        .map(|n| n.node_index)
        .collect();
    if path_nodes.len() < 2 {
        path_nodes.clear();
        path_nodes.push(origin_node);
        path_nodes.push(dest_node);
    }
    if corridor.mode == TransportMode::AirCargo
        && path_nodes.len() == 2
        && let Some((unit_pos, grid, radius_km)) = snap_ctx
    {
        path_nodes = snap_air_cargo_path_nodes(
            path_nodes[0], path_nodes[1], unit_pos, grid, radius_km,
        );
    }

    let mut flow_map: HashMap<CommodityId, (f64, f64)> = HashMap::new();
    let mut in_transit_kt = 0.0_f64;
    for (_, batch) in &corridor.in_transit {
        in_transit_kt += batch.mass_kt;
        let slot = flow_map.entry(batch.commodity).or_insert((0.0, 0.0));
        if batch.origin_node.node_index == path_nodes[0] {
            slot.0 += batch.mass_kt;
        } else {
            slot.1 += batch.mass_kt;
        }
    }
    if let Some(daily_recs) = daily_by_corridor.get(&corridor.id) {
        for &(orig_idx, commodity, mass_kt) in daily_recs {
            let slot = flow_map.entry(commodity).or_insert((0.0, 0.0));
            if orig_idx == path_nodes[0] {
                slot.0 = slot.0.max(mass_kt);
            } else {
                slot.1 = slot.1.max(mass_kt);
            }
        }
    }
    let mut flows: Vec<CorridorCommodityFlow> = flow_map
        .into_iter()
        .filter(|(_, (f, r))| *f > 0.0 || *r > 0.0)
        .map(|(commodity, (forward_kt, reverse_kt))| CorridorCommodityFlow {
            commodity,
            forward_kt,
            reverse_kt,
        })
        .collect();
    flows.sort_by_key(|f| f.commodity);

    Some(CachedCorridor {
        id: corridor.id,
        mode: corridor.mode,
        origin_node,
        dest_node,
        path_nodes,
        distance_km: corridor.distance_km,
        delay_days: corridor.delay_days,
        in_transit_kt,
        flows,
    })
}

fn extract_chokepoints_and_stalled(
    graph: &SurfaceLogisticsGraph,
    out: &mut LogisticsOverlayCache,
) {

    for cp in &graph.chokepoints {
        if cp.resolved_edge.0.body_id != EARTH_ID {
            continue;
        }
        out.chokepoints.push(CachedChokepoint {
            id: cp.id,
            slug: cp.slug.clone(),
            anchor_lat_deg: cp.anchor_lat_deg,
            anchor_lon_deg: cp.anchor_lon_deg,
            unit_pos: lat_lon_deg_to_unit_pos(cp.anchor_lat_deg, cp.anchor_lon_deg),
            kind: cp.kind,
            status: cp.status,
            sovereign_orgs: cp.sovereign_orgs.iter().copied().collect(),
            resolved_edge: (cp.resolved_edge.0.node_index, cp.resolved_edge.1.node_index),
        });
    }

    for (key, entry) in &graph.stalled_cargo {
        if key.last_unblocked_node.body_id != EARTH_ID {
            continue;
        }
        let mass_kt: f64 = entry.batches.iter().map(|b| b.mass_kt).sum();
        if mass_kt > 0.0 || !entry.batches.is_empty() {
            out.stalled_cargo.push(CachedStalledCargo {
                node_index: key.last_unblocked_node.node_index,
                corridor_id: key.corridor_id,
                mass_kt,
                stalled_since_day: entry.stalled_since_day,
            });
        }
    }
    out.stalled_cargo
        .sort_unstable_by_key(|entry| (entry.node_index, entry.corridor_id.0));
}

/// Extracts up to `TOP_STOCKPILE_LIMIT` active cells sorted by on-hand mass then fill ratio.
pub fn extract_top_stockpiles(grid: &StockpileGrid) -> Vec<StockpileSummaryCell> {
    let mut active = Vec::new();
    for category in ResourceCategory::ALL {
        let row = &grid.cells[category.index()];
        for tier in CommodityTier::ALL {
            let cell = row[tier.index()];
            if cell.current_kt <= 1.0e-9 && cell.max_cap_kt <= 1.0e-9 {
                continue;
            }
            active.push(StockpileSummaryCell {
                category,
                tier,
                current_kt: cell.current_kt,
                max_cap_kt: cell.max_cap_kt,
                potential_spot: cell.potential_spot,
                potential_pipeline: cell.potential_pipeline,
            });
        }
    }
    active.sort_by(|a, b| {
        let fill_a = a.current_kt / a.max_cap_kt.max(1.0e-9);
        let fill_b = b.current_kt / b.max_cap_kt.max(1.0e-9);
        b.current_kt
            .total_cmp(&a.current_kt)
            .then_with(|| fill_b.total_cmp(&fill_a))
            .then_with(|| b.max_cap_kt.total_cmp(&a.max_cap_kt))
            .then_with(|| a.category.cmp(&b.category))
            .then_with(|| a.tier.cmp(&b.tier))
    });
    active.truncate(TOP_STOCKPILE_LIMIT);
    active
}

/// Populates corridor counts, attached chokepoints, and stalled cargo onto Earth node snapshots.
pub fn apply_graph_to_node_snapshots(
    graph: &SurfaceLogisticsGraph,
    snapshots: &mut Vec<NodeLogisticsSnapshot>,
) {
    if snapshots.len() < EARTH_NODE_COUNT as usize {
        snapshots.resize_with(EARTH_NODE_COUNT as usize, NodeLogisticsSnapshot::default);
    }
    for snap in snapshots.iter_mut() {
        snap.corridor_counts = CorridorModeCounts::default();
        snap.chokepoint = None;
        snap.stalled_cargo_kt = 0.0;
    }

    let mut seen_nodes = Vec::new();
    for corridor in &graph.corridors {
        if corridor.origin.body_id != EARTH_ID || corridor.destination.body_id != EARTH_ID {
            continue;
        }
        seen_nodes.clear();
        if corridor.path.is_empty() {
            seen_nodes.push(corridor.origin.node_index);
            seen_nodes.push(corridor.destination.node_index);
        } else {
            seen_nodes.extend(
                corridor
                    .path
                    .iter()
                    .filter(|n| n.body_id == EARTH_ID)
                    .map(|n| n.node_index),
            );
        }
        seen_nodes.sort_unstable();
        seen_nodes.dedup();
        for &node_idx in &seen_nodes {
            if let Some(snap) = snapshots.get_mut(node_idx as usize) {
                snap.corridor_counts.increment(corridor.mode);
            }
        }
    }

    for cp in &graph.chokepoints {
        if cp.resolved_edge.0.body_id != EARTH_ID {
            continue;
        }
        for node_idx in [cp.resolved_edge.0.node_index, cp.resolved_edge.1.node_index] {
            if let Some(snap) = snapshots.get_mut(node_idx as usize) {
                snap.chokepoint = Some((cp.slug.clone(), cp.status));
            }
        }
        for &(a, b) in &cp.gated_edges {
            for node in [a, b] {
                if node.body_id == EARTH_ID
                    && let Some(snap) = snapshots.get_mut(node.node_index as usize)
                    && snap.chokepoint.is_none()
                {
                    snap.chokepoint = Some((cp.slug.clone(), cp.status));
                }
            }
        }
    }

    for (key, entry) in &graph.stalled_cargo {
        if key.last_unblocked_node.body_id != EARTH_ID {
            continue;
        }
        if let Some(snap) = snapshots.get_mut(key.last_unblocked_node.node_index as usize) {
            let mass_kt: f64 = entry.batches.iter().map(|b| b.mass_kt).sum();
            snap.stalled_cargo_kt += mass_kt;
        }
    }
}

/// Syncs Earth `LogisticsOverlayCache` and per-node `NodeLogisticsSnapshot`s from ECS iterators.
#[allow(clippy::too_many_arguments)]
pub fn sync_earth_logistics_from_iter<'a>(
    economies: impl Iterator<Item = (SurfaceNodeId, &'a NodeEconomy)>,
    graph: Option<&SurfaceLogisticsGraph>,
    telemetry: Option<&LogisticsStepTelemetry>,
    p_base: Option<&[[f64; 4]; 13]>,
    snap_ctx: Option<AirSnapContext<'_>>,
    overlay: &mut LogisticsOverlayCache,
    node_snapshots: &mut Vec<NodeLogisticsSnapshot>,
    potentials: &mut crate::overlay_caches::NodePotentialTable,
) -> bool {
    let mut has_any = false;
    if node_snapshots.len() < EARTH_NODE_COUNT as usize {
        node_snapshots.resize_with(EARTH_NODE_COUNT as usize, NodeLogisticsSnapshot::default);
    }
    if p_base.is_some() {
        potentials.ensure_earth_len();
    }
    for (node_id, econ) in economies {
        if node_id.body_id == EARTH_ID
            && let Some(slot) = node_snapshots.get_mut(node_id.node_index as usize)
        {
            slot.set_from_economy(econ);
            if let Some(pb) = p_base {
                potentials.set_from_economy(node_id.node_index as usize, &econ.stockpiles, pb);
            }
            has_any = true;
        }
    }
    if let Some(g) = graph {
        extract_logistics_overlay_with_telemetry(g, telemetry, snap_ctx, overlay);
        apply_graph_to_node_snapshots(g, node_snapshots);
        has_any = true;
    }
    if !has_any {
        node_snapshots.clear();
    }
    has_any
}

