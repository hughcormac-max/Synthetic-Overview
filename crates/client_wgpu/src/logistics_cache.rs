//! Cached Earth Layer 2 logistics overlay data, per-node stockpile snapshots, and inspector formatting.

use glam::DVec3;
use sim_core::{
    ChokepointId, ChokepointKind, ChokepointStatus, CommodityTier, CorridorId, EARTH_NODE_COUNT,
    NodeEconomy, OrganisationId, ResourceCategory, StockpileGrid, SurfaceLogisticsGraph,
    SurfaceNodeId, TransportMode,
};
use sim_data::{EARTH_ID, lat_lon_deg_to_unit_pos};

/// Maximum number of top stockpile cells retained per node for inspector telemetry.
pub const TOP_STOCKPILE_LIMIT: usize = 3;

/// Cached Layer 2 transport corridor on Earth for O(1) per-frame dot-chain rendering.
#[derive(Debug, Clone, PartialEq)]
pub struct CachedCorridor {
    pub id: CorridorId,
    pub mode: TransportMode,
    pub path_nodes: Vec<u32>,
    pub distance_km: f64,
    pub delay_days: u32,
    pub in_transit_kt: f64,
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

/// Extracts Earth's corridors, chokepoints, and stalled cargo into `out`, reusing allocations.
pub fn extract_logistics_overlay(
    graph: &SurfaceLogisticsGraph,
    out: &mut LogisticsOverlayCache,
) {
    out.corridors.clear();
    out.chokepoints.clear();
    out.stalled_cargo.clear();

    for corridor in &graph.corridors {
        if corridor.origin.body_id != EARTH_ID || corridor.destination.body_id != EARTH_ID {
            continue;
        }
        let mut path_nodes: Vec<u32> = corridor
            .path
            .iter()
            .filter(|n| n.body_id == EARTH_ID)
            .map(|n| n.node_index)
            .collect();
        if path_nodes.len() < 2 {
            path_nodes.clear();
            path_nodes.push(corridor.origin.node_index);
            path_nodes.push(corridor.destination.node_index);
        }
        let in_transit_kt = corridor.in_transit.iter().map(|(_, b)| b.mass_kt).sum();
        out.corridors.push(CachedCorridor {
            id: corridor.id,
            mode: corridor.mode,
            path_nodes,
            distance_km: corridor.distance_km,
            delay_days: corridor.delay_days,
            in_transit_kt,
        });
    }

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
pub fn sync_earth_logistics_from_iter<'a>(
    economies: impl Iterator<Item = (SurfaceNodeId, &'a NodeEconomy)>,
    graph: Option<&SurfaceLogisticsGraph>,
    overlay: &mut LogisticsOverlayCache,
    node_snapshots: &mut Vec<NodeLogisticsSnapshot>,
) -> bool {
    let mut has_any = false;
    if node_snapshots.len() < EARTH_NODE_COUNT as usize {
        node_snapshots.resize_with(EARTH_NODE_COUNT as usize, NodeLogisticsSnapshot::default);
    }
    for (node_id, econ) in economies {
        if node_id.body_id == EARTH_ID
            && let Some(slot) = node_snapshots.get_mut(node_id.node_index as usize)
        {
            slot.set_from_economy(econ);
            has_any = true;
        }
    }
    if let Some(g) = graph {
        extract_logistics_overlay(g, overlay);
        apply_graph_to_node_snapshots(g, node_snapshots);
        has_any = true;
    }
    if !has_any {
        node_snapshots.clear();
    }
    has_any
}

