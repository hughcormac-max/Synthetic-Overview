//! Micro-Earth `TerminalTier` classification, `ScalarFleetPool` seeding, and real
//! Dijkstra-routed `SurfaceLogisticsGraph` corridor construction (crossing `micro_suez` and `micro_hormuz`).

use std::collections::{HashSet, VecDeque};

use bevy_ecs::prelude::World;
use sim_core::{
    ActorId, ClassCFleetKind, CorridorId, EARTH_RADIUS_KM, FleetPoolId, OrganisationId,
    ScalarFleetPool, SurfaceDomain, SurfaceLogisticsGraph, SurfaceNodeId, TerminalTier,
    TransportCorridor, TransportMode, great_circle_distance_km, rebuild_node_to_routes,
    route_corridor_astar_on_graph,
};
use smallvec::smallvec;

use crate::balance::BalanceCatalog;
use crate::logistics_seed::corridor_mode_spec;
use crate::micro_earth::MicroEarthFixture;
use crate::micro_earth::hydrate_utilities::is_isolated_island;
use crate::micro_earth::topology::MICRO_EARTH_BODY_ID;
use crate::world_seed::NO_SOVEREIGN_COUNTRY;

const MEGACORP_ORG_ID: OrganisationId = OrganisationId(3);

/// Classifies Micro-Earth `Lithic` nodes into `Regional`, `Major`, and `MegaportGateway`.
pub(super) fn classify_micro_hubs(
    fixture: &MicroEarthFixture,
    land_indices: &[Vec<u32>; 3],
) -> Vec<TerminalTier> {
    let mut tiers = vec![TerminalTier::Regional; fixture.lattice.len()];
    for (c_idx, nodes) in land_indices.iter().enumerate() {
        let mainland: Vec<u32> = nodes
            .iter()
            .copied()
            .filter(|&n| !is_isolated_island(fixture, n))
            .collect();
        if let Some(&hq) = mainland.first() {
            tiers[hq as usize] = if c_idx == 2 {
                TerminalTier::MegaportGateway
            } else {
                TerminalTier::Major
            };
        }
        // Promote coastal gateway on each continent to MegaportGateway.
        if let Some(&coastal) = mainland.iter().find(|&&n| is_coastal(fixture, n as usize)) {
            tiers[coastal as usize] = TerminalTier::MegaportGateway;
        }
    }
    tiers
}

/// Seeds generous `MerchantFleetPool` and `AirCargoFleetPool` pools for Micro-Earth polities.
pub(super) fn spawn_micro_fleet_pools(world: &mut World) {
    let pools = [
        (0, ClassCFleetKind::MerchantFleetPool, OrganisationId(2), 50_000_000.0),
        (1, ClassCFleetKind::MerchantFleetPool, OrganisationId(0), 30_000_000.0),
        (2, ClassCFleetKind::MerchantFleetPool, OrganisationId(1), 30_000_000.0),
        (3, ClassCFleetKind::AirCargoFleetPool, MEGACORP_ORG_ID, 10_000_000.0),
        (4, ClassCFleetKind::AirCargoFleetPool, OrganisationId(0), 6_000_000.0),
    ];
    for (id, kind, owner, cap) in pools {
        world.spawn(ScalarFleetPool {
            id: FleetPoolId(id),
            kind,
            owner_org_id: owner,
            body_id: MICRO_EARTH_BODY_ID,
            medium_component_id: 0,
            capacity_kt_km_day: cap,
            locked_by_stalled_kt_km_day: 0.0,
            equity_shares: smallvec![(ActorId::Organisation(owner), 1.0)],
        });
    }
}

/// Builds a routed `SurfaceLogisticsGraph` for Micro-Earth covering `Rail`, `Pipeline`,
/// `Maritime` (explicitly crossing `micro_suez` and `micro_hormuz`), and `AirCargo`.
pub(super) fn insert_micro_logistics_graph(
    world: &mut World,
    fixture: &MicroEarthFixture,
    catalog: &BalanceCatalog,
    land_indices: &[Vec<u32>; 3],
) {
    let substrates: Vec<SurfaceDomain> = fixture.earth_seed.records.iter().map(|r| r.substrate).collect();
    let sovereigns: Vec<Option<OrganisationId>> = fixture
        .world_seed
        .records
        .iter()
        .map(|w| (w.sovereign_country_idx != NO_SOVEREIGN_COUNTRY).then(|| OrganisationId(u32::from(w.sovereign_country_idx))))
        .collect();

    let mut graph = SurfaceLogisticsGraph {
        chokepoints: fixture.chokepoints.clone(),
        ..Default::default()
    };
    let mut next_id = 0u32;
    let mut seen: HashSet<(TransportMode, u32, u32)> = HashSet::new();

    // 1. Rail & Pipeline corridors on mainland continents.
    for c_idx in [0usize, 1usize] {
        let mainland: Vec<u32> = land_indices[c_idx]
            .iter()
            .copied()
            .filter(|&n| !is_isolated_island(fixture, n))
            .collect();
        if mainland.len() >= 2 {
            let a = mainland[0];
            let b = mainland[mainland.len() / 2];
            try_add(
                &mut graph, &mut next_id, &mut seen, TransportMode::Rail, a, b,
                fixture, catalog, &substrates, &sovereigns, 300.0,
            );
            let c = mainland[mainland.len() - 1];
            if c != a && c != b {
                try_add(
                    &mut graph, &mut next_id, &mut seen, TransportMode::Pipeline, b, c,
                    fixture, catalog, &substrates, &sovereigns, 350.0,
                );
            }
        }
    }

    // 2. Explicit Maritime routes anchored nearest to each chokepoint's ocean approaches
    //    so both `micro_suez` and `micro_hormuz` are guaranteed to be traversed.
    let coastal_land: Vec<u32> = (0..fixture.lattice.len())
        .filter(|&i| substrates[i] == SurfaceDomain::Lithic && is_coastal(fixture, i))
        .map(|i| i as u32)
        .collect();

    for cp in &fixture.chokepoints {
        let a_ocean = cp.resolved_edge.0.node_index as usize;
        let b_ocean = cp.resolved_edge.1.node_index as usize;
        let a_land = nearest_node(fixture, &coastal_land, a_ocean, None);
        let b_land = nearest_node(fixture, &coastal_land, b_ocean, a_land);
        if let (Some(u), Some(v)) = (a_land, b_land) {
            try_add(
                &mut graph, &mut next_id, &mut seen, TransportMode::Maritime, u, v,
                fixture, catalog, &substrates, &sovereigns, 1_500.0,
            );
        }
    }

    // 3. Inter-continent Maritime & AirCargo lanes connecting the 3 polity headquarters.
    let hqs: Vec<u32> = land_indices
        .iter()
        .filter_map(|nodes| nodes.iter().copied().find(|&n| !is_isolated_island(fixture, n)))
        .collect();
    for pair in [(0usize, 2usize), (1, 2), (0, 1)] {
        if let (Some(&u), Some(&v)) = (hqs.get(pair.0), hqs.get(pair.1)) {
            try_add(
                &mut graph, &mut next_id, &mut seen, TransportMode::AirCargo, u, v,
                fixture, catalog, &substrates, &sovereigns, 180.0,
            );
            let cu = nearest_node(fixture, &coastal_land, u as usize, None);
            let cv = nearest_node(fixture, &coastal_land, v as usize, cu);
            if let (Some(a), Some(b)) = (cu, cv) {
                try_add(
                    &mut graph, &mut next_id, &mut seen, TransportMode::Maritime, a, b,
                    fixture, catalog, &substrates, &sovereigns, 1_200.0,
                );
            }
        }
    }

    rebuild_node_to_routes(&mut graph);
    world.insert_resource(graph);
}

#[allow(clippy::too_many_arguments)]
fn try_add(
    graph: &mut SurfaceLogisticsGraph,
    next_id: &mut u32,
    seen: &mut HashSet<(TransportMode, u32, u32)>,
    mode: TransportMode,
    a: u32,
    b: u32,
    fixture: &MicroEarthFixture,
    catalog: &BalanceCatalog,
    substrates: &[SurfaceDomain],
    sovereigns: &[Option<OrganisationId>],
    cap_override: f64,
) {
    let key = if a <= b { (mode, a, b) } else { (mode, b, a) };
    if !seen.insert(key) {
        return;
    }
    let (speed, default_cap) = corridor_mode_spec(catalog, mode);
    let Some(routed) = route_corridor_astar_on_graph(
        MICRO_EARTH_BODY_ID, &fixture.lattice, substrates, &fixture.neighbors, sovereigns,
        &graph.chokepoints, EARTH_RADIUS_KM, mode, a, b, speed,
    ) else {
        return;
    };
    let origin = SurfaceNodeId { body_id: MICRO_EARTH_BODY_ID, node_index: a };
    let destination = SurfaceNodeId { body_id: MICRO_EARTH_BODY_ID, node_index: b };
    graph.insert_corridor(TransportCorridor {
        id: CorridorId(*next_id),
        mode,
        origin,
        destination,
        path: routed.path,
        distance_km: routed.distance_km,
        capacity_kt_day: default_cap.max(cap_override),
        conductance_k: 1.0,
        delay_days: routed.delay_days,
        transit_orgs: routed.transit_orgs,
        chokepoints_crossed: routed.chokepoints_crossed,
        in_transit: VecDeque::new(),
    });
    *next_id += 1;
}

fn is_coastal(fixture: &MicroEarthFixture, idx: usize) -> bool {
    fixture.earth_seed.records[idx].substrate == SurfaceDomain::Lithic
        && fixture.neighbors[idx]
            .iter()
            .any(|&v| fixture.earth_seed.records[v as usize].substrate == SurfaceDomain::Hydrospheric)
}

fn nearest_node(
    fixture: &MicroEarthFixture,
    candidates: &[u32],
    target_idx: usize,
    exclude: Option<u32>,
) -> Option<u32> {
    let target = fixture.lattice[target_idx];
    candidates
        .iter()
        .copied()
        .filter(|&c| exclude != Some(c))
        .min_by(|&a, &b| {
            let da = great_circle_distance_km(fixture.lattice[a as usize], target, EARTH_RADIUS_KM);
            let db = great_circle_distance_km(fixture.lattice[b as usize], target, EARTH_RADIUS_KM);
            da.total_cmp(&db).then_with(|| a.cmp(&b))
        })
}
