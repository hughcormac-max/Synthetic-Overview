//! Hermetic Slice 0 data, RON balance, 13-chokepoint real-Earth resolution,
//! SOWORLD1 checksum, and 320-node Micro-Earth integration tests.

use std::collections::HashSet;
use std::path::Path;

use sim_core::{
    AdminStatus, AssetStack, ClassAArchetype, ClassBCorridorKind, ClassCFleetKind, CommodityId,
    CommodityTier, Organisation, ResourceCategory, SurfaceLogisticsGraph, TrialStage,
    compute_world_state_hash,
};
use sim_data::{
    BalanceCatalog, EARTH_ID, EARTH_WORLD_HEADER_BYTES, EARTH_WORLD_RECORD_BYTES, EarthSeed,
    EarthWorldNodeRecord, EarthWorldSeed, MICRO_EARTH_NODE_COUNT, MICRO_EARTH_TOTAL_POP,
    build_and_hydrate_micro_earth, resolve_chokepoints,
};

#[test]
fn trial1a_balance_closes_with_zero_t4_dependencies() {
    let catalog = BalanceCatalog::load_embedded(TrialStage::Trial1a).expect("load Trial1a");
    catalog.validate().expect("Trial1a validates cleanly");
    assert!(catalog.preset_by_key("power_nuclear_fission").is_none());
    assert!(catalog.preset_by_key("ext_coal_mine").is_some());
    assert_eq!(catalog.corridors.len(), ClassBCorridorKind::COUNT);
    assert_eq!(catalog.fleet_pools.len(), ClassCFleetKind::COUNT);
    assert_eq!(catalog.chokepoints.len(), 13);
}

#[test]
fn trial1b_overlay_enables_t4_and_nuclear_fission_without_code_changes() {
    let catalog = BalanceCatalog::load_embedded(TrialStage::Trial1b).expect("load Trial1b");
    catalog.validate().expect("Trial1b validates cleanly");
    assert!(catalog.preset_by_key("power_nuclear_fission").is_some());
    assert!(catalog.preset_by_key("proc_nuclear_enrichment").is_some());
    assert!(catalog.preset_by_key("compute_supercomputer_quantum").is_some());
    assert!(catalog.preset_by_key("proc_aid_4").is_some());
    assert!(
        catalog.preset_by_key("power_fusion").is_none(),
        "Fusion remains deferred past Trial 1b"
    );

    let aid4 = catalog.preset_by_key("proc_aid_4").expect("aid4");
    assert!(
        aid4.inputs
            .iter()
            .any(|i| i.commodity == CommodityId::new(ResourceCategory::Crop, CommodityTier::T4))
    );
}

#[test]
fn earth_13_chokepoints_resolve_on_real_earth_32k_seed() {
    let seed_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/seeds/earth_32000.soseed");
    let seed = EarthSeed::read_from_path(&seed_path).expect("read committed earth_32000.soseed");
    let catalog = BalanceCatalog::load_embedded(TrialStage::Trial1a).expect("load catalog");
    assert_eq!(catalog.chokepoints.len(), 13);

    let resolved = resolve_chokepoints(
        EARTH_ID,
        &seed,
        None,
        &catalog.chokepoints,
        250.0,
        |_| None,
    )
    .expect("all 13 Earth chokepoints resolve on real 32k Earth");

    assert_eq!(resolved.len(), 13);
    for cp in &resolved {
        assert_ne!(
            cp.resolved_edge.0, cp.resolved_edge.1,
            "chokepoint {} resolved identical endpoints",
            cp.slug
        );
        assert!(
            cp.injected_synthetic_edge || !cp.gated_edges.is_empty(),
            "chokepoint {} neither injected a synthetic edge nor gated any natural ocean edges",
            cp.slug
        );
    }

    let by_slug = |slug: &str| {
        resolved
            .iter()
            .find(|c| c.slug == slug)
            .unwrap_or_else(|| panic!("missing chokepoint {slug}"))
    };
    let suez = by_slug("suez_canal");
    assert_eq!(
        suez.resolved_edge.1.node_index, 8645,
        "suez_canal approach B must stay mapped to Red Sea #8645 (got #{})",
        suez.resolved_edge.1.node_index
    );
    let kiel = by_slug("kiel_canal");
    assert_eq!(
        kiel.resolved_edge.1.node_index, 2948,
        "kiel_canal approach B must stay mapped to SW Baltic #2948 (got #{})",
        kiel.resolved_edge.1.node_index
    );
}

#[test]
fn soworld1_binary_roundtrip_and_checksum_validation() {
    let seed = EarthWorldSeed {
        node_count: 2,
        records: vec![
            EarthWorldNodeRecord {
                sovereign_country_idx: 0,
                primary_culture_idx: 0,
                admin_status: AdminStatus::Core,
                flags: 1,
                population: 1_234_567,
                biosphere_fertility: 0.72,
                local_insolation_factor: 0.85,
                geothermal_kinetic_potential: 0.30,
                wind_capacity_factor: 0.40,
                hydro_potential: 0.55,
                deposit_grades: [0.9, 0.4, 0.5, 0.1, 0.95, 0.6, 0.3, 0.2, 0.7],
            },
            EarthWorldNodeRecord {
                sovereign_country_idx: u16::MAX,
                primary_culture_idx: 0,
                admin_status: AdminStatus::Territory,
                flags: 0,
                population: 0,
                biosphere_fertility: 0.0,
                local_insolation_factor: 0.90,
                geothermal_kinetic_potential: 0.0,
                wind_capacity_factor: 0.50,
                hydro_potential: 0.0,
                deposit_grades: [0.0; 9],
            },
        ],
    };

    let mut bytes = seed.to_bytes().expect("encode SOWORLD1");
    assert_eq!(bytes.len(), EARTH_WORLD_HEADER_BYTES + 2 * EARTH_WORLD_RECORD_BYTES);
    let decoded = EarthWorldSeed::from_bytes(&bytes).expect("decode SOWORLD1");
    assert_eq!(decoded, seed);

    bytes[EARTH_WORLD_HEADER_BYTES + 10] ^= 0x55;
    assert!(EarthWorldSeed::from_bytes(&bytes).is_err());
}

#[test]
fn micro_earth_320_covers_all_28_primitives_and_hydrates_deterministically() {
    for stage in [TrialStage::Trial1a, TrialStage::Trial1b] {
        let (fixture, mut world_a) = build_and_hydrate_micro_earth(stage).expect("hydrate A");
        let (_, mut world_b) = build_and_hydrate_micro_earth(stage).expect("hydrate B");

        assert_eq!(fixture.earth_seed.node_count, MICRO_EARTH_NODE_COUNT);
        let pop_sum: u64 = fixture.world_seed.records.iter().map(|r| r.population).sum();
        assert_eq!(pop_sum, MICRO_EARTH_TOTAL_POP);
        assert_eq!(fixture.chokepoints.len(), 2);

        let mut seen_a = HashSet::new();
        let mut q = world_a.query::<&AssetStack>();
        for s in q.iter(&world_a) {
            seen_a.insert(s.key.archetype);
        }
        assert_eq!(seen_a.len(), ClassAArchetype::COUNT);

        let org_count = world_a.query::<&Organisation>().iter(&world_a).count();
        assert_eq!(org_count, 5);
        assert_eq!(world_a.resource::<SurfaceLogisticsGraph>().chokepoints.len(), 2);

        assert_eq!(
            compute_world_state_hash(&mut world_a),
            compute_world_state_hash(&mut world_b)
        );
    }
}
