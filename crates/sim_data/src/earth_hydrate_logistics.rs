//! Earth-32k `TerminalTier` classification, `ScalarFleetPool` seeding, and baseline
//! lean two-layer `SurfaceLogisticsGraph` corridor construction.

use std::collections::HashSet;

use bevy_ecs::prelude::World;
use glam::DVec3;
use sim_core::{
    ActorId, ChokepointInstance, ClassCFleetKind, CorridorId, EARTH_RADIUS_KM, FleetPoolId,
    OrganisationId, SurfaceDomain, SurfaceLogisticsGraph, SurfaceNodeId, TerminalTier,
    TransportCorridor, TransportMode, great_circle_distance_km, rebuild_node_to_routes,
    route_corridor_astar_on_graph,
};
use smallvec::smallvec;

use crate::balance::BalanceCatalog;
use crate::chokepoints::lat_lon_deg_to_unit_pos;
use crate::earth_hydrate::Earth32kSeedBundle;
use crate::logistics_seed::corridor_mode_spec;
use crate::solar_system::EARTH_ID;
use crate::world_seed::NO_SOVEREIGN_COUNTRY;

/// Strategic real-world gateway anchors `(name, lat, lon)` mapped to `MegaportGateway` (`10x`).
const MEGAPORT_ANCHORS: &[(&str, f64, f64)] = &[
    ("Shanghai", 31.2, 121.5),
    ("Singapore", 1.3, 103.8),
    ("Rotterdam", 51.9, 4.5),
    ("Los Angeles", 33.7, -118.2),
    ("New York", 40.7, -74.0),
    ("Houston", 29.7, -95.1),
    ("Dubai", 25.0, 55.1),
    ("Port Said", 31.2, 32.3),
    ("Tokyo", 35.6, 139.8),
    ("Busan", 35.1, 129.0),
    ("Mumbai", 18.9, 72.8),
    ("Santos", -23.9, -46.3),
    ("Durban", -29.9, 31.0),
    ("Sydney", -33.9, 151.2),
    ("Hamburg", 53.5, 9.9),
    ("Marseille", 43.3, 5.4),
    ("Jeddah", 21.5, 39.2),
    ("Colombo", 6.9, 79.8),
    ("Hong Kong", 22.3, 114.2),
    ("Kaohsiung", 22.6, 120.3),
];

const CANONICAL_MARITIME: &[(f64, f64, f64, f64)] = &[
    // Rotterdam <-> Singapore (Suez + Bab-el-Mandeb + Malacca)
    (51.9, 4.5, 1.3, 103.8),
    // Marseille <-> Mumbai (Suez + Bab-el-Mandeb)
    (43.3, 5.4, 18.9, 72.8),
    // Port Said <-> Jeddah (Suez)
    (31.2, 32.3, 21.5, 39.2),
    // Dubai <-> Mumbai (Hormuz)
    (25.0, 55.1, 18.9, 72.8),
    // Dubai <-> Singapore (Hormuz + Malacca)
    (25.0, 55.1, 1.3, 103.8),
    // Dubai <-> Shanghai (Hormuz + Malacca)
    (25.0, 55.1, 31.2, 121.5),
    // Dubai <-> Rotterdam (Hormuz + Bab-el-Mandeb + Suez + Gibraltar)
    (25.0, 55.1, 51.9, 4.5),
    // Singapore <-> Shanghai
    (1.3, 103.8, 31.2, 121.5),
    // Shanghai <-> Los Angeles
    (31.2, 121.5, 33.7, -118.2),
    // New York <-> Los Angeles (Panama)
    (40.7, -74.0, 33.7, -118.2),
    // Houston <-> Los Angeles (Panama)
    (29.7, -95.1, 33.7, -118.2),
    // New York <-> Rotterdam
    (40.7, -74.0, 51.9, 4.5),
    // Rotterdam <-> Santos
    (51.9, 4.5, -23.9, -46.3),
    // Singapore <-> Sydney
    (1.3, 103.8, -33.9, 151.2),
    // Durban <-> Mumbai
    (-29.9, 31.0, 18.9, 72.8),
    // Tokyo <-> Los Angeles
    (35.6, 139.8, 33.7, -118.2),
    // Colombo <-> Singapore
    (6.9, 79.8, 1.3, 103.8),
    // Busan <-> Shanghai
    (35.1, 129.0, 31.2, 121.5),
];

/// Regional coastal/inland major hub anchors for canonical Rail, Pipeline, and Maritime lanes.
const ENERGY_EXPORTER_ANCHORS: &[(&str, f64, f64)] = &[
    ("Riyadh", 24.7, 46.7),
    ("Basra", 30.5, 47.8),
    ("Tyumen", 57.1, 65.5),
    ("Astrakhan", 46.3, 48.0),
    ("Baku", 40.4, 49.8),
    ("Edmonton", 53.5, -113.5),
    ("Midland", 32.0, -102.1),
    ("Lagos", 6.5, 3.4),
];

const ENERGY_IMPORTER_ANCHORS: &[(&str, f64, f64)] = &[
    ("Frankfurt", 50.1, 8.7),
    ("Milan", 45.5, 9.2),
    ("Beijing", 39.9, 116.4),
    ("Delhi", 28.6, 77.2),
    ("Chicago", 41.9, -87.6),
    ("Paris", 48.9, 2.3),
    ("Warsaw", 52.2, 21.0),
    ("Istanbul", 41.0, 29.0),
];

/// Deterministic `TerminalTier` array for all Earth-32k surface nodes.
pub(crate) fn classify_earth_hubs(
    bundle: &Earth32kSeedBundle,
    lattice: &[DVec3],
    voronoi: &[Vec<u32>],
) -> Vec<TerminalTier> {
    let n = lattice.len();
    let mut tiers = vec![TerminalTier::Regional; n];
    let is_coastal = |idx: usize| -> bool {
        bundle.earth_seed.records[idx].substrate == SurfaceDomain::Lithic
            && voronoi[idx]
                .iter()
                .any(|&v| bundle.earth_seed.records[v as usize].substrate == SurfaceDomain::Hydrospheric)
    };

    // 1. Mark each country's largest populated Lithic node as Major.
    let c_count = bundle.countries.countries.len();
    let mut country_best: Vec<Option<(u64, usize)>> = vec![None; c_count];
    for (idx, wrec) in bundle.world_seed.records.iter().enumerate() {
        if bundle.earth_seed.records[idx].substrate != SurfaceDomain::Lithic
            || wrec.population == 0
        {
            continue;
        }
        if wrec.population >= 4_000_000 {
            tiers[idx] = TerminalTier::Major;
        }
        let c = wrec.sovereign_country_idx;
        if c != NO_SOVEREIGN_COUNTRY && usize::from(c) < c_count {
            let slot = &mut country_best[usize::from(c)];
            if slot.is_none_or(|(bp, _)| wrec.population > bp) {
                *slot = Some((wrec.population, idx));
            }
        }
    }
    for entry in country_best.into_iter().flatten() {
        tiers[entry.1] = TerminalTier::Major;
    }

    // 2. Mark real-world strategic coastal gateways as MegaportGateway.
    for &(_, lat, lon) in MEGAPORT_ANCHORS {
        if let Some(idx) = nearest_lithic_matching(bundle, lattice, lat, lon, 600.0, is_coastal) {
            tiers[idx] = TerminalTier::MegaportGateway;
        } else if let Some(idx) = nearest_lithic_matching(bundle, lattice, lat, lon, 600.0, |i| {
            bundle.earth_seed.records[i].substrate == SurfaceDomain::Lithic
        }) {
            tiers[idx] = TerminalTier::MegaportGateway;
        }
    }

    tiers
}

/// Spawns generous `MerchantFleetPool` and `AirCargoFleetPool` pools for major countries.
pub(crate) fn spawn_earth_fleet_pools(
    world: &mut World,
    bundle: &Earth32kSeedBundle,
    country_home: &[Option<u32>],
) {
    let mut ranked: Vec<(u64, usize)> = bundle
        .countries
        .countries
        .iter()
        .enumerate()
        .filter(|(idx, _)| country_home.get(*idx).copied().flatten().is_some())
        .map(|(idx, c)| (c.target_pop_2030, idx))
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    ranked.truncate(32);

    if ranked.is_empty() {
        ranked.push((1_000_000, 0));
    }

    let mut next_pool = 0u32;
    for (pop, c_idx) in ranked {
        let org = OrganisationId(c_idx as u32);
        let scale = ((pop as f64) / 100_000_000.0).clamp(0.5, 20.0);
        let merchant_cap = 2.0e9 * scale;
        let air_cap = 4.0e8 * scale;

        world.spawn(sim_core::ScalarFleetPool {
            id: FleetPoolId(next_pool),
            kind: ClassCFleetKind::MerchantFleetPool,
            owner_org_id: org,
            body_id: EARTH_ID,
            medium_component_id: 0,
            capacity_kt_km_day: merchant_cap,
            locked_by_stalled_kt_km_day: 0.0,
            equity_shares: smallvec![(ActorId::Organisation(org), 1.0)],
        });
        next_pool += 1;

        world.spawn(sim_core::ScalarFleetPool {
            id: FleetPoolId(next_pool),
            kind: ClassCFleetKind::AirCargoFleetPool,
            owner_org_id: org,
            body_id: EARTH_ID,
            medium_component_id: 0,
            capacity_kt_km_day: air_cap,
            locked_by_stalled_kt_km_day: 0.0,
            equity_shares: smallvec![(ActorId::Organisation(org), 1.0)],
        });
        next_pool += 1;
    }
}

/// Builds a lean, strategic two-layer `SurfaceLogisticsGraph` for Earth-32k.
pub(crate) fn build_earth_logistics_graph(
    bundle: &Earth32kSeedBundle,
    catalog: &BalanceCatalog,
    lattice: &[DVec3],
    voronoi: &[Vec<u32>],
    hub_tiers: &[TerminalTier],
    chokepoints: Vec<ChokepointInstance>,
) -> SurfaceLogisticsGraph {
    let substrates: Vec<SurfaceDomain> = bundle.earth_seed.records.iter().map(|r| r.substrate).collect();
    let sovereigns: Vec<Option<OrganisationId>> = bundle
        .world_seed
        .records
        .iter()
        .map(|w| {
            (w.sovereign_country_idx != NO_SOVEREIGN_COUNTRY
                && usize::from(w.sovereign_country_idx) < bundle.countries.countries.len())
            .then(|| OrganisationId(u32::from(w.sovereign_country_idx)))
        })
        .collect();

    let mut graph = SurfaceLogisticsGraph {
        chokepoints,
        ..Default::default()
    };
    let mut next_corridor = 0u32;
    let mut seen: HashSet<(TransportMode, u32, u32)> = HashSet::new();

    let megaports: Vec<u32> = hub_tiers
        .iter()
        .enumerate()
        .filter(|(i, t)| **t == TerminalTier::MegaportGateway && substrates[*i] == SurfaceDomain::Lithic)
        .map(|(i, _)| i as u32)
        .collect();

    let majors: Vec<u32> = collect_top_majors(bundle, hub_tiers, &substrates, 48);

    add_maritime_lanes(
        &mut graph, &mut next_corridor, &mut seen, bundle, catalog, lattice,
        voronoi, &substrates, &sovereigns, &megaports, &majors,
    );
    add_rail_lanes(
        &mut graph, &mut next_corridor, &mut seen, catalog, lattice,
        voronoi, &substrates, &sovereigns, &megaports, &majors,
    );
    add_pipeline_lanes(
        &mut graph, &mut next_corridor, &mut seen, bundle, catalog, lattice,
        voronoi, &substrates, &sovereigns,
    );
    add_air_cargo_lanes(
        &mut graph, &mut next_corridor, &mut seen, catalog, lattice,
        voronoi, &substrates, &sovereigns, &megaports, &majors,
    );

    rebuild_node_to_routes(&mut graph);
    graph
}

fn collect_top_majors(
    bundle: &Earth32kSeedBundle,
    hub_tiers: &[TerminalTier],
    substrates: &[SurfaceDomain],
    limit: usize,
) -> Vec<u32> {
    let mut list: Vec<(u64, u32)> = hub_tiers
        .iter()
        .enumerate()
        .filter(|(i, t)| **t == TerminalTier::Major && substrates[*i] == SurfaceDomain::Lithic)
        .map(|(i, _)| (bundle.world_seed.records[i].population, i as u32))
        .collect();
    list.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    list.truncate(limit);
    list.into_iter().map(|(_, i)| i).collect()
}

#[allow(clippy::too_many_arguments)]
fn add_maritime_lanes(
    graph: &mut SurfaceLogisticsGraph,
    next_id: &mut u32,
    seen: &mut HashSet<(TransportMode, u32, u32)>,
    bundle: &Earth32kSeedBundle,
    catalog: &BalanceCatalog,
    lattice: &[DVec3],
    voronoi: &[Vec<u32>],
    substrates: &[SurfaceDomain],
    sovereigns: &[Option<OrganisationId>],
    megaports: &[u32],
    majors: &[u32],
) {
    let is_coastal = |idx: usize| -> bool {
        substrates[idx] == SurfaceDomain::Lithic
            && voronoi[idx].iter().any(|&v| substrates[v as usize] == SurfaceDomain::Hydrospheric)
    };
    let anchor = |lat: f64, lon: f64| nearest_lithic_matching(bundle, lattice, lat, lon, 700.0, is_coastal);

    // Explicit canonical strategic lanes ensuring Suez, Hormuz, Malacca, Panama, Gibraltar, Bab-el-Mandeb.
    for &(la, oa, lb, ob) in CANONICAL_MARITIME {
        if let (Some(a), Some(b)) = (anchor(la, oa), anchor(lb, ob)) {
            try_add_corridor(
                graph, next_id, seen, TransportMode::Maritime, a as u32, b as u32,
                catalog, lattice, voronoi, substrates, sovereigns, 2_400.0,
            );
        }
    }

    // Coastal Megaports -> 2 nearest other Megaports.
    let coastal_mega: Vec<u32> = megaports.iter().copied().filter(|&m| is_coastal(m as usize)).collect();
    for &u in &coastal_mega {
        let mut peers: Vec<(f64, u32)> = coastal_mega
            .iter()
            .copied()
            .filter(|&v| v != u)
            .map(|v| (great_circle_distance_km(lattice[u as usize], lattice[v as usize], EARTH_RADIUS_KM), v))
            .collect();
        peers.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        for (_, v) in peers.into_iter().take(2) {
            try_add_corridor(
                graph, next_id, seen, TransportMode::Maritime, u, v,
                catalog, lattice, voronoi, substrates, sovereigns, 1_600.0,
            );
        }
    }

    // Coastal Majors -> nearest coastal Megaport.
    for &u in majors {
        if !is_coastal(u as usize) {
            continue;
        }
        let best = coastal_mega
            .iter()
            .copied()
            .filter(|&m| m != u)
            .min_by(|&a, &b| {
                let da = great_circle_distance_km(lattice[u as usize], lattice[a as usize], EARTH_RADIUS_KM);
                let db = great_circle_distance_km(lattice[u as usize], lattice[b as usize], EARTH_RADIUS_KM);
                da.total_cmp(&db).then_with(|| a.cmp(&b))
            });
        if let Some(v) = best {
            try_add_corridor(
                graph, next_id, seen, TransportMode::Maritime, u, v,
                catalog, lattice, voronoi, substrates, sovereigns, 900.0,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn add_rail_lanes(
    graph: &mut SurfaceLogisticsGraph,
    next_id: &mut u32,
    seen: &mut HashSet<(TransportMode, u32, u32)>,
    catalog: &BalanceCatalog,
    lattice: &[DVec3],
    voronoi: &[Vec<u32>],
    substrates: &[SurfaceDomain],
    sovereigns: &[Option<OrganisationId>],
    megaports: &[u32],
    majors: &[u32],
) {
    let mut hubs: Vec<u32> = megaports.iter().chain(majors.iter()).copied().collect();
    hubs.sort_unstable();
    hubs.dedup();

    for &u in &hubs {
        let mut peers: Vec<(f64, u32)> = hubs
            .iter()
            .copied()
            .filter(|&v| v != u)
            .map(|v| (great_circle_distance_km(lattice[u as usize], lattice[v as usize], EARTH_RADIUS_KM), v))
            .filter(|&(d, _)| d <= 2_800.0)
            .collect();
        peers.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        for (_, v) in peers.into_iter().take(2) {
            try_add_corridor(
                graph, next_id, seen, TransportMode::Rail, u, v,
                catalog, lattice, voronoi, substrates, sovereigns, 360.0,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn add_pipeline_lanes(
    graph: &mut SurfaceLogisticsGraph,
    next_id: &mut u32,
    seen: &mut HashSet<(TransportMode, u32, u32)>,
    bundle: &Earth32kSeedBundle,
    catalog: &BalanceCatalog,
    lattice: &[DVec3],
    voronoi: &[Vec<u32>],
    substrates: &[SurfaceDomain],
    sovereigns: &[Option<OrganisationId>],
) {
    let is_land = |i: usize| substrates[i] == SurfaceDomain::Lithic;
    let exporters: Vec<u32> = ENERGY_EXPORTER_ANCHORS
        .iter()
        .filter_map(|&(_, lat, lon)| nearest_lithic_matching(bundle, lattice, lat, lon, 600.0, is_land))
        .map(|i| i as u32)
        .collect();
    let importers: Vec<u32> = ENERGY_IMPORTER_ANCHORS
        .iter()
        .filter_map(|&(_, lat, lon)| nearest_lithic_matching(bundle, lattice, lat, lon, 600.0, is_land))
        .map(|i| i as u32)
        .collect();

    for &exp in &exporters {
        let mut peers: Vec<(f64, u32)> = importers
            .iter()
            .copied()
            .filter(|&imp| imp != exp)
            .map(|imp| (great_circle_distance_km(lattice[exp as usize], lattice[imp as usize], EARTH_RADIUS_KM), imp))
            .filter(|&(d, _)| d <= 5_500.0)
            .collect();
        peers.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        for (_, imp) in peers.into_iter().take(2) {
            try_add_corridor(
                graph, next_id, seen, TransportMode::Pipeline, exp, imp,
                catalog, lattice, voronoi, substrates, sovereigns, 480.0,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn add_air_cargo_lanes(
    graph: &mut SurfaceLogisticsGraph,
    next_id: &mut u32,
    seen: &mut HashSet<(TransportMode, u32, u32)>,
    catalog: &BalanceCatalog,
    lattice: &[DVec3],
    voronoi: &[Vec<u32>],
    substrates: &[SurfaceDomain],
    sovereigns: &[Option<OrganisationId>],
    megaports: &[u32],
    majors: &[u32],
) {
    // Connect each Megaport to its 3 nearest other Megaports + up to 24 top Majors to nearest Megaport.
    for &u in megaports {
        let mut peers: Vec<(f64, u32)> = megaports
            .iter()
            .copied()
            .filter(|&v| v != u)
            .map(|v| (great_circle_distance_km(lattice[u as usize], lattice[v as usize], EARTH_RADIUS_KM), v))
            .collect();
        peers.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        for (_, v) in peers.into_iter().take(3) {
            try_add_corridor(
                graph, next_id, seen, TransportMode::AirCargo, u, v,
                catalog, lattice, voronoi, substrates, sovereigns, 180.0,
            );
        }
    }
    for &u in majors.iter().take(24) {
        let best = megaports
            .iter()
            .copied()
            .filter(|&m| m != u)
            .min_by(|&a, &b| {
                let da = great_circle_distance_km(lattice[u as usize], lattice[a as usize], EARTH_RADIUS_KM);
                let db = great_circle_distance_km(lattice[u as usize], lattice[b as usize], EARTH_RADIUS_KM);
                da.total_cmp(&db).then_with(|| a.cmp(&b))
            });
        if let Some(v) = best {
            try_add_corridor(
                graph, next_id, seen, TransportMode::AirCargo, u, v,
                catalog, lattice, voronoi, substrates, sovereigns, 120.0,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn try_add_corridor(
    graph: &mut SurfaceLogisticsGraph,
    next_id: &mut u32,
    seen: &mut HashSet<(TransportMode, u32, u32)>,
    mode: TransportMode,
    a: u32,
    b: u32,
    catalog: &BalanceCatalog,
    lattice: &[DVec3],
    voronoi: &[Vec<u32>],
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
        EARTH_ID, lattice, substrates, voronoi, sovereigns, &graph.chokepoints,
        EARTH_RADIUS_KM, mode, a, b, speed,
    ) else {
        return;
    };
    let origin = SurfaceNodeId { body_id: EARTH_ID, node_index: a };
    let destination = SurfaceNodeId { body_id: EARTH_ID, node_index: b };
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
        in_transit: std::collections::VecDeque::new(),
    });
    *next_id += 1;
}

fn nearest_lithic_matching(
    bundle: &Earth32kSeedBundle,
    lattice: &[DVec3],
    lat_deg: f64,
    lon_deg: f64,
    max_km: f64,
    pred: impl Fn(usize) -> bool,
) -> Option<usize> {
    let target = lat_lon_deg_to_unit_pos(lat_deg, lon_deg);
    let mut best: Option<(f64, usize)> = None;
    for (idx, &pos) in lattice.iter().enumerate() {
        if bundle.earth_seed.records[idx].substrate != SurfaceDomain::Lithic || !pred(idx) {
            continue;
        }
        let d = great_circle_distance_km(pos, target, EARTH_RADIUS_KM);
        if d <= max_km && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, idx));
        }
    }
    best.map(|(_, idx)| idx)
}
