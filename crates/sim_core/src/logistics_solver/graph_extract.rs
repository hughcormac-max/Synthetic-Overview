//! Single-body surface graph extraction and maritime chokepoint edge indexing
//! for event-driven A* corridor routing and blockade interdiction.

use std::collections::{HashMap, HashSet};

use bevy_ecs::prelude::World;
use glam::DVec3;
use smallvec::SmallVec;

use crate::fibonacci::EARTH_RADIUS_KM;
use crate::logistics::{ChokepointInstance, ChokepointStatus};
use crate::types::{AstroNodeId, ChokepointId, OrganisationId, SurfaceDomain};
use crate::world::{AstroNode, NodeEnvironment, NodeSociety, NodeSpatial};

/// Dense single-body surface graph extracted once per routing or chokepoint event.
pub(super) struct ExtractedBodyGraph {
    pub body_id: AstroNodeId,
    pub radius_km: f64,
    pub unit_positions: Vec<DVec3>,
    pub substrates: Vec<SurfaceDomain>,
    pub neighbors: Vec<Vec<u32>>,
    pub sovereigns: Vec<Option<OrganisationId>>,
}

/// Extracts the dense single-body surface graph from `World` once per event.
pub(super) fn extract_body_graph(world: &mut World, body_id: AstroNodeId) -> Option<ExtractedBodyGraph> {
    let mut radius_km = EARTH_RADIUS_KM;
    {
        let mut q_body = world.query::<&AstroNode>();
        for astro in q_body.iter(world) {
            if astro.id == body_id && astro.radius_km.is_finite() && astro.radius_km > 0.0 {
                radius_km = astro.radius_km;
                break;
            }
        }
    }

    let mut max_idx: Option<u32> = None;
    {
        let mut q = world.query::<&NodeSpatial>();
        for spatial in q.iter(world) {
            if spatial.id.body_id == body_id {
                max_idx = Some(max_idx.map_or(spatial.id.node_index, |m| m.max(spatial.id.node_index)));
            }
        }
    }
    let count = (max_idx? as usize) + 1;
    let mut unit_positions = vec![DVec3::ZERO; count];
    let mut substrates = vec![SurfaceDomain::Aerostatic; count];
    let mut neighbors = vec![Vec::new(); count];
    let mut sovereigns = vec![None; count];

    let mut q = world.query::<(&NodeSpatial, &NodeEnvironment, Option<&NodeSociety>)>();
    for (spatial, env, soc) in q.iter(world) {
        if spatial.id.body_id != body_id {
            continue;
        }
        let idx = spatial.id.node_index as usize;
        unit_positions[idx] = spatial.unit_pos.as_dvec3().normalize_or_zero();
        substrates[idx] = env.substrate;
        sovereigns[idx] = soc.and_then(|s| s.sovereign_org_id);
        let row = &mut neighbors[idx];
        row.clear();
        for &(nbr_id, _) in &spatial.neighbors {
            if nbr_id.body_id == body_id && (nbr_id.node_index as usize) < count {
                row.push(nbr_id.node_index);
            }
        }
        row.sort_unstable();
        row.dedup();
    }

    Some(ExtractedBodyGraph {
        body_id,
        radius_km,
        unit_positions,
        substrates,
        neighbors,
        sovereigns,
    })
}

pub(super) type EdgeChokepointTags = SmallVec<[(ChokepointId, u32); 2]>;

/// Pre-indexed maritime chokepoint edge overlays (blocked edges, open tags, synthetic edges).
#[derive(Default)]
pub(super) struct MaritimeChokepointIndex {
    pub blocked_edges: HashSet<(u32, u32)>,
    pub edge_chokepoints: HashMap<(u32, u32), EdgeChokepointTags>,
    pub synthetic_adj: HashMap<u32, SmallVec<[u32; 4]>>,
}

impl MaritimeChokepointIndex {
    pub(super) fn build(
        body_id: AstroNodeId,
        chokepoints: &[ChokepointInstance],
        node_count: usize,
    ) -> Self {
        let mut idx = Self::default();
        let mut sorted_cps: Vec<&ChokepointInstance> = chokepoints
            .iter()
            .filter(|cp| {
                cp.resolved_edge.0.body_id == body_id && cp.resolved_edge.1.body_id == body_id
            })
            .collect();
        sorted_cps.sort_by_key(|cp| cp.id);

        for cp in sorted_cps {
            let u = cp.resolved_edge.0.node_index;
            let v = cp.resolved_edge.1.node_index;
            if (u as usize) >= node_count || (v as usize) >= node_count {
                continue;
            }
            if is_chokepoint_blocked(cp.status) {
                idx.blocked_edges.insert(ordered_pair(u, v));
                for &(gu, gv) in &cp.gated_edges {
                    if gu.body_id == body_id && gv.body_id == body_id {
                        idx.blocked_edges.insert(ordered_pair(gu.node_index, gv.node_index));
                    }
                }
            } else {
                idx.register_open_edge(u, v, cp.id, cp.transit_delay_days, true);
                for &(gu, gv) in &cp.gated_edges {
                    if gu.body_id == body_id
                        && gv.body_id == body_id
                        && (gu.node_index as usize) < node_count
                        && (gv.node_index as usize) < node_count
                    {
                        idx.register_open_edge(
                            gu.node_index,
                            gv.node_index,
                            cp.id,
                            cp.transit_delay_days,
                            false,
                        );
                    }
                }
            }
        }
        for row in idx.synthetic_adj.values_mut() {
            row.sort_unstable();
            row.dedup();
        }
        idx
    }

    fn register_open_edge(
        &mut self,
        u: u32,
        v: u32,
        cp_id: ChokepointId,
        delay_days: u32,
        inject_synthetic: bool,
    ) {
        let key = ordered_pair(u, v);
        let tags = self.edge_chokepoints.entry(key).or_default();
        if !tags.iter().any(|&(id, _)| id == cp_id) {
            tags.push((cp_id, delay_days));
        }
        if inject_synthetic && u != v {
            self.synthetic_adj.entry(u).or_default().push(v);
            self.synthetic_adj.entry(v).or_default().push(u);
        }
    }

    pub(super) fn is_blocked(&self, u: u32, v: u32) -> bool {
        self.blocked_edges.contains(&ordered_pair(u, v))
    }

    pub(super) fn edge_delay_days(&self, u: u32, v: u32) -> u32 {
        self.edge_chokepoints
            .get(&ordered_pair(u, v))
            .map_or(0, |tags| tags.iter().map(|&(_, d)| d).sum())
    }
}

#[inline]
pub(super) const fn is_chokepoint_blocked(status: ChokepointStatus) -> bool {
    matches!(status, ChokepointStatus::Closed | ChokepointStatus::Blockaded)
}

#[inline]
pub(super) const fn ordered_pair(a: u32, b: u32) -> (u32, u32) {
    if a <= b { (a, b) } else { (b, a) }
}
