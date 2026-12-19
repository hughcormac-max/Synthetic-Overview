//! Deterministic 320-node synthetic Micro-Earth topology, geography, and polity seeding.

use glam::DVec3;
use sim_core::{
    AdminStatus, AstroNodeId, ChokepointKind, ChokepointStatus, EARTH_RADIUS_KM, SurfaceDomain,
    generate_fibonacci_lattice, unit_pos_to_lat_lon_deg,
};

use crate::balance::ChokepointSpec;
use crate::chokepoints::geodesic_distance_km;
use crate::earth_seed::{EarthNodeRecord, EarthSeed};
use crate::world_seed::{
    CountryProvenance, CountrySeedProfile, CountrySeedTable, DataProvenance, EarthWorldNodeRecord,
    EarthWorldSeed, NO_SOVEREIGN_COUNTRY, RegimeArchetype,
};

/// Canonical node count for the fast synthetic Micro-Earth soak fixture.
pub const MICRO_EARTH_NODE_COUNT: u32 = 320;

/// Canonical `AstroNodeId` for the synthetic Micro-Earth globe.
pub const MICRO_EARTH_BODY_ID: AstroNodeId = AstroNodeId(3);

/// Exact target total human population across all 3 sovereign polities (`100M`).
pub const MICRO_EARTH_TOTAL_POP: u64 = 100_000_000;

/// Builds deterministic Voronoi-like neighbor adjacency (~6 closest nodes) for Micro-Earth.
pub fn build_neighbors(lattice: &[DVec3]) -> Vec<Vec<u32>> {
    let n = lattice.len();
    let mut adj = vec![Vec::new(); n];
    let mut dists: Vec<(f64, u32)> = Vec::with_capacity(n);

    for i in 0..n {
        dists.clear();
        for j in 0..n {
            if i == j {
                continue;
            }
            dists.push((
                geodesic_distance_km(lattice[i], lattice[j], EARTH_RADIUS_KM),
                j as u32,
            ));
        }
        dists.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        for &(_, nbr) in dists.iter().take(6) {
            if !adj[i].contains(&nbr) {
                adj[i].push(nbr);
            }
            if !adj[nbr as usize].contains(&(i as u32)) {
                adj[nbr as usize].push(i as u32);
            }
        }
    }
    for row in &mut adj {
        row.sort_unstable();
    }
    adj
}

/// Returns the 2 synthetic chokepoint specs (`micro_suez` reroutable canal + `micro_hormuz` strait).
pub fn micro_chokepoint_specs() -> Vec<ChokepointSpec> {
    vec![
        ChokepointSpec {
            id: 0,
            slug: "micro_suez".to_string(),
            kind: ChokepointKind::Canal,
            anchor_lat_deg: 10.0,
            anchor_lon_deg: -72.0,
            approach_a_lat_deg: 10.0,
            approach_a_lon_deg: -120.0,
            approach_b_lat_deg: 10.0,
            approach_b_lon_deg: -20.0,
            gate_radius_km: 1_800.0,
            sovereign_isos: vec!["MCH".to_string()],
            daily_cap_kt: 5_000.0,
            toll_credits_per_kt: 10.0,
            transit_delay_days: 1,
            default_status: ChokepointStatus::Open,
        },
        ChokepointSpec {
            id: 1,
            slug: "micro_hormuz".to_string(),
            kind: ChokepointKind::Strait,
            anchor_lat_deg: 8.0,
            anchor_lon_deg: 46.0,
            approach_a_lat_deg: 8.0,
            approach_a_lon_deg: 68.0,
            approach_b_lat_deg: 8.0,
            approach_b_lon_deg: 24.0,
            gate_radius_km: 1_800.0,
            sovereign_isos: vec!["RFD".to_string(), "MCH".to_string()],
            daily_cap_kt: 6_000.0,
            toll_credits_per_kt: 3.0,
            transit_delay_days: 1,
            default_status: ChokepointStatus::Open,
        },
    ]
}

/// Builds the 3 sovereign country profiles (`IND`, `RFD`, `MCH`) totaling `100M` population.
pub fn build_micro_countries() -> CountrySeedTable {
    let prov = CountryProvenance {
        labor_sector: DataProvenance::RegionalArchetype,
        education: DataProvenance::RegionalArchetype,
        wealth: DataProvenance::RegionalArchetype,
        health: DataProvenance::RegionalArchetype,
        age_and_pop: DataProvenance::RegionalArchetype,
    };
    CountrySeedTable {
        countries: vec![
            CountrySeedProfile {
                iso_a3: *b"IND",
                name: "Industrial Republic".to_string(),
                regime_archetype: RegimeArchetype::Democracy,
                gdp_per_capita_ppp: 54_000.0,
                target_pop_2030: 45_000_000,
                employment_status: [0.05, 0.56, 0.39],
                sector: [0.06, 0.04, 0.28, 0.12, 0.18, 0.17, 0.10, 0.05],
                qualification: [0.16, 0.28, 0.28, 0.21, 0.07],
                education: [0.02, 0.12, 0.42, 0.34, 0.10],
                wealth: [0.05, 0.18, 0.48, 0.23, 0.06],
                civic_attitude: [0.03, 0.12, 0.30, 0.38, 0.17],
                health: [0.02, 0.08, 0.28, 0.48, 0.14],
                age_bracket: [0.19, 0.16, 0.22, 0.25, 0.18],
                legal_status: [0.0, 0.02, 0.02, 0.08, 0.88],
                cultural_integration: [0.06, 0.18, 0.76],
                provenance: prov,
            },
            CountrySeedProfile {
                iso_a3: *b"RFD",
                name: "Resource Federation".to_string(),
                regime_archetype: RegimeArchetype::Autocracy,
                gdp_per_capita_ppp: 22_000.0,
                target_pop_2030: 40_000_000,
                employment_status: [0.08, 0.52, 0.40],
                sector: [0.24, 0.18, 0.20, 0.10, 0.12, 0.06, 0.04, 0.06],
                qualification: [0.30, 0.34, 0.21, 0.12, 0.03],
                education: [0.08, 0.26, 0.42, 0.20, 0.04],
                wealth: [0.14, 0.30, 0.39, 0.13, 0.04],
                civic_attitude: [0.06, 0.16, 0.28, 0.32, 0.18],
                health: [0.04, 0.14, 0.38, 0.36, 0.08],
                age_bracket: [0.26, 0.20, 0.22, 0.20, 0.12],
                legal_status: [0.01, 0.04, 0.03, 0.05, 0.87],
                cultural_integration: [0.12, 0.22, 0.66],
                provenance: prov,
            },
            CountrySeedProfile {
                iso_a3: *b"MCH",
                name: "Maritime Commonwealth".to_string(),
                regime_archetype: RegimeArchetype::TradeHub,
                gdp_per_capita_ppp: 62_000.0,
                target_pop_2030: 15_000_000,
                employment_status: [0.04, 0.60, 0.36],
                sector: [0.04, 0.06, 0.18, 0.26, 0.14, 0.20, 0.08, 0.04],
                qualification: [0.14, 0.24, 0.28, 0.24, 0.10],
                education: [0.01, 0.10, 0.39, 0.38, 0.12],
                wealth: [0.04, 0.14, 0.44, 0.28, 0.10],
                civic_attitude: [0.02, 0.10, 0.34, 0.38, 0.16],
                health: [0.02, 0.06, 0.24, 0.50, 0.18],
                age_bracket: [0.17, 0.17, 0.24, 0.25, 0.17],
                legal_status: [0.0, 0.02, 0.02, 0.22, 0.74],
                cultural_integration: [0.08, 0.30, 0.62],
                provenance: prov,
            },
        ],
    }
}

/// Classifies geography and generates paired `EarthSeed` + `EarthWorldSeed` for `320` nodes.
pub fn build_micro_seeds(
    countries: &CountrySeedTable,
) -> (Vec<DVec3>, EarthSeed, EarthWorldSeed) {
    let lattice = generate_fibonacci_lattice(MICRO_EARTH_NODE_COUNT);
    let mut node_country: Vec<u16> = Vec::with_capacity(lattice.len());
    let mut geo_records = Vec::with_capacity(lattice.len());
    let mut country_nodes: [Vec<usize>; 3] = [Vec::new(), Vec::new(), Vec::new()];

    for (idx, &unit_pos) in lattice.iter().enumerate() {
        let (lat, lon) = unit_pos_to_lat_lon_deg(unit_pos);
        let (substrate, country_idx, elev, rgb) = classify_micro_node(lat, lon);
        if country_idx != NO_SOVEREIGN_COUNTRY {
            country_nodes[usize::from(country_idx)].push(idx);
        }
        node_country.push(country_idx);
        geo_records.push(EarthNodeRecord {
            elevation_m: elev,
            ruggedness: if substrate == SurfaceDomain::Lithic { 0.25 } else { 0.05 },
            geo_rgb: rgb,
            substrate,
            land_fraction: if substrate == SurfaceDomain::Hydrospheric { 0.0 } else { 1.0 },
        });
    }

    let mut pops = vec![0u64; lattice.len()];
    for (c_idx, nodes) in country_nodes.iter().enumerate() {
        let target = countries.countries[c_idx].target_pop_2030;
        let count = nodes.len() as u64;
        if count == 0 {
            continue;
        }
        let base = target / count;
        let rem = (target % count) as usize;
        for (pos, &node_idx) in nodes.iter().enumerate() {
            pops[node_idx] = base + u64::from(pos < rem);
        }
    }

    let world_records = lattice
        .iter()
        .enumerate()
        .map(|(idx, &unit_pos)| {
            let (lat, _lon) = unit_pos_to_lat_lon_deg(unit_pos);
            let c_idx = node_country[idx];
            let is_land = geo_records[idx].substrate == SurfaceDomain::Lithic;
            let deposit_base = match c_idx {
                0 => [0.8, 0.3, 0.3, 0.4, 1.0, 0.5, 0.4, 0.4, 0.4],
                1 => [0.9, 1.4, 1.5, 0.8, 1.2, 1.3, 1.4, 1.2, 1.5],
                2 => [0.9, 0.5, 0.4, 0.9, 0.8, 0.6, 1.1, 0.7, 0.3],
                _ => [0.0; 9],
            };
            EarthWorldNodeRecord {
                sovereign_country_idx: c_idx,
                primary_culture_idx: if c_idx == NO_SOVEREIGN_COUNTRY { 0 } else { c_idx },
                admin_status: AdminStatus::Core,
                flags: u8::from(is_land),
                population: pops[idx],
                biosphere_fertility: if is_land { (lat.to_radians().cos() as f32).max(0.2) } else { 0.0 },
                local_insolation_factor: (0.45 + 0.55 * lat.to_radians().cos().max(0.0)) as f32,
                geothermal_kinetic_potential: if is_land { 0.25 } else { 0.0 },
                wind_capacity_factor: 0.35,
                hydro_potential: if is_land { 0.30 } else { 0.0 },
                deposit_grades: deposit_base,
            }
        })
        .collect();

    let earth_seed = EarthSeed {
        node_count: MICRO_EARTH_NODE_COUNT,
        records: geo_records,
    };
    let world_seed = EarthWorldSeed {
        node_count: MICRO_EARTH_NODE_COUNT,
        records: world_records,
    };
    (lattice, earth_seed, world_seed)
}

fn classify_micro_node(lat: f64, lon: f64) -> (SurfaceDomain, u16, f32, [u8; 3]) {
    if lat.abs() >= 72.0 {
        return (SurfaceDomain::Cryospheric, NO_SOVEREIGN_COUNTRY, 1_200.0, [226, 232, 238]);
    }
    // West Continent (Industrial Republic) with southern cape and narrow Suez-like canal gap.
    let in_west = (-106.0..=-38.0).contains(&lon) && (-45.0..=52.0).contains(&lat);
    let in_suez_gap = (-84.0..=-60.0).contains(&lon) && (4.0..=16.0).contains(&lat);
    if in_west && !in_suez_gap {
        return (SurfaceDomain::Lithic, 0, 260.0, [78, 118, 72]);
    }
    // East Continent (Resource Federation) with inland gulf & dead-end Hormuz strait.
    let in_east = (34.0..=118.0).contains(&lon) && (-32.0..=54.0).contains(&lat);
    let in_hormuz_gulf = (56.0..=82.0).contains(&lon) && (-2.0..=18.0).contains(&lat);
    if in_east && !in_hormuz_gulf {
        return (SurfaceDomain::Lithic, 1, 420.0, [132, 116, 82]);
    }
    // Maritime Commonwealth trade archipelago + isolated resource island microgrid.
    let in_hub = (-18.0..=16.0).contains(&lon) && (-18.0..=22.0).contains(&lat);
    let in_island = (-165.0..=-142.0).contains(&lon) && (-22.0..=-4.0).contains(&lat);
    if in_hub || in_island {
        return (SurfaceDomain::Lithic, 2, 140.0, [96, 134, 96]);
    }
    (SurfaceDomain::Hydrospheric, NO_SOVEREIGN_COUNTRY, -2_800.0, [20, 48, 86])
}
