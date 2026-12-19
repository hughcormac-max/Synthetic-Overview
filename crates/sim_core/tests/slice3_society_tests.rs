use std::collections::HashMap;

use bevy_ecs::prelude::World;
use glam::Vec3;
use sim_core::{
    AdminStatus, AssetPresetId, AssetStack, AssetStackId, AssetStackKey, AstroNodeId,
    COHORT_ACTIVE_CELLS, COHORT_AXIS_BUCKETS, COHORT_AXIS_COUNT, ClassAArchetype, CohortAxis,
    CohortGrid, CommsLayer, CultureId, EmploymentStatus, HouseholdCashPools, NodeEconomy,
    NodeEnvironment, NodeSociety, NodeSpatial, OrganisationId, PAIR_OFFSETS, Qualification, Sector,
    SimError, SocietyLaborDemand, SocietyPresetSpec, SocietySolverConfig, SocietyStepSummary,
    StackStaffingCache, StockpileGrid, SurfaceDomain, SurfaceNodeId, NationOrgRollups,
    compute_world_state_hash, rebuild_nation_org_rollups, step_daily_society,
    step_monthly_demographics,
};
use smallvec::{SmallVec, smallvec};

const BODY_EARTH: AstroNodeId = AstroNodeId(3);

fn balanced_marginals() -> [&'static [f64]; COHORT_AXIS_COUNT] {
    [
        &[0.08, 0.62, 0.30],                         // EmploymentStatus
        &[0.15, 0.08, 0.22, 0.12, 0.18, 0.12, 0.08, 0.05], // Sector
        &[0.22, 0.35, 0.25, 0.14, 0.04],             // Qualification
        &[0.18, 0.28, 0.30, 0.18, 0.06],             // Education
        &[0.15, 0.30, 0.35, 0.15, 0.05],             // Wealth
        &[0.10, 0.20, 0.40, 0.20, 0.10],             // CivicAttitude
        &[0.08, 0.17, 0.35, 0.25, 0.15],             // Health
        &[0.24, 0.24, 0.24, 0.16, 0.12],             // AgeBracket
        &[0.05, 0.10, 0.70, 0.10, 0.05],             // LegalStatus
        &[0.10, 0.25, 0.65],                         // CulturalIntegration
    ]
}

fn spawn_surface_node(
    world: &mut World,
    node_index: u32,
    substrate: SurfaceDomain,
    sovereign: Option<OrganisationId>,
    cohort: Box<CohortGrid>,
    fulfillment: (f32, f32),
    cash: [f64; 5],
) -> SurfaceNodeId {
    let (ls, cons) = fulfillment;
    let id = SurfaceNodeId {
        body_id: BODY_EARTH,
        node_index,
    };
    let pop = cohort.total_headcount();
    let culture = sovereign.map(|o| CultureId(o.0 as u16));
    world.spawn((
        NodeSpatial {
            id,
            unit_pos: Vec3::X,
            lat_deg: 0.0,
            lon_deg: 0.0,
            area_km2: 15_000.0,
            neighbors: SmallVec::new(),
        },
        NodeEnvironment {
            substrate,
            elevation_m: if substrate == SurfaceDomain::Lithic { 100.0 } else { -500.0 },
            ruggedness: 0.1,
            geo_rgb: [120, 140, 100],
            land_fraction: if substrate == SurfaceDomain::Lithic { 1.0 } else { 0.0 },
            subsurface_shelter: 0.0,
            local_insolation_factor: 1.0,
            local_thermal_offset_k: 0.0,
            local_radiation_shielding: 1.0,
            geothermal_kinetic_potential: 0.2,
            wind_capacity_factor: 0.3,
            hydro_potential: 0.2,
            biosphere_fertility: 0.6,
        },
        NodeEconomy {
            stockpiles: StockpileGrid::boxed_default(),
            assets: Vec::new(),
            local_logistics_throughput: 100.0,
            local_grp: (pop as f64) * 20_000.0,
            life_support_fulfillment: ls,
            consumer_fulfillment: cons,
            household_cash: HouseholdCashPools {
                by_wealth_bucket: cash,
            },
        },
        NodeSociety {
            sovereign_org_id: sovereign,
            admin_status: AdminStatus::Core,
            primary_culture: culture,
            culture_origins: culture.map(|c| smallvec![(c, pop)]).unwrap_or_default(),
            cohort,
            local_inequality: 0.35,
            local_cohesion: 0.65,
            local_unrest: 0.10,
            political_clout: 1.0,
        },
    ));
    id
}

fn spawn_stack(
    world: &mut World,
    stack_id: u32,
    node_id: SurfaceNodeId,
    kind: (ClassAArchetype, AssetPresetId),
    owner: OrganisationId,
    count: u32,
    utilization: f32,
) {
    let (archetype, preset_id) = kind;
    world.spawn(AssetStack {
        id: AssetStackId(stack_id),
        key: AssetStackKey {
            node_id,
            archetype,
            preset_id,
            owner_org_id: owner,
            comms_layer: CommsLayer::PublicWeb,
        },
        count,
        avg_condition_health: 1.0,
        utilization,
        power_fulfillment: 1.0,
        compute_fulfillment: 1.0,
        stored_energy_gwh: 0.0,
        equipment_stock: 0.0,
        equity_shares: SmallVec::new(),
        is_network_gateway: false,
        has_civil_kyc_registry: false,
        has_kyc_banking: false,
    });
}

fn test_presets() -> HashMap<AssetPresetId, SocietyPresetSpec> {
    let mut map = HashMap::new();
    map.insert(
        AssetPresetId(801),
        SocietyPresetSpec {
            preset_id: AssetPresetId(801),
            archetype: ClassAArchetype::Manufacturer,
            sector: Sector::Industrial,
            labor: smallvec![
                SocietyLaborDemand { qualification: Qualification::Operative, count: 4_000 },
                SocietyLaborDemand { qualification: Qualification::Technician, count: 2_000 },
            ],
        },
    );
    map.insert(
        AssetPresetId(1501),
        SocietyPresetSpec {
            preset_id: AssetPresetId(1501),
            archetype: ClassAArchetype::School,
            sector: Sector::Civic,
            labor: smallvec![
                SocietyLaborDemand { qualification: Qualification::Technician, count: 1_500 },
                SocietyLaborDemand { qualification: Qualification::Specialist, count: 1_500 },
            ],
        },
    );
    map.insert(
        AssetPresetId(2001),
        SocietyPresetSpec {
            preset_id: AssetPresetId(2001),
            archetype: ClassAArchetype::ResearchLab,
            sector: Sector::Scientific,
            labor: smallvec![
                SocietyLaborDemand { qualification: Qualification::Specialist, count: 2_000 },
                SocietyLaborDemand { qualification: Qualification::Apex, count: 500 },
            ],
        },
    );
    map.insert(
        AssetPresetId(1401),
        SocietyPresetSpec {
            preset_id: AssetPresetId(1401),
            archetype: ClassAArchetype::Hospital,
            sector: Sector::Civic,
            labor: smallvec![
                SocietyLaborDemand { qualification: Qualification::Technician, count: 1_000 },
                SocietyLaborDemand { qualification: Qualification::Specialist, count: 1_000 },
            ],
        },
    );
    map
}

#[test]
fn transfer_along_axis_zero_drift_and_non_axis_untouched() {
    let mut grid = CohortGrid::seed_from_marginals_product(50_000, &balanced_marginals()).unwrap();
    let before = grid.clone();

    // Unconditioned transfer on EmploymentStatus: Unemployed -> Employed.
    let moved = grid
        .transfer_along_axis(
            CohortAxis::EmploymentStatus,
            EmploymentStatus::Unemployed as usize,
            EmploymentStatus::Employed as usize,
            1_200,
            None,
        )
        .unwrap();
    assert_eq!(moved, 1_200);
    grid.validate_invariants().unwrap();

    // All 36 pair matrices not involving EmploymentStatus must be bit-identical.
    for a in 1..COHORT_AXIS_COUNT {
        for b in (a + 1)..COHORT_AXIS_COUNT {
            let len = COHORT_AXIS_BUCKETS[a] * COHORT_AXIS_BUCKETS[b];
            let base = PAIR_OFFSETS[a][b];
            assert_eq!(
                &grid.cells[base..base + len],
                &before.cells[base..base + len],
                "non-axis pair ({a}, {b}) mutated"
            );
        }
    }

    // Conditioned transfer with zero weights on all populated cells must fall back to capacity.
    let zero_weights = [0.0_f64; 8];
    let moved_fallback = grid
        .transfer_along_axis(
            CohortAxis::EmploymentStatus,
            EmploymentStatus::Unemployed as usize,
            EmploymentStatus::Employed as usize,
            500,
            Some((CohortAxis::Sector, &zero_weights)),
        )
        .unwrap();
    assert_eq!(moved_fallback, 500);
    grid.validate_invariants().unwrap();

    // Conditioned transfer strongly preferring Scientific sector shifts Scientific employed share.
    let sci_before = grid.pair_cell(
        CohortAxis::EmploymentStatus,
        EmploymentStatus::Employed as usize,
        CohortAxis::Sector,
        Sector::Scientific as usize,
    );
    let sci_weights = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let moved_sci = grid
        .transfer_along_axis(
            CohortAxis::EmploymentStatus,
            EmploymentStatus::Unemployed as usize,
            EmploymentStatus::Employed as usize,
            300,
            Some((CohortAxis::Sector, &sci_weights)),
        )
        .unwrap();
    assert_eq!(moved_sci, 300);
    grid.validate_invariants().unwrap();
    let sci_after = grid.pair_cell(
        CohortAxis::EmploymentStatus,
        EmploymentStatus::Employed as usize,
        CohortAxis::Sector,
        Sector::Scientific as usize,
    );
    assert!(sci_after > sci_before);

    // Invalid arguments fail fast with explicit SimError.
    assert!(matches!(
        grid.transfer_along_axis(CohortAxis::EmploymentStatus, 9, 0, 10, None),
        Err(SimError::InvalidCohortAxis(_))
    ));
    assert!(matches!(
        grid.transfer_along_axis(
            CohortAxis::Sector,
            0,
            1,
            10,
            Some((CohortAxis::Sector, &sci_weights))
        ),
        Err(SimError::InvalidCohortAxis(_))
    ));
    assert!(matches!(
        grid.transfer_along_axis(
            CohortAxis::EmploymentStatus,
            0,
            1,
            10,
            Some((CohortAxis::AgeBracket, &[-1.0, 1.0, 1.0, 1.0, 1.0]))
        ),
        Err(SimError::NegativeOrNonFiniteValue(_))
    ));
}

#[test]
fn remove_and_add_grains_exact_down_to_pop_one_and_zero() {
    let age_w = [0.05, 0.05, 0.10, 0.30, 0.50];
    let health_w = [0.55, 0.25, 0.10, 0.06, 0.04];

    for start_pop in [1u64, 2, 3, 7, 25, 137] {
        let mut grid =
            CohortGrid::seed_from_marginals_product(start_pop, &balanced_marginals()).unwrap();
        let mut expected = start_pop;
        while expected > 1 {
            let removed = grid.remove_grains_exact(1, &age_w, &health_w).unwrap();
            assert_eq!(removed, 1);
            expected -= 1;
            assert_eq!(grid.total_headcount(), expected);
            grid.validate_invariants().unwrap();
        }
        assert_eq!(grid.total_headcount(), 1);
        grid.validate_invariants().unwrap();

        // Removing the last grain leaves a clean zero grid.
        let removed_last = grid.remove_grains_exact(5, &age_w, &health_w).unwrap();
        assert_eq!(removed_last, 1);
        assert_eq!(grid.total_headcount(), 0);
        grid.validate_invariants().unwrap();
    }

    // Zero births is a clean no-op; positive births preserve exact 0-drift invariants.
    let mut grid = CohortGrid::seed_from_marginals_product(10, &balanced_marginals()).unwrap();
    let before = grid.clone();
    grid.add_grains_exact(0, &balanced_marginals()).unwrap();
    assert_eq!(grid, before);

    grid.add_grains_exact(37, &balanced_marginals()).unwrap();
    assert_eq!(grid.total_headcount(), 47);
    grid.validate_invariants().unwrap();
}

#[test]
fn derived_readouts_unemployment_mean_score_and_gini() {
    let mut equal_m = balanced_marginals();
    equal_m[CohortAxis::Wealth.index()] = &[0.0, 0.0, 1.0, 0.0, 0.0];
    equal_m[CohortAxis::EmploymentStatus.index()] = &[0.10, 0.60, 0.30];
    equal_m[CohortAxis::Education.index()] = &[0.0, 0.0, 0.0, 0.0, 1.0];
    let equal_grid = CohortGrid::seed_from_marginals_product(10_000, &equal_m).unwrap();

    let expected_unemp = 1_000.0 / 7_000.0;
    assert!((equal_grid.derived_unemployment_rate() - expected_unemp).abs() < 1.0e-9);
    assert!((equal_grid.derived_mean_axis_score(CohortAxis::Education) - 1.0).abs() < 1.0e-6);
    assert!(equal_grid.derived_gini_inequality() < 1.0e-6);

    let mut polarized_m = balanced_marginals();
    polarized_m[CohortAxis::Wealth.index()] = &[0.75, 0.0, 0.0, 0.0, 0.25];
    let polarized_grid = CohortGrid::seed_from_marginals_product(10_000, &polarized_m).unwrap();
    assert!(polarized_grid.derived_gini_inequality() > 0.50);
}

#[test]
fn labor_allocation_staffing_cache_and_hiring_layoff() {
    let mut world = World::new();
    world.insert_resource(SocietySolverConfig {
        presets: test_presets(),
        ..Default::default()
    });

    let org = OrganisationId(1);
    let mut high_unemp_m = balanced_marginals();
    high_unemp_m[CohortAxis::EmploymentStatus.index()] = &[0.20, 0.50, 0.30];
    let cohort = CohortGrid::seed_from_marginals_product(20_000, &high_unemp_m).unwrap();
    let node_id = spawn_surface_node(
        &mut world,
        0,
        SurfaceDomain::Lithic,
        Some(org),
        cohort,
        (1.0, 1.0),
        [2_000_000.0; 5],
    );
    // Ocean and empty nodes must be skipped cleanly.
    spawn_surface_node(
        &mut world,
        1,
        SurfaceDomain::Hydrospheric,
        None,
        CohortGrid::boxed_zero(),
        (1.0, 1.0),
        [0.0; 5],
    );
    spawn_surface_node(
        &mut world,
        2,
        SurfaceDomain::Lithic,
        Some(org),
        CohortGrid::boxed_zero(),
        (1.0, 1.0),
        [0.0; 5],
    );

    // 2 Manufacturer stacks demand 8,000 Operatives + 4,000 Technicians in Industrial (exceeds supply).
    spawn_stack(
        &mut world,
        10,
        node_id,
        (ClassAArchetype::Manufacturer, AssetPresetId(801)),
        org,
        2,
        1.0,
    );

    let s1 = step_daily_society(&mut world).unwrap();
    assert_eq!(s1.active_nodes, 1);
    assert_eq!(s1.nation_rollup_count, 1);
    let cache = world.resource::<StackStaffingCache>();
    let ratio = cache.by_stack[&AssetStackId(10)];
    assert!(ratio > 0.0 && ratio < 1.0, "expected partial staffing, got {ratio}");

    // Running 20 daily steps hires down unemployment from ~28.6% toward target (< 0.25).
    let mut last = s1;
    for _ in 0..20 {
        last = step_daily_society(&mut world).unwrap();
    }
    assert!(last.unemployment_rate < 0.20, "unemployment stayed too high: {}", last.unemployment_rate);
    assert_eq!(*world.resource::<SocietyStepSummary>(), last);
}

#[test]
fn monthly_demographics_drivers_work_with_zero_drift() {
    let mut world = World::new();
    world.insert_resource(SocietySolverConfig {
        presets: test_presets(),
        ..Default::default()
    });
    let org = OrganisationId(1);
    let cohort = CohortGrid::seed_from_marginals_product(100_000, &balanced_marginals()).unwrap();
    let edu_before = cohort.derived_mean_axis_score(CohortAxis::Education);
    let wealth_before = cohort.derived_mean_axis_score(CohortAxis::Wealth);
    let health_before = cohort.derived_mean_axis_score(CohortAxis::Health);

    // High cash surplus in buckets 0..3 drives upward wealth mobility.
    let surplus_cash = [
        15_000.0 * 3_000.0,
        30_000.0 * 8_000.0,
        35_000.0 * 25_000.0,
        15_000.0 * 80_000.0,
        5_000.0 * 100_000.0,
    ];
    let node_id = spawn_surface_node(
        &mut world,
        0,
        SurfaceDomain::Lithic,
        Some(org),
        cohort,
        (1.0, 1.0),
        surplus_cash,
    );
    spawn_stack(&mut world, 1, node_id, (ClassAArchetype::School, AssetPresetId(1501)), org, 2, 1.0);
    spawn_stack(&mut world, 2, node_id, (ClassAArchetype::ResearchLab, AssetPresetId(2001)), org, 2, 1.0);
    spawn_stack(&mut world, 3, node_id, (ClassAArchetype::Hospital, AssetPresetId(1401)), org, 2, 1.0);

    for _ in 0..12 {
        let s = step_monthly_demographics(&mut world).unwrap();
        assert!(s.births_this_step > 0);
        assert!(s.deaths_this_step > 0);
    }

    let mut q = world.query::<&NodeSociety>();
    let soc = q.iter(&world).next().unwrap();
    soc.cohort.validate_invariants().unwrap();
    assert!(soc.cohort.derived_mean_axis_score(CohortAxis::Education) > edu_before);
    assert!(soc.cohort.derived_mean_axis_score(CohortAxis::Wealth) > wealth_before);
    assert!(soc.cohort.derived_mean_axis_score(CohortAxis::Health) > health_before);
}

#[test]
fn five_year_soak_zero_drift_and_exact_nation_org_rollups() {
    let mut world = World::new();
    world.insert_resource(SocietySolverConfig {
        presets: test_presets(),
        ..Default::default()
    });

    let org_a = OrganisationId(10);
    let org_b = OrganisationId(20);
    let n0 = spawn_surface_node(
        &mut world,
        0,
        SurfaceDomain::Lithic,
        Some(org_a),
        CohortGrid::seed_from_marginals_product(450_000, &balanced_marginals()).unwrap(),
        (0.98, 0.95),
        [45_000_000.0, 270_000_000.0, 900_000_000.0, 1_300_000_000.0, 1_000_000_000.0],
    );
    let n1 = spawn_surface_node(
        &mut world,
        1,
        SurfaceDomain::Lithic,
        Some(org_a),
        CohortGrid::seed_from_marginals_product(15_000, &balanced_marginals()).unwrap(),
        (0.96, 0.92),
        [1_500_000.0, 9_000_000.0, 30_000_000.0, 45_000_000.0, 35_000_000.0],
    );
    let _n2_low_pop = spawn_surface_node(
        &mut world,
        2,
        SurfaceDomain::Lithic,
        Some(org_b),
        CohortGrid::seed_from_marginals_product(12, &balanced_marginals()).unwrap(),
        (0.95, 0.90),
        [0.0; 5],
    );
    let _n3_ocean = spawn_surface_node(
        &mut world,
        3,
        SurfaceDomain::Hydrospheric,
        None,
        CohortGrid::boxed_zero(),
        (1.0, 1.0),
        [0.0; 5],
    );

    spawn_stack(&mut world, 1, n0, (ClassAArchetype::Manufacturer, AssetPresetId(801)), org_a, 8, 1.0);
    spawn_stack(&mut world, 2, n0, (ClassAArchetype::School, AssetPresetId(1501)), org_a, 2, 1.0);
    spawn_stack(&mut world, 3, n0, (ClassAArchetype::ResearchLab, AssetPresetId(2001)), org_a, 1, 1.0);
    spawn_stack(&mut world, 4, n0, (ClassAArchetype::Hospital, AssetPresetId(1401)), org_a, 2, 1.0);
    spawn_stack(&mut world, 5, n1, (ClassAArchetype::Manufacturer, AssetPresetId(801)), org_a, 1, 0.9);

    let initial_pop = 450_000 + 15_000 + 12;
    let mut final_summary = SocietyStepSummary::default();
    for day in 0..1_825u64 {
        let s = step_daily_society(&mut world).unwrap();
        assert_eq!(s.day, day);
        assert!(
            s.unemployment_rate < 0.25,
            "day {day} unemployment exceeded 0.25: {}",
            s.unemployment_rate
        );
        final_summary = s;
    }

    // Verify 5-year net population drift is cleanly inside <= 5%.
    let pop_drift = ((final_summary.total_population as f64) - (initial_pop as f64)).abs()
        / (initial_pop as f64);
    assert!(
        pop_drift <= 0.05,
        "5-year pop drift {pop_drift:.4} exceeded 0.05"
    );
    assert!(final_summary.total_population > initial_pop);

    // Verify exact 0-drift on every node and exact additive match on NationOrgRollups.
    let mut expected_a = CohortGrid::boxed_zero();
    let mut expected_b = CohortGrid::boxed_zero();
    {
        let mut q = world.query::<&NodeSociety>();
        for soc in q.iter(&world) {
            soc.cohort.validate_invariants().unwrap();
            match soc.sovereign_org_id {
                Some(id) if id == org_a => expected_a.add_assign_exact(&soc.cohort),
                Some(id) if id == org_b => expected_b.add_assign_exact(&soc.cohort),
                _ => {}
            }
        }
    }

    let rollup_count = rebuild_nation_org_rollups(&mut world).unwrap();
    assert_eq!(rollup_count, 2);
    let rollups = world.resource::<NationOrgRollups>();
    assert_eq!(
        &rollups.by_org[&org_a].cells[..COHORT_ACTIVE_CELLS],
        &expected_a.cells[..COHORT_ACTIVE_CELLS]
    );
    assert_eq!(
        &rollups.by_org[&org_b].cells[..COHORT_ACTIVE_CELLS],
        &expected_b.cells[..COHORT_ACTIVE_CELLS]
    );
}

#[test]
fn society_solver_spawn_order_determinism() {
    fn build_world(reverse: bool) -> World {
        let mut world = World::new();
        world.insert_resource(SocietySolverConfig {
            presets: test_presets(),
            ..Default::default()
        });
        let org = OrganisationId(7);
        let nodes = [(0u32, 60_000u64), (1u32, 25_000u64)];
        if reverse {
            for &(idx, pop) in nodes.iter().rev() {
                let c = CohortGrid::seed_from_marginals_product(pop, &balanced_marginals()).unwrap();
                spawn_surface_node(&mut world, idx, SurfaceDomain::Lithic, Some(org), c, (0.97, 0.94), [0.0; 5]);
            }
            spawn_stack(&mut world, 20, SurfaceNodeId { body_id: BODY_EARTH, node_index: 1 }, (ClassAArchetype::School, AssetPresetId(1501)), org, 1, 1.0);
            spawn_stack(&mut world, 10, SurfaceNodeId { body_id: BODY_EARTH, node_index: 0 }, (ClassAArchetype::Manufacturer, AssetPresetId(801)), org, 3, 1.0);
        } else {
            for &(idx, pop) in &nodes {
                let c = CohortGrid::seed_from_marginals_product(pop, &balanced_marginals()).unwrap();
                spawn_surface_node(&mut world, idx, SurfaceDomain::Lithic, Some(org), c, (0.97, 0.94), [0.0; 5]);
            }
            spawn_stack(&mut world, 10, SurfaceNodeId { body_id: BODY_EARTH, node_index: 0 }, (ClassAArchetype::Manufacturer, AssetPresetId(801)), org, 3, 1.0);
            spawn_stack(&mut world, 20, SurfaceNodeId { body_id: BODY_EARTH, node_index: 1 }, (ClassAArchetype::School, AssetPresetId(1501)), org, 1, 1.0);
        }
        world
    }

    let mut w1 = build_world(false);
    let mut w2 = build_world(true);

    for _ in 0..60 {
        let s1 = step_daily_society(&mut w1).unwrap();
        let s2 = step_daily_society(&mut w2).unwrap();
        assert_eq!(s1, s2);
    }

    assert_eq!(compute_world_state_hash(&mut w1), compute_world_state_hash(&mut w2));
    assert_eq!(
        w1.resource::<StackStaffingCache>().by_stack,
        w2.resource::<StackStaffingCache>().by_stack
    );
    assert_eq!(
        w1.resource::<NationOrgRollups>().by_org,
        w2.resource::<NationOrgRollups>().by_org
    );
}

#[test]
fn remove_grains_exact_handles_sparse_block_diagonal_down_to_one() {
    // Subpopulation A: young (Age=0), high health (Health=4), Agrarian.
    let mut m_a = balanced_marginals();
    m_a[CohortAxis::AgeBracket.index()] = &[1.0, 0.0, 0.0, 0.0, 0.0];
    m_a[CohortAxis::Health.index()] = &[0.0, 0.0, 0.0, 0.0, 1.0];
    m_a[CohortAxis::Sector.index()] = &[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];

    // Subpopulation B: senior (Age=4), poor health (Health=0), Industrial.
    let mut m_b = balanced_marginals();
    m_b[CohortAxis::AgeBracket.index()] = &[0.0, 0.0, 0.0, 0.0, 1.0];
    m_b[CohortAxis::Health.index()] = &[1.0, 0.0, 0.0, 0.0, 0.0];
    m_b[CohortAxis::Sector.index()] = &[0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0];

    let mut grid = CohortGrid::seed_from_marginals_product(11, &m_a).unwrap();
    let grid_b = CohortGrid::seed_from_marginals_product(11, &m_b).unwrap();
    grid.add_assign_exact(&grid_b);
    grid.validate_invariants().unwrap();

    // Conflicting weights: prefer Age=0 (all Health=4) AND Health=0 (all Age=4).
    let conflict_age = [1.0, 0.0, 0.0, 0.0, 0.0];
    let conflict_health = [1.0, 0.0, 0.0, 0.0, 0.0];

    while grid.total_headcount() > 1 {
        let removed = grid
            .remove_grains_exact(1, &conflict_age, &conflict_health)
            .unwrap();
        assert_eq!(removed, 1);
        grid.validate_invariants().unwrap();
    }
    assert_eq!(grid.total_headcount(), 1);
    grid.validate_invariants().unwrap();
}

#[test]
fn layoff_unrest_shock_and_young_adult_sector_mobility() {
    let mut world = World::new();
    world.insert_resource(SocietySolverConfig {
        presets: test_presets(),
        ..Default::default()
    });
    let org = OrganisationId(3);

    // Start near full employment (2% unemp), heavy Agrarian, light Industrial.
    let mut m = balanced_marginals();
    m[CohortAxis::EmploymentStatus.index()] = &[0.02, 0.68, 0.30];
    m[CohortAxis::Sector.index()] = &[0.60, 0.05, 0.05, 0.05, 0.10, 0.05, 0.05, 0.05];
    let cohort = CohortGrid::seed_from_marginals_product(40_000, &m).unwrap();
    let ind_before = cohort.marginal(CohortAxis::Sector)[Sector::Industrial.index()];
    let node_id = spawn_surface_node(
        &mut world,
        0,
        SurfaceDomain::Lithic,
        Some(org),
        cohort,
        (0.40, 0.50),
        [0.0; 5],
    );
    // Demand heavy Industrial labor while node suffers low life-support fulfillment.
    spawn_stack(
        &mut world,
        1,
        node_id,
        (ClassAArchetype::Manufacturer, AssetPresetId(801)),
        org,
        4,
        1.0,
    );

    let s0 = step_daily_society(&mut world).unwrap();
    let mut last = s0.clone();
    for _ in 0..29 {
        last = step_daily_society(&mut world).unwrap();
        assert!(last.unemployment_rate < 0.25);
    }

    // Low fulfillment & insufficient formal coverage cause gentle layoffs and rising unrest.
    assert!(last.unemployment_rate > s0.unemployment_rate);
    assert!(last.mean_unrest > s0.mean_unrest);

    // Monthly step triggered on day 29 shifts young adults from surplus Agrarian -> Industrial.
    let mut q = world.query::<&NodeSociety>();
    let soc = q.iter(&world).next().unwrap();
    soc.cohort.validate_invariants().unwrap();
    let ind_after = soc.cohort.marginal(CohortAxis::Sector)[Sector::Industrial.index()];
    assert!(
        ind_after > ind_before,
        "expected Industrial sector growth via young-adult mobility ({ind_before} -> {ind_after})"
    );
}
