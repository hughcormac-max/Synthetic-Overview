//! Hermetic Slice 2 world-seeding invariants for both `micro-earth` (320 nodes) and
//! real `earth-32k` (`SOEARTH1` + `SOWORLD1` + `earth_countries.ron`).

use std::collections::HashSet;
use std::path::Path;

use sim_core::{
    AssetOutput, AssetStack, ClassAArchetype, ClassCFleetKind, CommodityTier, ConstructionQueue,
    EconomySolverConfig, HOURLY_TICK_SEC, LogisticsSolverConfig, NodeEconomy, ResourceCategory,
    ScalarFleetPool, SurfaceDomain, SurfaceLogisticsGraph, TransportMode, TrialStage,
    UtilityNetworkGraph, compute_world_state_hash, step_daily_economy, step_daily_logistics,
    step_ephemeris, step_hourly_utilities,
};
use sim_data::{
    BalanceCatalog, build_and_hydrate_micro_earth, hydrate_earth_32k_world, load_earth_32k_bundle,
};

fn assert_common_seeding_invariants(
    world: &mut bevy_ecs::prelude::World,
    catalog: &BalanceCatalog,
    expected_chokepoints: usize,
    label: &str,
) {
    // 1. All 21 Class A archetypes present; T4 respects TrialStage; zero Fusion.
    let mut seen_arch = HashSet::new();
    let mut seen_t4 = 0usize;
    let mut stack_count = 0usize;
    for stack in world.query::<&AssetStack>().iter(world) {
        stack_count += 1;
        seen_arch.insert(stack.key.archetype);
        let preset = catalog
            .preset_by_id(stack.key.preset_id)
            .unwrap_or_else(|| panic!("{label}: unknown preset {:?}", stack.key.preset_id));
        assert_ne!(preset.key, "power_fusion", "{label}: Fusion must not be seeded");
        if matches!(preset.output, AssetOutput::Stockpile(c) if c.tier == CommodityTier::T4)
            || preset.key == "power_nuclear_fission"
            || preset.key == "compute_supercomputer_quantum"
        {
            seen_t4 += 1;
        }
    }
    assert_eq!(seen_arch.len(), ClassAArchetype::COUNT, "{label}: missing Class A archetypes");
    if catalog.stage == TrialStage::Trial1a {
        assert_eq!(seen_t4, 0, "{label}: Trial1a must have zero T4 stacks");
    } else {
        assert!(seen_t4 > 0, "{label}: Trial1b must seed T4 stacks incl. NuclearFission");
    }

    // Every AssetStack indexed in NodeEconomy.assets.
    let indexed: usize = world.query::<&NodeEconomy>().iter(world).map(|e| e.assets.len()).sum();
    assert_eq!(indexed, stack_count, "{label}: NodeEconomy.assets index mismatch");

    // 2. Both Class C fleet pool kinds present with generous capacity.
    let mut fleet_kinds = HashSet::new();
    for pool in world.query::<&ScalarFleetPool>().iter(world) {
        fleet_kinds.insert(pool.kind);
        assert!(pool.capacity_kt_km_day > 1.0e6, "{label}: fleet pool too small");
        assert!(
            pool.locked_by_stalled_kt_km_day.abs() <= 1.0e-12,
            "{label}: initial locked fleet != 0"
        );
    }
    assert!(fleet_kinds.contains(&ClassCFleetKind::MerchantFleetPool), "{label}: missing MerchantFleetPool");
    assert!(fleet_kinds.contains(&ClassCFleetKind::AirCargoFleetPool), "{label}: missing AirCargoFleetPool");

    // 3. Class B corridors & chokepoints present, node_to_routes consistent.
    let net = world.resource::<UtilityNetworkGraph>();
    assert!(!net.power_corridors.is_empty(), "{label}: missing PowerCorridor");
    assert!(!net.comms_corridors.is_empty(), "{label}: missing CommsCorridor");

    let lg = world.resource::<SurfaceLogisticsGraph>();
    assert_eq!(lg.chokepoints.len(), expected_chokepoints, "{label}: chokepoint count mismatch");
    assert!(!lg.corridors.is_empty(), "{label}: logistics corridors empty");
    let mut modes = HashSet::new();
    for c in &lg.corridors {
        modes.insert(c.mode);
        assert!(c.path.len() >= 2, "{label}: corridor {:?} path < 2", c.id);
        assert!(c.distance_km.is_finite() && c.distance_km > 0.0, "{label}: invalid distance");
        for &node in &c.path {
            let list = lg
                .node_to_routes
                .get(&node)
                .unwrap_or_else(|| panic!("{label}: node_to_routes missing {node:?}"));
            assert!(list.contains(&c.id), "{label}: node_to_routes missing corridor {:?}", c.id);
        }
    }
    assert!(modes.contains(&TransportMode::Rail), "{label}: missing Rail corridors");
    assert!(modes.contains(&TransportMode::Pipeline), "{label}: missing Pipeline corridors");
    assert!(modes.contains(&TransportMode::Maritime), "{label}: missing Maritime corridors");
    assert!(modes.contains(&TransportMode::AirCargo), "{label}: missing AirCargo corridors");

    // 5. Wave 2 solver configs are inserted and valid.
    assert!(world.contains_resource::<EconomySolverConfig>(), "{label}: missing EconomySolverConfig");
    assert!(world.contains_resource::<ConstructionQueue>(), "{label}: missing ConstructionQueue");
    assert!(world.contains_resource::<LogisticsSolverConfig>(), "{label}: missing LogisticsSolverConfig");
    assert!(
        !world.resource::<EconomySolverConfig>().presets.is_empty(),
        "{label}: EconomySolverConfig.presets empty"
    );

    // 4. Stockpile invariants + median price ratio within [0.40, 2.50].
    let mut p_base = [[100.0_f64; 4]; 13];
    for cat_bal in &catalog.commodities.categories {
        p_base[cat_bal.category.index()] = cat_bal.p_base;
    }
    let mut ratios = Vec::new();
    let mut max_throughput = 0.0_f32;
    for econ in world.query::<&NodeEconomy>().iter(world) {
        econ.stockpiles.validate_invariants().expect("stockpile invariants");
        max_throughput = max_throughput.max(econ.local_logistics_throughput);
        for cat in ResourceCategory::ALL {
            for tier in CommodityTier::ALL {
                let cell = econ.stockpiles.get(sim_core::CommodityId::new(cat, tier));
                if cell.max_cap_kt > 0.0 {
                    assert!(cell.current_kt <= cell.max_cap_kt, "{label}: current > max_cap");
                    ratios.push(cell.potential_spot / p_base[cat.index()][tier.index()]);
                }
            }
        }
    }
    assert!(max_throughput >= 1_000.0, "{label}: expected MegaportGateway 10x throughput multiplier");
    ratios.sort_by(f64::total_cmp);
    assert!(!ratios.is_empty(), "{label}: no active stockpile cells");
    let median = ratios[ratios.len() / 2];
    assert!(
        (0.40..=2.50).contains(&median),
        "{label}: median price ratio {median} outside [0.40, 2.50]"
    );
}

#[test]
fn micro_earth_seeds_all_28_primitives_chokepoint_routes_and_determinism() {
    for stage in [TrialStage::Trial1a, TrialStage::Trial1b] {
        let catalog = BalanceCatalog::load_embedded(stage).expect("load catalog");
        let (_, mut world_a) = build_and_hydrate_micro_earth(stage).expect("hydrate A");
        let (_, mut world_b) = build_and_hydrate_micro_earth(stage).expect("hydrate B");
        let label = format!("micro-{stage:?}");

        assert_common_seeding_invariants(&mut world_a, &catalog, 2, &label);

        let lg = world_a.resource::<SurfaceLogisticsGraph>();
        let crossed_slugs: HashSet<&str> = lg
            .corridors
            .iter()
            .flat_map(|c| c.chokepoints_crossed.iter())
            .filter_map(|id| lg.chokepoints.iter().find(|cp| cp.id == *id).map(|cp| cp.slug.as_str()))
            .collect();
        assert!(
            crossed_slugs.contains("micro_suez"),
            "{label}: no Maritime corridor crosses micro_suez (crossed={crossed_slugs:?})"
        );
        assert!(
            crossed_slugs.contains("micro_hormuz"),
            "{label}: no Maritime corridor crosses micro_hormuz (crossed={crossed_slugs:?})"
        );

        assert_eq!(
            compute_world_state_hash(&mut world_a),
            compute_world_state_hash(&mut world_b),
            "{label}: hydration not deterministic"
        );

        let econ = step_daily_economy(&mut world_a).expect("micro daily economy");
        assert!(econ.total_produced_kt > 0.0, "{label}: expected positive production");
        let logi = step_daily_logistics(&mut world_a).expect("micro daily logistics");
        assert!(logi.dispatched_kt >= 0.0 && logi.dispatched_kt.is_finite(), "{label}: invalid dispatched_kt");
    }
}

#[test]
fn real_earth_32k_seeds_all_28_primitives_strategic_corridors_and_slice1_utilities() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/seeds");
    let bundle = load_earth_32k_bundle(
        &base.join("earth_32000.soseed"),
        &base.join("earth_32000_trial1.soworld"),
        &base.join("earth_countries.ron"),
    )
    .expect("load real Earth-32k bundle");

    for stage in [TrialStage::Trial1a, TrialStage::Trial1b] {
        let catalog = BalanceCatalog::load_embedded(stage).expect("load catalog");
        let mut world = hydrate_earth_32k_world(&bundle, &catalog).expect("hydrate real Earth-32k");
        let label = format!("earth32k-{stage:?}");

        assert_common_seeding_invariants(&mut world, &catalog, 13, &label);

        let lg = world.resource::<SurfaceLogisticsGraph>();
        assert!(
            lg.corridors.len() <= 800,
            "{label}: expected lean corridor count <= 800, got {}",
            lg.corridors.len()
        );
        let crossed_slugs: HashSet<&str> = lg
            .corridors
            .iter()
            .flat_map(|c| c.chokepoints_crossed.iter())
            .filter_map(|id| lg.chokepoints.iter().find(|cp| cp.id == *id).map(|cp| cp.slug.as_str()))
            .collect();
        assert!(
            crossed_slugs.contains("suez_canal"),
            "{label}: no Maritime corridor crosses suez_canal (crossed={crossed_slugs:?})"
        );
        assert!(
            crossed_slugs.contains("strait_of_hormuz"),
            "{label}: no Maritime corridor crosses strait_of_hormuz (crossed={crossed_slugs:?})"
        );
        for cp in &lg.chokepoints {
            let a = cp.resolved_edge.0.node_index as usize;
            let b = cp.resolved_edge.1.node_index as usize;
            assert_eq!(bundle.earth_seed.records[a].substrate, SurfaceDomain::Hydrospheric);
            assert_eq!(bundle.earth_seed.records[b].substrate, SurfaceDomain::Hydrospheric);
            assert_ne!(a, b);
        }

        // Verify Slice 1 utility invariants hold after adding all 21 Class A archetypes.
        let mut min_weighted = 1.0_f64;
        let mut min_p0 = 1.0_f64;
        let mut max_residual = 0.0_f64;
        let mut max_overuse = 0.0_f64;
        let mut air_gap_leaks = 0u32;
        for _ in 0..24 {
            step_ephemeris(&mut world, HOURLY_TICK_SEC).expect("ephemeris");
            let summary = step_hourly_utilities(&mut world).expect("utility step");
            min_weighted = min_weighted.min(summary.weighted_power_fulfillment);
            min_p0 = min_p0.min(summary.p0_power_fulfillment);
            max_residual = max_residual.max(summary.max_power_residual_gw);
            max_overuse = max_overuse.max(summary.compute.overuse());
            air_gap_leaks += summary.compute.air_gap_violations;
        }
        assert!(max_residual <= 1.0e-9, "{label}: residual {max_residual}");
        assert!(max_overuse <= 1.0e-9, "{label}: compute overuse {max_overuse}");
        assert_eq!(air_gap_leaks, 0, "{label}: air-gap leak detected");
        assert!(min_weighted >= 0.92, "{label}: weighted {min_weighted} < 0.92");
        assert!(min_p0 >= 0.99, "{label}: p0 {min_p0} < 0.99");

        let econ = step_daily_economy(&mut world).expect("earth32k daily economy");
        assert!(econ.total_produced_kt > 0.0, "{label}: expected positive Earth-32k production");
        let logi = step_daily_logistics(&mut world).expect("earth32k daily logistics");
        assert!(logi.dispatched_kt >= 0.0 && logi.dispatched_kt.is_finite(), "{label}: invalid dispatched_kt");
    }
}
