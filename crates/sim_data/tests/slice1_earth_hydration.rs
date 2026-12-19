//! Hermetic Slice 1 tests for `earth_hydrate`, `micro_earth` 30-day utility soaks,
//! Voronoi neighbor integration, and all-13 Earth chokepoint basin sanity.

use std::path::Path;

use sim_core::{
    AdminStatus, AssetStack, EARTH_NODE_COUNT, HOURLY_TICK_SEC, NodeEconomy, NodeSpatial,
    SurfaceDomain, SurfaceLogisticsGraph, TrialStage, UtilityNetworkGraph, UtilitySolverConfig,
    step_ephemeris, step_hourly_utilities,
};
use sim_data::{
    BalanceCatalog, CountryProvenance, CountrySeedProfile, CountrySeedTable, DataProvenance,
    EARTH_ID, Earth32kSeedBundle, EarthSeed, EarthWorldNodeRecord, EarthWorldSeed,
    MICRO_EARTH_TOTAL_POP, NO_SOVEREIGN_COUNTRY, RegimeArchetype, build_and_hydrate_micro_earth,
    hydrate_earth_32k_world, resolve_chokepoints,
};

#[test]
fn micro_earth_30d_utility_soak_meets_slice1_bounds_and_populates_assets() {
    for stage in [TrialStage::Trial1a, TrialStage::Trial1b] {
        let (fixture, mut world) = build_and_hydrate_micro_earth(stage).expect("hydrate micro");
        let pop_sum: u64 = fixture.world_seed.records.iter().map(|r| r.population).sum();
        assert_eq!(pop_sum, MICRO_EARTH_TOTAL_POP);

        let stack_count = world.query::<&AssetStack>().iter(&world).count();
        let indexed_count: usize = world
            .query::<&NodeEconomy>()
            .iter(&world)
            .map(|e| e.assets.len())
            .sum();
        assert_eq!(indexed_count, stack_count, "every AssetStack must be indexed in NodeEconomy.assets");

        let power_pairs: Vec<_> = {
            let net = world.resource::<UtilityNetworkGraph>();
            assert!(!net.power_corridors.is_empty());
            assert!(!net.comms_corridors.is_empty());
            net.power_corridors
                .iter()
                .map(|e| (e.node_a, e.node_b))
                .collect()
        };
        assert!(world.contains_resource::<UtilitySolverConfig>());

        // Confirm isolated island nodes are not wired to mainland power grids.
        let mut lons = std::collections::HashMap::new();
        for spatial in world.query::<&NodeSpatial>().iter(&world) {
            lons.insert(spatial.id, spatial.lon_deg);
        }
        for (node_a, node_b) in power_pairs {
            let lon_a = lons[&node_a];
            let lon_b = lons[&node_b];
            assert_eq!(
                lon_a < -120.0,
                lon_b < -120.0,
                "power corridor must not bridge isolated island to mainland"
            );
        }

        let mut min_weighted = 1.0_f64;
        let mut min_p0 = 1.0_f64;
        let mut max_residual = 0.0_f64;
        let mut max_overuse = 0.0_f64;
        let mut air_gap_leaks = 0u32;

        for _ in 0..(30 * 24) {
            step_ephemeris(&mut world, HOURLY_TICK_SEC).expect("ephemeris");
            let summary = step_hourly_utilities(&mut world).expect("utility step");
            min_weighted = min_weighted.min(summary.weighted_power_fulfillment);
            min_p0 = min_p0.min(summary.p0_power_fulfillment);
            max_residual = max_residual.max(summary.max_power_residual_gw);
            max_overuse = max_overuse.max(summary.compute.overuse());
            air_gap_leaks += summary.compute.air_gap_violations;
        }

        assert!(max_residual <= 1.0e-9, "{stage:?} residual {max_residual}");
        assert!(max_overuse <= 1.0e-9, "{stage:?} compute overuse {max_overuse}");
        assert_eq!(air_gap_leaks, 0, "{stage:?} air-gap leak detected");
        assert!(
            min_weighted >= 0.92,
            "{stage:?} min weighted_power_fulfillment {min_weighted} < 0.92"
        );
        assert!(
            min_p0 >= 0.99,
            "{stage:?} min p0_power_fulfillment {min_p0} < 0.99"
        );
    }
}

#[test]
fn earth_32k_bundle_hydrates_in_memory_and_solves_utilities() {
    let seed_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/seeds/earth_32000.soseed");
    let earth_seed = EarthSeed::read_from_path(&seed_path).expect("read earth_32000.soseed");
    assert_eq!(earth_seed.node_count, EARTH_NODE_COUNT);

    let world_records: Vec<EarthWorldNodeRecord> = earth_seed
        .records
        .iter()
        .enumerate()
        .map(|(i, geo)| {
            let is_land = geo.substrate == SurfaceDomain::Lithic;
            let pop = if is_land && i % 8 == 0 {
                1_200_000
            } else if is_land && i % 20 == 0 {
                20_000
            } else {
                0
            };
            EarthWorldNodeRecord {
                sovereign_country_idx: if is_land { 0 } else { NO_SOVEREIGN_COUNTRY },
                primary_culture_idx: 0,
                admin_status: AdminStatus::Core,
                flags: u8::from(is_land),
                population: pop,
                biosphere_fertility: if is_land { 0.5 } else { 0.0 },
                local_insolation_factor: 0.75,
                geothermal_kinetic_potential: if is_land { 0.25 } else { 0.0 },
                wind_capacity_factor: 0.35,
                hydro_potential: if is_land { 0.25 } else { 0.0 },
                deposit_grades: if is_land { [0.6; 9] } else { [0.0; 9] },
            }
        })
        .collect();

    let prov = CountryProvenance {
        labor_sector: DataProvenance::RegionalArchetype,
        education: DataProvenance::RegionalArchetype,
        wealth: DataProvenance::RegionalArchetype,
        health: DataProvenance::RegionalArchetype,
        age_and_pop: DataProvenance::RegionalArchetype,
    };
    let countries = CountrySeedTable {
        countries: vec![CountrySeedProfile {
            iso_a3: *b"TER",
            name: "Terra Test".to_string(),
            regime_archetype: RegimeArchetype::Democracy,
            gdp_per_capita_ppp: 25_000.0,
            target_pop_2030: 1_000_000_000,
            employment_status: [0.05, 0.55, 0.40],
            sector: [0.15, 0.05, 0.22, 0.12, 0.16, 0.16, 0.08, 0.06],
            qualification: [0.20, 0.30, 0.25, 0.19, 0.06],
            education: [0.05, 0.20, 0.42, 0.26, 0.07],
            wealth: [0.10, 0.24, 0.42, 0.18, 0.06],
            civic_attitude: [0.04, 0.14, 0.32, 0.36, 0.14],
            health: [0.03, 0.10, 0.32, 0.42, 0.13],
            age_bracket: [0.24, 0.19, 0.22, 0.21, 0.14],
            legal_status: [0.0, 0.02, 0.02, 0.06, 0.90],
            cultural_integration: [0.08, 0.20, 0.72],
            provenance: prov,
        }],
    };
    let bundle = Earth32kSeedBundle {
        earth_seed,
        world_seed: EarthWorldSeed {
            node_count: EARTH_NODE_COUNT,
            records: world_records,
        },
        countries,
    };
    let catalog = BalanceCatalog::load_embedded(TrialStage::Trial1a).expect("load catalog");
    let mut world = hydrate_earth_32k_world(&bundle, &catalog).expect("hydrate 32k");

    assert_eq!(world.query::<&NodeSpatial>().iter(&world).count(), 32_000);
    assert_eq!(world.resource::<SurfaceLogisticsGraph>().chokepoints.len(), 13);

    step_ephemeris(&mut world, HOURLY_TICK_SEC).expect("ephemeris");
    let summary = step_hourly_utilities(&mut world).expect("utility step");
    assert!(summary.max_power_residual_gw <= 1.0e-9);
    assert!(summary.compute.overuse() <= 1.0e-9);
    assert_eq!(summary.compute.air_gap_violations, 0);
    assert!(summary.weighted_power_fulfillment >= 0.92, "weighted={}", summary.weighted_power_fulfillment);
    assert!(summary.p0_power_fulfillment >= 0.99, "p0={}", summary.p0_power_fulfillment);
}

#[test]
fn earth_13_chokepoints_all_map_to_hydrospheric_ocean_basins() {
    let seed_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/seeds/earth_32000.soseed");
    let seed = EarthSeed::read_from_path(&seed_path).expect("read earth_32000.soseed");
    let catalog = BalanceCatalog::load_embedded(TrialStage::Trial1a).expect("load catalog");
    let resolved = resolve_chokepoints(EARTH_ID, &seed, None, &catalog.chokepoints, 250.0, |_| None)
        .expect("resolve 13 chokepoints");

    assert_eq!(resolved.len(), 13);
    for cp in &resolved {
        let a = cp.resolved_edge.0.node_index as usize;
        let b = cp.resolved_edge.1.node_index as usize;
        assert_eq!(seed.records[a].substrate, SurfaceDomain::Hydrospheric, "{}", cp.slug);
        assert_eq!(seed.records[b].substrate, SurfaceDomain::Hydrospheric, "{}", cp.slug);
        assert_ne!(a, b, "{}", cp.slug);
    }
}
