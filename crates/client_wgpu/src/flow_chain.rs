//! Selected-node chain isolation (`Off` / `1-Hop` / `Full Chain`) across logistics & power.

use std::collections::{HashMap, HashSet, VecDeque};

use sim_core::{CorridorId, RESOURCE_CATEGORY_COUNT, ResourceCategory};

use crate::logistics_cache::LogisticsOverlayCache;
use crate::overlay_caches::{EarthRecipeCache, PowerOverlayCache};
use crate::overlay_state::{ChainIsolationMode, OverlayState};

/// Highlight mask produced by `compute_chain_isolation_mask` for dimming unrelated geometry.
#[derive(Debug, Clone, Default)]
pub struct ChainIsolationMask {
    pub active: bool,
    pub selected_node: u32,
    pub highlighted_nodes: HashSet<u32>,
    pub highlighted_node_flags: Vec<u8>,
    pub highlighted_corridors: HashSet<CorridorId>,
    pub highlighted_feeders: HashSet<(u32, u32)>,
    pub highlighted_power_edges: HashSet<CorridorId>,
}

impl ChainIsolationMask {
    /// Returns `true` when node `idx` belongs to the highlighted chain (or isolation is off).
    #[inline]
    pub fn node_highlighted(&self, idx: u32) -> bool {
        if !self.active {
            return true;
        }
        if let Some(&flag) = self.highlighted_node_flags.get(idx as usize) {
            return flag != 0;
        }
        self.highlighted_nodes.contains(&idx)
    }

    /// Returns `true` when corridor `id` belongs to the highlighted chain (or isolation is off).
    pub fn corridor_highlighted(&self, id: CorridorId) -> bool {
        !self.active || self.highlighted_corridors.contains(&id)
    }

    /// Returns `true` when directed feeder `(origin, dest)` is highlighted (or isolation is off).
    pub fn feeder_highlighted(&self, origin: u32, dest: u32) -> bool {
        !self.active || self.highlighted_feeders.contains(&(origin, dest))
    }

    /// Returns `true` when power corridor `id` is highlighted (or isolation is off).
    pub fn power_edge_highlighted(&self, id: CorridorId) -> bool {
        !self.active || self.highlighted_power_edges.contains(&id)
    }
}

#[derive(Debug, Clone, Copy)]
enum FlowEdgeKind {
    Corridor(CorridorId),
    Feeder(u32, u32),
}

#[derive(Debug, Clone, Copy)]
struct DirectedCatEdge {
    peer: u32,
    category: ResourceCategory,
    kind: FlowEdgeKind,
}

/// Computes `Off` / `1-Hop` / `Full Chain` highlighting for an Earth `SurfaceNode`.
pub fn compute_chain_isolation_mask(
    selected_earth_node: Option<u32>,
    overlays: &OverlayState,
    logistics: &LogisticsOverlayCache,
    power: &PowerOverlayCache,
    recipes: &EarthRecipeCache,
) -> ChainIsolationMask {
    let Some(sel) = selected_earth_node else {
        return ChainIsolationMask::default();
    };
    if overlays.chain_isolation == ChainIsolationMode::Off {
        return ChainIsolationMask::default();
    }

    let mut mask = ChainIsolationMask {
        active: true,
        selected_node: sel,
        ..ChainIsolationMask::default()
    };
    mask.highlighted_nodes.insert(sel);

    match overlays.chain_isolation {
        ChainIsolationMode::Off => unreachable!(),
        ChainIsolationMode::OneHop => {
            populate_one_hop(sel, overlays, logistics, power, &mut mask);
        }
        ChainIsolationMode::FullChain => {
            populate_full_chain(sel, overlays, logistics, power, recipes, &mut mask);
        }
    }
    let max_node = mask.highlighted_nodes.iter().copied().max().unwrap_or(sel);
    let len = (sim_core::EARTH_NODE_COUNT.max(max_node.saturating_add(1))) as usize;
    mask.highlighted_node_flags.resize(len, 0);
    mask.highlighted_node_flags.fill(0);
    for &n in &mask.highlighted_nodes {
        if let Some(slot) = mask.highlighted_node_flags.get_mut(n as usize) {
            *slot = 1;
        }
    }
    mask
}

fn flow_passes_filter(
    cat: ResourceCategory,
    tier: sim_core::CommodityTier,
    overlays: &OverlayState,
) -> bool {
    overlays.is_resource_enabled(cat) && overlays.tier_filter.matches(tier)
}

fn populate_one_hop(
    sel: u32,
    overlays: &OverlayState,
    logistics: &LogisticsOverlayCache,
    power: &PowerOverlayCache,
    mask: &mut ChainIsolationMask,
) {
    if overlays.show_logistics && overlays.any_resource_enabled() {
        for corr in &logistics.corridors {
            let has_active_flow = corr.flows.iter().any(|f| {
                (f.forward_kt > 0.0 || f.reverse_kt > 0.0)
                    && flow_passes_filter(f.commodity.category, f.commodity.tier, overlays)
            });
            if !has_active_flow {
                continue;
            }
            if corr.origin_node == sel
                || corr.dest_node == sel
                || corr.path_nodes.contains(&sel)
            {
                mask.highlighted_corridors.insert(corr.id);
                for &n in &corr.path_nodes {
                    mask.highlighted_nodes.insert(n);
                }
            }
        }
        for ff in &logistics.feeder_flows {
            if ff.mass_kt > 0.0
                && flow_passes_filter(ff.commodity.category, ff.commodity.tier, overlays)
                && (ff.origin == sel || ff.dest == sel)
            {
                mask.highlighted_feeders.insert((ff.origin, ff.dest));
                mask.highlighted_nodes.insert(ff.origin);
                mask.highlighted_nodes.insert(ff.dest);
            }
        }
    }
    if overlays.show_power {
        for pe in &power.edges {
            if pe.operational && (pe.node_a == sel || pe.node_b == sel) {
                mask.highlighted_power_edges.insert(pe.corridor_id);
                mask.highlighted_nodes.insert(pe.node_a);
                mask.highlighted_nodes.insert(pe.node_b);
            }
        }
    }
}

fn populate_full_chain(
    sel: u32,
    overlays: &OverlayState,
    logistics: &LogisticsOverlayCache,
    power: &PowerOverlayCache,
    recipes: &EarthRecipeCache,
    mask: &mut ChainIsolationMask,
) {
    if overlays.show_logistics && overlays.any_resource_enabled() {
        let (incoming, outgoing, corridor_paths) = build_directed_logistics_adj(overlays, logistics);
        let (up_seeds, down_seeds) = seed_transit_corridors(sel, overlays, logistics, mask);
        walk_directional_chain(
            sel, true, &up_seeds, &incoming, &corridor_paths, recipes, mask,
        );
        walk_directional_chain(
            sel, false, &down_seeds, &outgoing, &corridor_paths, recipes, mask,
        );
    }
    if overlays.show_power {
        walk_power_chain(sel, power, mask);
    }
}

type ChainSeedList = Vec<(u32, ResourceCategory)>;

/// Seeds upstream/downstream BFS for any active corridor passing through an intermediate node `sel`.
fn seed_transit_corridors(
    sel: u32,
    overlays: &OverlayState,
    logistics: &LogisticsOverlayCache,
    mask: &mut ChainIsolationMask,
) -> (ChainSeedList, ChainSeedList) {
    let mut up_seeds = Vec::new();
    let mut down_seeds = Vec::new();
    for corr in &logistics.corridors {
        if !corr.path_nodes.contains(&sel) {
            continue;
        }
        let mut any = false;
        for f in &corr.flows {
            if !flow_passes_filter(f.commodity.category, f.commodity.tier, overlays) {
                continue;
            }
            let cat = f.commodity.category;
            if f.forward_kt > 0.0 {
                any = true;
                up_seeds.push((corr.origin_node, cat));
                down_seeds.push((corr.dest_node, cat));
            }
            if f.reverse_kt > 0.0 {
                any = true;
                up_seeds.push((corr.dest_node, cat));
                down_seeds.push((corr.origin_node, cat));
            }
        }
        if any {
            mask.highlighted_corridors.insert(corr.id);
            for &n in &corr.path_nodes {
                mask.highlighted_nodes.insert(n);
            }
        }
    }
    (up_seeds, down_seeds)
}

type LogisticsAdj = (
    HashMap<u32, Vec<DirectedCatEdge>>,
    HashMap<u32, Vec<DirectedCatEdge>>,
    HashMap<CorridorId, Vec<u32>>,
);

fn build_directed_logistics_adj(
    overlays: &OverlayState,
    logistics: &LogisticsOverlayCache,
) -> LogisticsAdj {
    let mut incoming: HashMap<u32, Vec<DirectedCatEdge>> = HashMap::new();
    let mut outgoing: HashMap<u32, Vec<DirectedCatEdge>> = HashMap::new();
    let mut corridor_paths: HashMap<CorridorId, Vec<u32>> = HashMap::new();

    for corr in &logistics.corridors {
        let mut any = false;
        for f in &corr.flows {
            if !flow_passes_filter(f.commodity.category, f.commodity.tier, overlays) {
                continue;
            }
            let cat = f.commodity.category;
            let kind = FlowEdgeKind::Corridor(corr.id);
            if f.forward_kt > 0.0 {
                any = true;
                outgoing.entry(corr.origin_node).or_default().push(DirectedCatEdge {
                    peer: corr.dest_node,
                    category: cat,
                    kind,
                });
                incoming.entry(corr.dest_node).or_default().push(DirectedCatEdge {
                    peer: corr.origin_node,
                    category: cat,
                    kind,
                });
            }
            if f.reverse_kt > 0.0 {
                any = true;
                outgoing.entry(corr.dest_node).or_default().push(DirectedCatEdge {
                    peer: corr.origin_node,
                    category: cat,
                    kind,
                });
                incoming.entry(corr.origin_node).or_default().push(DirectedCatEdge {
                    peer: corr.dest_node,
                    category: cat,
                    kind,
                });
            }
        }
        if any {
            corridor_paths.insert(corr.id, corr.path_nodes.clone());
        }
    }

    for ff in &logistics.feeder_flows {
        if ff.mass_kt <= 0.0
            || !flow_passes_filter(ff.commodity.category, ff.commodity.tier, overlays)
        {
            continue;
        }
        let kind = FlowEdgeKind::Feeder(ff.origin, ff.dest);
        let cat = ff.commodity.category;
        outgoing.entry(ff.origin).or_default().push(DirectedCatEdge {
            peer: ff.dest,
            category: cat,
            kind,
        });
        incoming.entry(ff.dest).or_default().push(DirectedCatEdge {
            peer: ff.origin,
            category: cat,
            kind,
        });
    }

    (incoming, outgoing, corridor_paths)
}

fn walk_directional_chain(
    sel: u32,
    upstream: bool,
    extra_seeds: &[(u32, ResourceCategory)],
    adj: &HashMap<u32, Vec<DirectedCatEdge>>,
    corridor_paths: &HashMap<CorridorId, Vec<u32>>,
    recipes: &EarthRecipeCache,
    mask: &mut ChainIsolationMask,
) {
    let mut visited: HashSet<(u32, u8)> = HashSet::new();
    let mut queue: VecDeque<(u32, ResourceCategory)> = VecDeque::new();

    for &(node, cat) in extra_seeds {
        if visited.insert((node, cat as u8)) {
            queue.push_back((node, cat));
        }
    }
    if let Some(edges) = adj.get(&sel) {
        for e in edges {
            if visited.insert((sel, e.category as u8)) {
                queue.push_back((sel, e.category));
            }
        }
    }
    for cat in ResourceCategory::ALL {
        let seed = if upstream {
            recipes.node_consumes(sel, cat)
        } else {
            recipes.node_produces(sel, cat)
        };
        if seed && visited.insert((sel, cat as u8)) {
            queue.push_back((sel, cat));
        }
    }

    while let Some((node, cat)) = queue.pop_front() {
        let Some(edges) = adj.get(&node) else {
            continue;
        };
        for e in edges {
            if e.category != cat {
                continue;
            }
            mark_edge(e.kind, corridor_paths, mask);
            mask.highlighted_nodes.insert(e.peer);
            if visited.insert((e.peer, cat as u8)) {
                queue.push_back((e.peer, cat));
            }
            // Recipe expansion across category boundaries when peer transforms `cat`.
            let expand_mask = if upstream && recipes.node_produces(e.peer, cat) {
                recipes.category_inputs[cat.index()]
            } else if !upstream && recipes.node_consumes(e.peer, cat) {
                recipes.category_outputs[cat.index()]
            } else {
                0
            };
            if expand_mask != 0 {
                for ci in 0..RESOURCE_CATEGORY_COUNT {
                    if (expand_mask & (1u16 << ci)) != 0 {
                        let next_cat = ResourceCategory::ALL[ci];
                        if visited.insert((e.peer, next_cat as u8)) {
                            queue.push_back((e.peer, next_cat));
                        }
                    }
                }
            }
        }
    }
}

fn mark_edge(
    kind: FlowEdgeKind,
    corridor_paths: &HashMap<CorridorId, Vec<u32>>,
    mask: &mut ChainIsolationMask,
) {
    match kind {
        FlowEdgeKind::Corridor(cid) => {
            mask.highlighted_corridors.insert(cid);
            if let Some(path) = corridor_paths.get(&cid) {
                for &n in path {
                    mask.highlighted_nodes.insert(n);
                }
            }
        }
        FlowEdgeKind::Feeder(o, d) => {
            mask.highlighted_feeders.insert((o, d));
            mask.highlighted_nodes.insert(o);
            mask.highlighted_nodes.insert(d);
        }
    }
}

fn walk_power_chain(sel: u32, power: &PowerOverlayCache, mask: &mut ChainIsolationMask) {
    let mut incoming: HashMap<u32, Vec<(u32, CorridorId)>> = HashMap::new();
    let mut outgoing: HashMap<u32, Vec<(u32, CorridorId)>> = HashMap::new();
    for pe in &power.edges {
        if !pe.operational || pe.flow_gw.abs() <= 1.0e-4 {
            continue;
        }
        let (src, dst) = if pe.flow_gw >= 0.0 {
            (pe.node_a, pe.node_b)
        } else {
            (pe.node_b, pe.node_a)
        };
        outgoing.entry(src).or_default().push((dst, pe.corridor_id));
        incoming.entry(dst).or_default().push((src, pe.corridor_id));
    }

    for adj in [&incoming, &outgoing] {
        let mut seen: HashSet<u32> = HashSet::new();
        let mut q: VecDeque<u32> = VecDeque::new();
        seen.insert(sel);
        q.push_back(sel);
        while let Some(u) = q.pop_front() {
            let Some(nbrs) = adj.get(&u) else { continue };
            for &(v, cid) in nbrs {
                mask.highlighted_power_edges.insert(cid);
                mask.highlighted_nodes.insert(v);
                if seen.insert(v) {
                    q.push_back(v);
                }
            }
        }
    }
}
