//! Event-driven deterministic A* routing over single-body Fibonacci surface meshes
//! with maritime chokepoint synthetic-edge injection and gated-edge interdiction.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use bevy_ecs::prelude::World;
use glam::DVec3;
use smallvec::SmallVec;

use crate::logistics::{ChokepointInstance, SurfaceLogisticsGraph, TransportMode};
use crate::logistics_solver::graph_extract::{
    MaritimeChokepointIndex, extract_body_graph, ordered_pair,
};
use crate::logistics_solver::types::RoutedPath;
use crate::mesh::great_circle_distance_km;
use crate::types::{AstroNodeId, ChokepointId, OrganisationId, SurfaceDomain, SurfaceNodeId};

const CRYOSPHERIC_LAND_COST_MULT: f64 = 1.35;
const SUBSEA_FALLBACK_COST_MULT: f64 = 4.0;

#[derive(Debug, Clone, Copy)]
struct HeapEntry {
    f_score: f64,
    g_score: f64,
    node: u32,
}

impl PartialEq for HeapEntry {
    fn eq(&self, other: &Self) -> bool {
        self.node == other.node
            && self.f_score.to_bits() == other.f_score.to_bits()
            && self.g_score.to_bits() == other.g_score.to_bits()
    }
}

impl Eq for HeapEntry {}

impl Ord for HeapEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .f_score
            .total_cmp(&self.f_score)
            .then_with(|| other.g_score.total_cmp(&self.g_score))
            .then_with(|| other.node.cmp(&self.node))
    }
}

impl PartialOrd for HeapEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Routes a Layer 2 corridor deterministically using event-driven A* over ECS surface nodes.
pub fn route_corridor_astar(
    world: &mut World,
    mode: TransportMode,
    origin: SurfaceNodeId,
    destination: SurfaceNodeId,
    speed_km_day: f64,
) -> Option<RoutedPath> {
    if origin.body_id != destination.body_id {
        return None;
    }
    let body_graph = extract_body_graph(world, origin.body_id)?;
    let chokepoints: Vec<ChokepointInstance> = world
        .get_resource::<SurfaceLogisticsGraph>()
        .map(|g| {
            g.chokepoints
                .iter()
                .filter(|cp| cp.resolved_edge.0.body_id == origin.body_id)
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    route_corridor_astar_on_graph(
        body_graph.body_id,
        &body_graph.unit_positions,
        &body_graph.substrates,
        &body_graph.neighbors,
        &body_graph.sovereigns,
        &chokepoints,
        body_graph.radius_km,
        mode,
        origin.node_index,
        destination.node_index,
        speed_km_day,
    )
}

/// Pure slice-based deterministic A* corridor router (no ECS queries required).
///
/// For `AirCargo`, emits the compact `[origin, destination]` geodesic pair with exact
/// spherical `distance_km` so renderers can interpolate great-circle arcs directly.
#[allow(clippy::too_many_arguments)]
pub fn route_corridor_astar_on_graph(
    body_id: AstroNodeId,
    unit_positions: &[DVec3],
    substrates: &[SurfaceDomain],
    neighbors: &[Vec<u32>],
    sovereigns: &[Option<OrganisationId>],
    chokepoints: &[ChokepointInstance],
    radius_km: f64,
    mode: TransportMode,
    origin_idx: u32,
    dest_idx: u32,
    speed_km_day: f64,
) -> Option<RoutedPath> {
    let n = unit_positions.len();
    if n == 0
        || substrates.len() != n
        || neighbors.len() != n
        || sovereigns.len() != n
        || origin_idx as usize >= n
        || dest_idx as usize >= n
        || !radius_km.is_finite()
        || radius_km <= 0.0
        || !speed_km_day.is_finite()
        || speed_km_day <= 0.0
    {
        return None;
    }

    if origin_idx == dest_idx {
        return Some(trivial_path(body_id, origin_idx, sovereigns[origin_idx as usize]));
    }
    if mode == TransportMode::AirCargo {
        return Some(route_air_cargo(
            body_id, unit_positions, sovereigns, radius_km, origin_idx, dest_idx, speed_km_day,
        ));
    }

    let cp_index = if mode == TransportMode::Maritime {
        MaritimeChokepointIndex::build(body_id, chokepoints, n)
    } else {
        MaritimeChokepointIndex::default()
    };

    run_surface_astar(
        body_id,
        unit_positions,
        substrates,
        neighbors,
        sovereigns,
        &cp_index,
        radius_km,
        mode,
        origin_idx,
        dest_idx,
        speed_km_day,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_surface_astar(
    body_id: AstroNodeId,
    unit_positions: &[DVec3],
    substrates: &[SurfaceDomain],
    neighbors: &[Vec<u32>],
    sovereigns: &[Option<OrganisationId>],
    cp_index: &MaritimeChokepointIndex,
    radius_km: f64,
    mode: TransportMode,
    origin_idx: u32,
    dest_idx: u32,
    speed_km_day: f64,
) -> Option<RoutedPath> {
    let n = unit_positions.len();
    let mut g_score = vec![f64::INFINITY; n];
    let mut parent = vec![u32::MAX; n];
    let mut heap = BinaryHeap::new();
    let dest_pos = unit_positions[dest_idx as usize];

    g_score[origin_idx as usize] = 0.0;
    heap.push(HeapEntry {
        f_score: great_circle_distance_km(unit_positions[origin_idx as usize], dest_pos, radius_km),
        g_score: 0.0,
        node: origin_idx,
    });

    while let Some(top) = heap.pop() {
        let u = top.node;
        if top.g_score > g_score[u as usize] + 1.0e-9 {
            continue;
        }
        if u == dest_idx {
            return Some(reconstruct_path(
                body_id, origin_idx, dest_idx, &parent, unit_positions, sovereigns, cp_index,
                radius_km, mode, speed_km_day,
            ));
        }

        let extra = cp_index.synthetic_adj.get(&u).map_or(&[][..], SmallVec::as_slice);
        for &v in neighbors[u as usize].iter().chain(extra.iter()) {
            if v == u || (v as usize) >= n {
                continue;
            }
            let Some(step_cost) = edge_search_cost(
                mode, u, v, origin_idx, dest_idx, substrates, unit_positions, radius_km,
                speed_km_day, cp_index,
            ) else {
                continue;
            };
            let tentative_g = top.g_score + step_cost;
            if tentative_g + 1.0e-9 < g_score[v as usize] {
                g_score[v as usize] = tentative_g;
                parent[v as usize] = u;
                let h = great_circle_distance_km(unit_positions[v as usize], dest_pos, radius_km);
                heap.push(HeapEntry { f_score: tentative_g + h, g_score: tentative_g, node: v });
            }
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn edge_search_cost(
    mode: TransportMode,
    u: u32,
    v: u32,
    origin_idx: u32,
    dest_idx: u32,
    substrates: &[SurfaceDomain],
    unit_positions: &[DVec3],
    radius_km: f64,
    speed_km_day: f64,
    cp_index: &MaritimeChokepointIndex,
) -> Option<f64> {
    let (su, sv) = (substrates[u as usize], substrates[v as usize]);
    if matches!(su, SurfaceDomain::Aerostatic) || matches!(sv, SurfaceDomain::Aerostatic) {
        return None;
    }
    let dist_km = great_circle_distance_km(
        unit_positions[u as usize],
        unit_positions[v as usize],
        radius_km,
    );
    match mode {
        TransportMode::Maritime => {
            if cp_index.is_blocked(u, v) {
                return None;
            }
            let valid = if u == origin_idx && su != SurfaceDomain::Hydrospheric {
                sv == SurfaceDomain::Hydrospheric
            } else if v == dest_idx && sv != SurfaceDomain::Hydrospheric {
                su == SurfaceDomain::Hydrospheric
            } else {
                su == SurfaceDomain::Hydrospheric && sv == SurfaceDomain::Hydrospheric
            };
            if !valid {
                return None;
            }
            Some(dist_km + f64::from(cp_index.edge_delay_days(u, v)) * speed_km_day)
        }
        TransportMode::Rail | TransportMode::Pipeline => {
            let mult = if su == SurfaceDomain::Hydrospheric || sv == SurfaceDomain::Hydrospheric {
                SUBSEA_FALLBACK_COST_MULT
            } else if su == SurfaceDomain::Cryospheric || sv == SurfaceDomain::Cryospheric {
                CRYOSPHERIC_LAND_COST_MULT
            } else {
                1.0
            };
            Some(dist_km * mult)
        }
        TransportMode::LocalFeeder => {
            if su == SurfaceDomain::Hydrospheric || sv == SurfaceDomain::Hydrospheric {
                return None;
            }
            let mult = if su == SurfaceDomain::Cryospheric || sv == SurfaceDomain::Cryospheric {
                CRYOSPHERIC_LAND_COST_MULT
            } else {
                1.0
            };
            Some(dist_km * mult)
        }
        TransportMode::AirCargo => Some(dist_km),
    }
}

#[allow(clippy::too_many_arguments)]
fn reconstruct_path(
    body_id: AstroNodeId,
    origin_idx: u32,
    dest_idx: u32,
    parent: &[u32],
    unit_positions: &[DVec3],
    sovereigns: &[Option<OrganisationId>],
    cp_index: &MaritimeChokepointIndex,
    radius_km: f64,
    mode: TransportMode,
    speed_km_day: f64,
) -> RoutedPath {
    let mut rev_nodes = Vec::new();
    let mut cur = dest_idx;
    rev_nodes.push(cur);
    while cur != origin_idx {
        cur = parent[cur as usize];
        rev_nodes.push(cur);
    }
    rev_nodes.reverse();

    let mut distance_km = 0.0;
    let mut chokepoints_crossed: SmallVec<[ChokepointId; 4]> = SmallVec::new();
    let mut cp_delay_days = 0u32;
    let mut transit_orgs: SmallVec<[OrganisationId; 6]> = SmallVec::new();

    for (i, &node_idx) in rev_nodes.iter().enumerate() {
        if let Some(org) = sovereigns[node_idx as usize]
            && !transit_orgs.contains(&org)
        {
            transit_orgs.push(org);
        }
        if i + 1 < rev_nodes.len() {
            let next_idx = rev_nodes[i + 1];
            distance_km += great_circle_distance_km(
                unit_positions[node_idx as usize],
                unit_positions[next_idx as usize],
                radius_km,
            );
            if let Some(tags) = cp_index.edge_chokepoints.get(&ordered_pair(node_idx, next_idx)) {
                for &(cp_id, cp_delay) in tags {
                    if !chokepoints_crossed.contains(&cp_id) {
                        chokepoints_crossed.push(cp_id);
                        cp_delay_days = cp_delay_days.saturating_add(cp_delay);
                    }
                }
            }
        }
    }

    let delay_days = compute_delay_days(mode, distance_km, speed_km_day, cp_delay_days);
    let path = rev_nodes.into_iter().map(|node_index| SurfaceNodeId { body_id, node_index }).collect();
    RoutedPath { path, distance_km, delay_days, chokepoints_crossed, transit_orgs }
}

fn route_air_cargo(
    body_id: AstroNodeId,
    unit_positions: &[DVec3],
    sovereigns: &[Option<OrganisationId>],
    radius_km: f64,
    origin_idx: u32,
    dest_idx: u32,
    speed_km_day: f64,
) -> RoutedPath {
    let distance_km = great_circle_distance_km(
        unit_positions[origin_idx as usize],
        unit_positions[dest_idx as usize],
        radius_km,
    );
    let mut transit_orgs = SmallVec::new();
    for idx in [origin_idx, dest_idx] {
        if let Some(org) = sovereigns[idx as usize]
            && !transit_orgs.contains(&org)
        {
            transit_orgs.push(org);
        }
    }
    RoutedPath {
        path: vec![
            SurfaceNodeId { body_id, node_index: origin_idx },
            SurfaceNodeId { body_id, node_index: dest_idx },
        ],
        distance_km,
        delay_days: compute_delay_days(TransportMode::AirCargo, distance_km, speed_km_day, 0),
        chokepoints_crossed: SmallVec::new(),
        transit_orgs,
    }
}

fn trivial_path(body_id: AstroNodeId, origin_idx: u32, sovereign: Option<OrganisationId>) -> RoutedPath {
    let mut transit_orgs = SmallVec::new();
    if let Some(org) = sovereign {
        transit_orgs.push(org);
    }
    RoutedPath {
        path: vec![SurfaceNodeId { body_id, node_index: origin_idx }],
        distance_km: 0.0,
        delay_days: 0,
        chokepoints_crossed: SmallVec::new(),
        transit_orgs,
    }
}

fn compute_delay_days(
    mode: TransportMode,
    distance_km: f64,
    speed_km_day: f64,
    chokepoint_delay_days: u32,
) -> u32 {
    let travel = match mode {
        TransportMode::LocalFeeder => 0,
        TransportMode::AirCargo => (distance_km / speed_km_day).floor().max(0.0) as u32,
        TransportMode::Rail | TransportMode::Pipeline | TransportMode::Maritime => {
            (distance_km / speed_km_day).ceil().max(0.0) as u32
        }
    };
    travel.saturating_add(chokepoint_delay_days)
}
