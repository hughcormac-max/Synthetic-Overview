//! Hermetic Slice 2 daily economy, stockpile mass conservation, `TrialStage` toggle,
//! deposit depletion, refinery residual, pro-rata contention, hybrid local + 1-hop
//! construction, `HeavyYard` durable outputs, dual potentials, zero double-truth
//! `NodeInfrastructure`, and spawn-order determinism invariant tests.

use bevy_ecs::prelude::World;
use glam::Vec3;
use sim_core::{
    ActorId, AdminStatus, AssetOutput, AssetPresetId, AssetStack, AssetStackId, AssetStackKey,
    AstroNodeId, ClassAArchetype, ClassCFleetKind, CohortGrid, CommsLayer, CommodityId,
    CommodityTier, ConstructionQueue, ConstructionQueueItem, DepositState, DurableCapKind,
    EconomyPresetSpec, EconomyRecipeInput, EconomySolverConfig, EconomyStepSummary, FleetPoolId,
    HouseholdCashPools, NodeDeposits, NodeEconomy, NodeEnvironment, NodeInfrastructure,
    NodeSociety, NodeSpatial, OrganisationId, PowerPriority, PowerSourceKind, ResourceCategory,
    ScalarFleetPool, ServiceKind, StockpileGrid, SurfaceDomain, SurfaceNodeId, TrialStage,
    UtilityPresetSpec, UtilitySolverConfig, compute_world_state_hash,
    recompute_node_infrastructure, refresh_node_potentials, step_daily_economy,
    step_hourly_utilities,
};
use smallvec::{SmallVec, smallvec};

const EARTH_ID: AstroNodeId = AstroNodeId(3);
const ORG_A: OrganisationId = OrganisationId(1);
const ORG_B: OrganisationId = OrganisationId(2);

fn cid(category: ResourceCategory, tier: CommodityTier) -> CommodityId {
    CommodityId::new(category, tier)
}

fn preset(
    id: u16,
    archetype: ClassAArchetype,
    output: AssetOutput,
    output_rate: f64,
    inputs: &[EconomyRecipeInput],
) -> EconomyPresetSpec {
    EconomyPresetSpec {
        preset_id: AssetPresetId(id),
        archetype,
        output,
        output_rate,
        inputs: SmallVec::from_slice(inputs),
        ocean_adjacency_bonus: 0.0,
        build_cap_cost: 10.0,
        is_network_gateway: false,
        has_civil_kyc_registry: false,
        has_kyc_banking: false,
    }
}

fn inp(category: ResourceCategory, tier: CommodityTier, rate_kt_day: f64) -> EconomyRecipeInput {
    EconomyRecipeInput {
        commodity: cid(category, tier),
        rate_kt_day,
    }
}

fn set_cell(
    grid: &mut StockpileGrid,
    category: ResourceCategory,
    tier: CommodityTier,
    current_kt: f64,
    max_cap_kt: f64,
    target_buffer_kt: f64,
    incoming_in_transit_kt: f64,
) {
    let cell = grid.get_mut(cid(category, tier));
    cell.current_kt = current_kt;
    cell.max_cap_kt = max_cap_kt;
    cell.target_buffer_kt = target_buffer_kt;
    cell.incoming_in_transit_kt = incoming_in_transit_kt;
}

#[allow(clippy::too_many_arguments)]
fn spawn_node(
    world: &mut World,
    node_index: u32,
    substrate: SurfaceDomain,
    neighbors: &[u32],
    fertility: f32,
    deposits: NodeDeposits,
    stockpiles: Box<StockpileGrid>,
    pop: u64,
) {
    let nbr_vec: SmallVec<[(SurfaceNodeId, f32); 8]> = neighbors
        .iter()
        .map(|&n| (SurfaceNodeId { body_id: EARTH_ID, node_index: n }, 120.0))
        .collect();
    let cohort = if pop > 0 {
        let w3 = [1.0; 3];
        let w5 = [1.0; 5];
        let w8 = [1.0; 8];
        let slices: [&[f64]; 10] = [&w3, &w8, &w5, &w5, &w5, &w5, &w5, &w5, &w5, &w3];
        CohortGrid::seed_from_marginals_product(pop, &slices).expect("cohort")
    } else {
        CohortGrid::boxed_zero()
    };
    world.spawn((
        NodeSpatial {
            id: SurfaceNodeId { body_id: EARTH_ID, node_index },
            unit_pos: Vec3::X,
            lat_deg: 0.0,
            lon_deg: 0.0,
            area_km2: 15_000.0,
            neighbors: nbr_vec,
        },
        NodeEnvironment {
            substrate,
            elevation_m: if substrate == SurfaceDomain::Hydrospheric { -1000.0 } else { 100.0 },
            ruggedness: 0.1,
            geo_rgb: [120, 140, 110],
            land_fraction: if substrate == SurfaceDomain::Hydrospheric { 0.0 } else { 1.0 },
            subsurface_shelter: 0.0,
            local_insolation_factor: 1.0,
            local_thermal_offset_k: 0.0,
            local_radiation_shielding: 1.0,
            geothermal_kinetic_potential: 0.3,
            wind_capacity_factor: 0.4,
            hydro_potential: 0.4,
            biosphere_fertility: fertility,
        },
        deposits,
        NodeInfrastructure::default(),
        NodeEconomy {
            stockpiles,
            assets: Vec::new(),
            local_logistics_throughput: 100.0,
            local_grp: 0.0,
            life_support_fulfillment: 1.0,
            consumer_fulfillment: 1.0,
            household_cash: HouseholdCashPools { by_wealth_bucket: [0.0; 5] },
        },
        NodeSociety {
            sovereign_org_id: Some(ORG_A),
            admin_status: AdminStatus::Core,
            primary_culture: None,
            culture_origins: SmallVec::new(),
            cohort,
            local_inequality: 0.3,
            local_cohesion: 0.7,
            local_unrest: 0.1,
            political_clout: 1.0,
        },
    ));
}

#[allow(clippy::too_many_arguments)]
fn spawn_stack(
    world: &mut World,
    id: u32,
    node_index: u32,
    archetype: ClassAArchetype,
    preset_id: u16,
    owner: OrganisationId,
    count: u32,
    health: f32,
) {
    world.spawn(AssetStack {
        id: AssetStackId(id),
        key: AssetStackKey {
            node_id: SurfaceNodeId { body_id: EARTH_ID, node_index },
            archetype,
            preset_id: AssetPresetId(preset_id),
            owner_org_id: owner,
            comms_layer: CommsLayer::PublicWeb,
        },
        count,
        avg_condition_health: health,
        utilization: 1.0,
        power_fulfillment: 1.0,
        compute_fulfillment: 1.0,
        stored_energy_gwh: 0.0,
        equipment_stock: 0.0,
        equity_shares: smallvec![(ActorId::Organisation(owner), 1.0)],
        is_network_gateway: false,
        has_civil_kyc_registry: false,
        has_kyc_banking: false,
    });
}

fn total_stockpile_mass(world: &mut World) -> [[f64; 4]; 13] {
    let mut totals = [[0.0_f64; 4]; 13];
    let mut q = world.query::<&NodeEconomy>();
    for econ in q.iter(world) {
        for (dst_row, src_row) in totals.iter_mut().zip(&econ.stockpiles.cells) {
            for (dst, cell) in dst_row.iter_mut().zip(src_row) {
                *dst += cell.current_kt;
            }
        }
    }
    totals
}

fn assert_mass_conserved(
    before: &[[f64; 4]; 13],
    after: &[[f64; 4]; 13],
    summary: &EconomyStepSummary,
) {
    let mut sum_before = 0.0;
    let mut sum_after = 0.0;
    for cat in 0..13 {
        for tier in 0..4 {
            let delta = after[cat][tier] - before[cat][tier];
            let expected =
                summary.produced_by_commodity_kt[cat][tier] - summary.consumed_by_commodity_kt[cat][tier];
            let err = (delta - expected).abs();
            assert!(
                err <= 1.0e-12,
                "mass residual exceeded for ({cat},{tier}): delta={delta}, expected={expected}, err={err}"
            );
            sum_before += before[cat][tier];
            sum_after += after[cat][tier];
        }
    }
    let total_err = ((sum_after - sum_before) - (summary.total_produced_kt - summary.total_consumed_kt)).abs();
    assert!(total_err <= 1.0e-12, "total mass residual={total_err}");
}

#[test]
fn mass_conservation_headroom_cap_and_zero_overflow() {
    let mut world = World::new();
    let mut cfg = EconomySolverConfig {
        daily_wear_rate: 0.0,
        ..EconomySolverConfig::default()
    };
    cfg.presets.insert(
        AssetPresetId(506),
        preset(506, ClassAArchetype::Extractor, AssetOutput::Stockpile(cid(ResourceCategory::Ore, CommodityTier::T2)), 20.0, &[]),
    );
    cfg.presets.insert(
        AssetPresetId(704),
        preset(
            704,
            ClassAArchetype::Processor,
            AssetOutput::Stockpile(cid(ResourceCategory::Metal, CommodityTier::T1)),
            10.0,
            &[inp(ResourceCategory::Ore, CommodityTier::T2, 6.0)],
        ),
    );
    world.insert_resource(cfg);

    let mut grid = StockpileGrid::boxed_default();
    // Ore T2 has only 5.0 kt headroom because incoming_in_transit_kt = 15.0!
    set_cell(&mut grid, ResourceCategory::Ore, CommodityTier::T2, 80.0, 100.0, 50.0, 15.0);
    // Metal T1 has 4.0 kt headroom.
    set_cell(&mut grid, ResourceCategory::Metal, CommodityTier::T1, 96.0, 100.0, 50.0, 0.0);

    let mut deps = NodeDeposits::default();
    deps.ores[1] = DepositState {
        proven_reserve_kt: 10_000.0,
        undiscovered_reserve_kt: 0.0,
        richness_grade: 1.0,
    };

    spawn_node(&mut world, 0, SurfaceDomain::Lithic, &[], 0.5, deps, grid, 500_000);
    // Empty ocean node must be skipped from active_nodes.
    spawn_node(&mut world, 1, SurfaceDomain::Hydrospheric, &[0], 0.0, NodeDeposits::default(), StockpileGrid::boxed_default(), 0);
    spawn_stack(&mut world, 1, 0, ClassAArchetype::Extractor, 506, ORG_A, 1, 1.0);
    spawn_stack(&mut world, 2, 0, ClassAArchetype::Processor, 704, ORG_A, 1, 1.0);

    for _ in 0..5 {
        let before = total_stockpile_mass(&mut world);
        let summary = step_daily_economy(&mut world).expect("daily step");
        let after = total_stockpile_mass(&mut world);
        assert_mass_conserved(&before, &after, &summary);
        assert_eq!(summary.active_nodes, 1, "empty Hydrospheric node should be skipped");
    }

    let mut q = world.query::<(&NodeSpatial, &NodeEconomy)>();
    for (sp, econ) in q.iter(&world) {
        econ.stockpiles.validate_invariants().expect("valid invariants");
        if sp.id.node_index == 0 {
            let ore2 = econ.stockpiles.get(cid(ResourceCategory::Ore, CommodityTier::T2));
            let metal1 = econ.stockpiles.get(cid(ResourceCategory::Metal, CommodityTier::T1));
            assert!(ore2.current_kt <= ore2.max_cap_kt + 1.0e-12);
            assert!(metal1.current_kt <= metal1.max_cap_kt + 1.0e-12);
        }
    }
}

#[test]
fn trial1a_skips_t4_and_trial1b_runs_nuclear_chain_without_burning_powerplant_fuel() {
    let run_stage = |stage: TrialStage| {
        let mut world = World::new();
        let mut cfg = EconomySolverConfig {
            stage,
            daily_wear_rate: 0.0,
            ..EconomySolverConfig::default()
        };
        cfg.presets.insert(
            AssetPresetId(509),
            preset(509, ClassAArchetype::Extractor, AssetOutput::Stockpile(cid(ResourceCategory::Ore, CommodityTier::T4)), 2.0, &[]),
        );
        cfg.presets.insert(
            AssetPresetId(717),
            preset(
                717,
                ClassAArchetype::Processor,
                AssetOutput::Stockpile(cid(ResourceCategory::Fuel, CommodityTier::T4)),
                0.5,
                &[inp(ResourceCategory::Ore, CommodityTier::T4, 1.0)],
            ),
        );
        cfg.presets.insert(
            AssetPresetId(108),
            preset(
                108,
                ClassAArchetype::PowerPlant,
                AssetOutput::PowerGw,
                1.5,
                &[inp(ResourceCategory::Fuel, CommodityTier::T4, 0.05)],
            ),
        );
        world.insert_resource(cfg);
        world.insert_resource(ConstructionQueue {
            items: vec![ConstructionQueueItem {
                target_node: SurfaceNodeId { body_id: EARTH_ID, node_index: 0 },
                archetype: ClassAArchetype::Processor,
                preset_id: AssetPresetId(717),
                owner_org_id: ORG_A,
                progress_build_cap: 0.0,
                required_build_cap: 0.04,
            }],
        });

        let mut grid = StockpileGrid::boxed_default();
        set_cell(&mut grid, ResourceCategory::Ore, CommodityTier::T4, 10.0, 100.0, 50.0, 0.0);
        set_cell(&mut grid, ResourceCategory::Fuel, CommodityTier::T4, 5.0, 100.0, 50.0, 0.0);
        let mut deps = NodeDeposits::default();
        deps.ores[3] = DepositState {
            proven_reserve_kt: 100.0,
            undiscovered_reserve_kt: 0.0,
            richness_grade: 1.0,
        };
        spawn_node(&mut world, 0, SurfaceDomain::Lithic, &[], 0.5, deps, grid, 100_000);
        spawn_stack(&mut world, 1, 0, ClassAArchetype::Extractor, 509, ORG_A, 1, 1.0);
        spawn_stack(&mut world, 2, 0, ClassAArchetype::Processor, 717, ORG_A, 1, 1.0);
        spawn_stack(&mut world, 3, 0, ClassAArchetype::PowerPlant, 108, ORG_A, 1, 1.0);

        let before = total_stockpile_mass(&mut world);
        let summary = step_daily_economy(&mut world).expect("step");
        let after = total_stockpile_mass(&mut world);
        assert_mass_conserved(&before, &after, &summary);
        let remaining_queue = world.resource::<ConstructionQueue>().items.len();
        (summary, remaining_queue)
    };

    let (s1a, q1a) = run_stage(TrialStage::Trial1a);
    assert!(s1a.total_produced_kt.abs() < 1.0e-12);
    assert!(s1a.total_consumed_kt.abs() < 1.0e-12);
    assert_eq!(q1a, 1, "T4 queue item must be skipped in Trial1a");

    let (s1b, q1b) = run_stage(TrialStage::Trial1b);
    assert!((s1b.produced_by_commodity_kt[ResourceCategory::Ore.index()][3] - 2.0).abs() < 1e-12);
    assert!((s1b.produced_by_commodity_kt[ResourceCategory::Fuel.index()][3] - 0.5).abs() < 1e-12);
    assert!(
        (s1b.consumed_by_commodity_kt[ResourceCategory::Fuel.index()][3]).abs() < 1e-12,
        "PowerPlant fuel must NOT be burned by economy_solver"
    );
    assert_eq!(q1b, 0, "T4 queue item should complete in Trial1b");
}

#[test]
fn coal_depletion_refinery_residual_water_non_depleting_and_coastal_fertility_bonuses() {
    let mut world = World::new();
    let mut cfg = EconomySolverConfig {
        daily_wear_rate: 0.0,
        ..EconomySolverConfig::default()
    };
    cfg.presets.insert(
        AssetPresetId(504),
        preset(504, ClassAArchetype::Extractor, AssetOutput::Stockpile(cid(ResourceCategory::Fuel, CommodityTier::T1)), 25.0, &[]),
    );
    let mut water = preset(501, ClassAArchetype::Extractor, AssetOutput::Stockpile(cid(ResourceCategory::Volatiles, CommodityTier::T1)), 20.0, &[]);
    water.ocean_adjacency_bonus = 0.10;
    cfg.presets.insert(AssetPresetId(501), water);

    let mut fishery = preset(604, ClassAArchetype::AgriProducer, AssetOutput::Stockpile(cid(ResourceCategory::Livestock, CommodityTier::T1)), 10.0, &[]);
    fishery.ocean_adjacency_bonus = 0.30;
    cfg.presets.insert(AssetPresetId(604), fishery);

    cfg.presets.insert(
        AssetPresetId(707),
        preset(
            707,
            ClassAArchetype::Processor,
            AssetOutput::Stockpile(cid(ResourceCategory::Fuel, CommodityTier::T2)),
            12.0,
            &[
                inp(ResourceCategory::Volatiles, CommodityTier::T3, 14.0),
                inp(ResourceCategory::Volatiles, CommodityTier::T1, 1.0),
            ],
        ),
    );
    world.insert_resource(cfg);

    let mut grid = StockpileGrid::boxed_default();
    set_cell(&mut grid, ResourceCategory::Fuel, CommodityTier::T1, 0.0, 200.0, 50.0, 0.0);
    set_cell(&mut grid, ResourceCategory::Fuel, CommodityTier::T2, 0.0, 200.0, 50.0, 0.0);
    set_cell(&mut grid, ResourceCategory::Volatiles, CommodityTier::T1, 10.0, 200.0, 50.0, 0.0);
    set_cell(&mut grid, ResourceCategory::Volatiles, CommodityTier::T3, 50.0, 200.0, 50.0, 0.0);
    set_cell(&mut grid, ResourceCategory::Livestock, CommodityTier::T1, 0.0, 200.0, 50.0, 0.0);

    // Only 10.0 kt coal left -> must cap CoalMine output at 10.0 kt and deplete coal to 0.0.
    let deps = NodeDeposits {
        coal: DepositState {
            proven_reserve_kt: 10.0,
            undiscovered_reserve_kt: 0.0,
            richness_grade: 1.0,
        },
        ..NodeDeposits::default()
    };
    // Volatiles[0] reserve is 0.0 -> ext_water_air_utility must still run (non-depleting)!
    spawn_node(&mut world, 0, SurfaceDomain::Lithic, &[1], 0.6, deps, grid, 100_000);
    spawn_node(&mut world, 1, SurfaceDomain::Hydrospheric, &[0], 0.0, NodeDeposits::default(), StockpileGrid::boxed_default(), 0);

    spawn_stack(&mut world, 1, 0, ClassAArchetype::Extractor, 504, ORG_A, 1, 1.0);
    spawn_stack(&mut world, 2, 0, ClassAArchetype::Extractor, 501, ORG_A, 1, 1.0);
    spawn_stack(&mut world, 3, 0, ClassAArchetype::AgriProducer, 604, ORG_A, 1, 1.0);
    spawn_stack(&mut world, 4, 0, ClassAArchetype::Processor, 707, ORG_A, 1, 1.0);

    let before = total_stockpile_mass(&mut world);
    let summary = step_daily_economy(&mut world).expect("step");
    let after = total_stockpile_mass(&mut world);
    assert_mass_conserved(&before, &after, &summary);

    // CoalMine produced 10.0 kt + Refinery 707 residual produced 0.15 * 12.0 = 1.8 kt => 11.8 kt Fuel T1.
    let fuel1 = summary.produced_by_commodity_kt[ResourceCategory::Fuel.index()][0];
    assert!((fuel1 - 11.8).abs() < 1.0e-12, "expected 11.8 kt Fuel T1, got {fuel1}");

    // Water utility got +10% coastal bonus => 22.0 kt Volatiles T1 despite 0 reserve.
    let vol1 = summary.produced_by_commodity_kt[ResourceCategory::Volatiles.index()][0];
    assert!((vol1 - 22.0).abs() < 1.0e-12, "expected 22.0 kt Volatiles T1, got {vol1}");

    // Fishery: fertility 0.6_f32 => (0.5 + 0.5*0.6) = 0.8; coastal bonus => 1.3 => ~10.4 kt.
    let liv1 = summary.produced_by_commodity_kt[ResourceCategory::Livestock.index()][0];
    let expected_liv1 = 10.0 * (0.5 + 0.5 * f64::from(0.6_f32)) * 1.3;
    assert!(
        (liv1 - expected_liv1).abs() < 1.0e-12,
        "expected {expected_liv1} kt Livestock T1, got {liv1}"
    );

    let mut q = world.query::<(&NodeSpatial, &NodeDeposits)>();
    for (sp, d) in q.iter(&world) {
        if sp.id.node_index == 0 {
            assert!(d.coal.proven_reserve_kt.abs() < 1.0e-12, "coal reserve must be fully depleted");
        }
    }
}

#[test]
fn pro_rata_contention_hybrid_construction_repair_queue_and_wear_floor() {
    let mut world = World::new();
    let mut cfg = EconomySolverConfig {
        t1_self_build_floor_per_day: 0.05,
        daily_wear_rate: 0.001,
        ..EconomySolverConfig::default()
    };
    cfg.presets.insert(
        AssetPresetId(801),
        preset(
            801,
            ClassAArchetype::Manufacturer,
            AssetOutput::Stockpile(cid(ResourceCategory::Components, CommodityTier::T1)),
            10.0,
            &[inp(ResourceCategory::Metal, CommodityTier::T1, 10.0)],
        ),
    );
    cfg.presets.insert(
        AssetPresetId(1001),
        preset(1001, ClassAArchetype::Construction, AssetOutput::BuildCapacity, 5.0, &[]),
    );
    world.insert_resource(cfg);
    world.insert_resource(ConstructionQueue {
        items: vec![
            // Completes into brand-new stack on node 1 via 1-hop BuildCapacity from node 0.
            ConstructionQueueItem {
                target_node: SurfaceNodeId { body_id: EARTH_ID, node_index: 1 },
                archetype: ClassAArchetype::Manufacturer,
                preset_id: AssetPresetId(801),
                owner_org_id: ORG_B,
                progress_build_cap: 0.0,
                required_build_cap: 2.0,
            },
            // Increments existing stack #1 on node 0 (count 1 -> 2).
            ConstructionQueueItem {
                target_node: SurfaceNodeId { body_id: EARTH_ID, node_index: 0 },
                archetype: ClassAArchetype::Manufacturer,
                preset_id: AssetPresetId(801),
                owner_org_id: ORG_A,
                progress_build_cap: 0.0,
                required_build_cap: 1.0,
            },
        ],
    });

    // Node 0: Construction hub + two competing Manufacturers sharing 10.0 kt Metal T1 (want 20.0 kt total => 0.5 each).
    let mut g0 = StockpileGrid::boxed_default();
    set_cell(&mut g0, ResourceCategory::Metal, CommodityTier::T1, 10.0, 100.0, 50.0, 0.0);
    set_cell(&mut g0, ResourceCategory::Components, CommodityTier::T1, 0.0, 100.0, 50.0, 0.0);
    spawn_node(&mut world, 0, SurfaceDomain::Lithic, &[1], 0.5, NodeDeposits::default(), g0, 100_000);

    // Node 1 (1-hop neighbor): has a worn stack (health = 0.80, build_cap_cost = 10.0 => needs 2.0 build_cap to heal to 1.0).
    let mut g1 = StockpileGrid::boxed_default();
    set_cell(&mut g1, ResourceCategory::Metal, CommodityTier::T1, 50.0, 100.0, 50.0, 0.0);
    set_cell(&mut g1, ResourceCategory::Components, CommodityTier::T1, 0.0, 100.0, 50.0, 0.0);
    spawn_node(&mut world, 1, SurfaceDomain::Lithic, &[0], 0.5, NodeDeposits::default(), g1, 100_000);

    spawn_stack(&mut world, 1, 0, ClassAArchetype::Manufacturer, 801, ORG_A, 1, 1.0);
    spawn_stack(&mut world, 2, 0, ClassAArchetype::Manufacturer, 801, ORG_B, 1, 1.0);
    spawn_stack(&mut world, 3, 0, ClassAArchetype::Construction, 1001, ORG_A, 1, 1.0);
    spawn_stack(&mut world, 4, 1, ClassAArchetype::Manufacturer, 801, ORG_A, 1, 0.80);

    let before = total_stockpile_mass(&mut world);
    let summary = step_daily_economy(&mut world).expect("step");
    let after = total_stockpile_mass(&mut world);
    assert_mass_conserved(&before, &after, &summary);

    // Node 0 competing stacks both get exact 0.5 pro-rata utilization.
    let mut q = world.query::<&AssetStack>();
    let mut stack_count = 0;
    for s in q.iter(&world) {
        stack_count += 1;
        if s.id == AssetStackId(1) {
            assert_eq!(s.count, 2, "matching ConstructionQueueItem should increment existing stack count");
        }
        if s.id == AssetStackId(1) || s.id == AssetStackId(2) {
            assert!((s.utilization - 0.5).abs() < 1.0e-5, "expected 0.5 pro-rata util, got {}", s.utilization);
        }
        if s.id == AssetStackId(4) {
            assert!(s.avg_condition_health >= 0.999, "1-hop repair should heal worn stack to 1.0, got {}", s.avg_condition_health);
        }
    }
    assert_eq!(stack_count, 5, "completed ConstructionQueueItem should spawn new AssetStack");
    assert!(world.resource::<ConstructionQueue>().items.is_empty());

    // Now test wear floor on an un-repaired Cryospheric stack.
    let mut wear_world = World::new();
    let mut wear_cfg = EconomySolverConfig {
        daily_wear_rate: 0.5,
        t1_self_build_floor_per_day: 0.0,
        ..EconomySolverConfig::default()
    };
    wear_cfg.presets.insert(
        AssetPresetId(501),
        preset(501, ClassAArchetype::Extractor, AssetOutput::Stockpile(cid(ResourceCategory::Volatiles, CommodityTier::T1)), 1.0, &[]),
    );
    wear_world.insert_resource(wear_cfg);
    let mut wg = StockpileGrid::boxed_default();
    set_cell(&mut wg, ResourceCategory::Volatiles, CommodityTier::T1, 0.0, 100.0, 50.0, 0.0);
    spawn_node(&mut wear_world, 0, SurfaceDomain::Cryospheric, &[], 0.0, NodeDeposits::default(), wg, 0);
    spawn_stack(&mut wear_world, 1, 0, ClassAArchetype::Extractor, 501, ORG_A, 1, 0.25);
    for _ in 0..5 {
        step_daily_economy(&mut wear_world).expect("wear step");
    }
    let mut wq = wear_world.query::<&AssetStack>();
    let worn = wq.iter(&wear_world).next().expect("stack");
    assert!((worn.avg_condition_health - 0.15).abs() < 1.0e-5, "health must never fall below 0.15");
}

#[test]
fn heavy_yard_routes_to_fleet_pools_military_base_and_self_fallback() {
    let mut world = World::new();
    let mut cfg = EconomySolverConfig {
        daily_wear_rate: 0.0,
        ..EconomySolverConfig::default()
    };
    cfg.presets.insert(
        AssetPresetId(901),
        preset(901, ClassAArchetype::HeavyYard, AssetOutput::DurableCapacity(DurableCapKind::MerchantFleetCap), 4500.0, &[]),
    );
    cfg.presets.insert(
        AssetPresetId(902),
        preset(902, ClassAArchetype::HeavyYard, AssetOutput::DurableCapacity(DurableCapKind::AirFleetCap), 1200.0, &[]),
    );
    cfg.presets.insert(
        AssetPresetId(903),
        preset(903, ClassAArchetype::HeavyYard, AssetOutput::DurableCapacity(DurableCapKind::MilEquipmentGround), 25.0, &[]),
    );
    cfg.presets.insert(
        AssetPresetId(2101),
        preset(2101, ClassAArchetype::MilitaryBase, AssetOutput::Service(ServiceKind::ForceProjection), 1.0, &[]),
    );
    world.insert_resource(cfg);

    spawn_node(&mut world, 0, SurfaceDomain::Lithic, &[], 0.5, NodeDeposits::default(), StockpileGrid::boxed_default(), 0);
    spawn_node(&mut world, 1, SurfaceDomain::Lithic, &[], 0.5, NodeDeposits::default(), StockpileGrid::boxed_default(), 0);

    world.spawn(ScalarFleetPool {
        id: FleetPoolId(1),
        kind: ClassCFleetKind::MerchantFleetPool,
        owner_org_id: ORG_A,
        body_id: EARTH_ID,
        medium_component_id: 0,
        capacity_kt_km_day: 10_000.0,
        locked_by_stalled_kt_km_day: 0.0,
        equity_shares: smallvec![(ActorId::Organisation(ORG_A), 1.0)],
    });
    world.spawn(ScalarFleetPool {
        id: FleetPoolId(2),
        kind: ClassCFleetKind::AirCargoFleetPool,
        owner_org_id: ORG_A,
        body_id: EARTH_ID,
        medium_component_id: 0,
        capacity_kt_km_day: 5_000.0,
        locked_by_stalled_kt_km_day: 0.0,
        equity_shares: smallvec![(ActorId::Organisation(ORG_A), 1.0)],
    });

    // Node 0: shipyard + aircraft plant + defense plant + local MilitaryBase.
    spawn_stack(&mut world, 1, 0, ClassAArchetype::HeavyYard, 901, ORG_A, 1, 1.0);
    spawn_stack(&mut world, 2, 0, ClassAArchetype::HeavyYard, 902, ORG_A, 1, 1.0);
    spawn_stack(&mut world, 3, 0, ClassAArchetype::HeavyYard, 903, ORG_A, 1, 1.0);
    spawn_stack(&mut world, 4, 0, ClassAArchetype::MilitaryBase, 2101, ORG_A, 1, 1.0);
    // Node 1: defense plant with NO local MilitaryBase -> fallback to HeavyYard's own equipment_stock.
    spawn_stack(&mut world, 5, 1, ClassAArchetype::HeavyYard, 903, ORG_A, 1, 1.0);

    let summary = step_daily_economy(&mut world).expect("step");
    assert!((summary.total_durable_cap_emitted - (4500.0 + 1200.0 + 50.0)).abs() < 1.0e-9);

    let mut fq = world.query::<&ScalarFleetPool>();
    for pool in fq.iter(&world) {
        if pool.kind == ClassCFleetKind::MerchantFleetPool {
            assert!((pool.capacity_kt_km_day - 14_500.0).abs() < 1.0e-9);
        } else {
            assert!((pool.capacity_kt_km_day - 6_200.0).abs() < 1.0e-9);
        }
    }

    let mut sq = world.query::<&AssetStack>();
    for s in sq.iter(&world) {
        if s.id == AssetStackId(4) {
            assert!((s.equipment_stock - 25.0).abs() < 1.0e-9, "MilitaryBase should receive local equipment");
        } else if s.id == AssetStackId(3) {
            assert!(s.equipment_stock.abs() < 1.0e-9);
        } else if s.id == AssetStackId(5) {
            assert!((s.equipment_stock - 25.0).abs() < 1.0e-9, "HeavyYard without base should store equipment locally");
        }
    }
}

#[test]
fn dual_potentials_deadband_and_pipeline_divergence() {
    let mut world = World::new();
    let cfg = EconomySolverConfig::default();

    let mut grid = StockpileGrid::boxed_default();
    // Deficit cell with incoming cargo restoring target buffer: P_spot > P_base, P_pipeline == P_base!
    set_cell(&mut grid, ResourceCategory::Fuel, CommodityTier::T2, 10.0, 100.0, 50.0, 40.0);
    // Cell inside eps_deadband = 0.02 (fill = 0.49 vs target = 0.50 => diff = 0.01 <= 0.02): exact P_base.
    set_cell(&mut grid, ResourceCategory::Metal, CommodityTier::T1, 49.0, 100.0, 50.0, 0.0);
    // Surplus cell: P_min <= P_spot < P_base.
    set_cell(&mut grid, ResourceCategory::Food, CommodityTier::T1, 90.0, 100.0, 50.0, 0.0);

    spawn_node(&mut world, 0, SurfaceDomain::Lithic, &[], 0.5, NodeDeposits::default(), grid, 0);
    refresh_node_potentials(&mut world, &cfg).expect("refresh");

    let mut q = world.query::<&NodeEconomy>();
    let econ = q.iter(&world).next().expect("econ");

    let p_fuel2 = cfg.p_base[ResourceCategory::Fuel.index()][1];
    let c_fuel2 = econ.stockpiles.get(cid(ResourceCategory::Fuel, CommodityTier::T2));
    assert!(c_fuel2.potential_spot > p_fuel2, "deficit spot must exceed p_base");
    assert!(
        (c_fuel2.potential_pipeline - p_fuel2).abs() < 1.0e-9,
        "incoming cargo covering deficit must bring P_pipeline to p_base"
    );

    let p_metal1 = cfg.p_base[ResourceCategory::Metal.index()][0];
    let c_metal1 = econ.stockpiles.get(cid(ResourceCategory::Metal, CommodityTier::T1));
    assert!((c_metal1.potential_spot - p_metal1).abs() < 1.0e-9, "inside eps_deadband must equal p_base");

    let p_food1 = cfg.p_base[ResourceCategory::Food.index()][0];
    let c_food1 = econ.stockpiles.get(cid(ResourceCategory::Food, CommodityTier::T1));
    assert!(c_food1.potential_spot < p_food1 && c_food1.potential_spot >= p_food1 * cfg.p_min_ratio);
}

#[test]
fn derived_node_infrastructure_zero_double_truth_and_utility_preservation() {
    let mut world = World::new();
    let mut cfg = EconomySolverConfig::default();
    cfg.presets.insert(
        AssetPresetId(1301),
        preset(1301, ClassAArchetype::Housing, AssetOutput::Service(ServiceKind::Habitation), 250_000.0, &[]),
    );
    cfg.presets.insert(
        AssetPresetId(2101),
        preset(2101, ClassAArchetype::MilitaryBase, AssetOutput::Service(ServiceKind::ForceProjection), 1.0, &[]),
    );
    cfg.presets.insert(
        AssetPresetId(301),
        preset(301, ClassAArchetype::ComputeNode, AssetOutput::Compute, 100.0, &[]),
    );
    cfg.presets.insert(
        AssetPresetId(101),
        preset(101, ClassAArchetype::PowerPlant, AssetOutput::PowerGw, 1.0, &[]),
    );

    spawn_node(&mut world, 0, SurfaceDomain::Lithic, &[], 0.5, NodeDeposits::default(), StockpileGrid::boxed_default(), 200_000);
    // Corrupt NodeInfrastructure with stale values to verify zero double-truth overwrite.
    {
        let mut q = world.query::<&mut NodeInfrastructure>();
        let mut infra = q.iter_mut(&mut world).next().expect("infra");
        infra.habitation_capacity = 999_999_999;
        infra.ground_defense_rating = 42.0;
        infra.sensor_iot_coverage = 0.99;
    }

    recompute_node_infrastructure(&mut world, &cfg);
    {
        let mut q = world.query::<&NodeInfrastructure>();
        let infra = q.iter(&world).next().expect("infra");
        assert_eq!(infra.habitation_capacity, 0);
        assert!(infra.ground_defense_rating.abs() < 1.0e-6);
        assert!(infra.sensor_iot_coverage.abs() < 1.0e-6);
    }

    spawn_stack(&mut world, 1, 0, ClassAArchetype::Housing, 1301, ORG_A, 2, 1.0);
    spawn_stack(&mut world, 2, 0, ClassAArchetype::MilitaryBase, 2101, ORG_A, 1, 1.0);
    spawn_stack(&mut world, 3, 0, ClassAArchetype::ComputeNode, 301, ORG_A, 1, 1.0);
    spawn_stack(&mut world, 4, 0, ClassAArchetype::PowerPlant, 101, ORG_A, 1, 1.0);

    recompute_node_infrastructure(&mut world, &cfg);
    {
        let mut q = world.query::<&NodeInfrastructure>();
        let infra = q.iter(&world).next().expect("infra");
        assert_eq!(infra.habitation_capacity, 500_000);
        assert!(infra.enclosure_tier >= 1);
        assert!(infra.urbanization_density > 0.0);
        assert!(infra.ground_defense_rating >= 1.0);
        assert!(infra.orbital_defense_rating > 0.0);
        assert!(infra.sensor_iot_coverage > 0.0);
        assert!(infra.automation_penetration > 0.0);
    }

    // Run utility_solver and confirm step_daily_economy preserves live utility_solver power/compute values.
    let mut ucfg = UtilitySolverConfig::default();
    ucfg.presets.insert(
        AssetPresetId(101),
        UtilityPresetSpec {
            preset_id: AssetPresetId(101),
            archetype: ClassAArchetype::PowerPlant,
            output: AssetOutput::PowerGw,
            output_rate: 1.0,
            power_draw_gw: 0.0,
            power_priority: PowerPriority::P0LifeSupportBootstrap,
            applies_diurnal_curve: false,
            local_compute_gen: 1.0,
            local_compute_load: 1.0,
            exportable_compute: false,
            power_source: Some(PowerSourceKind::Geothermal),
            ocean_adjacency_bonus: 0.0,
            storage_round_trip_eta: 0.88,
        },
    );
    world.insert_resource(ucfg);
    world.insert_resource(cfg);
    step_hourly_utilities(&mut world).expect("utility step");
    let before_gen = world.query::<&NodeInfrastructure>().iter(&world).next().expect("i").power_gen_gw;
    step_daily_economy(&mut world).expect("econ step");
    let after_gen = world.query::<&NodeInfrastructure>().iter(&world).next().expect("i").power_gen_gw;
    assert!((before_gen - after_gen).abs() < 1.0e-6, "live utility_solver power_gen_gw must be preserved");
}

#[test]
fn life_support_fulfillment_and_spawn_order_determinism() {
    let run_world = |reverse_spawn: bool| {
        let mut world = World::new();
        let mut cfg = EconomySolverConfig::default();
        cfg.presets.insert(
            AssetPresetId(1301),
            preset(
                1301,
                ClassAArchetype::Housing,
                AssetOutput::Service(ServiceKind::Habitation),
                250_000.0,
                &[
                    inp(ResourceCategory::Food, CommodityTier::T1, 1.0),
                    inp(ResourceCategory::Volatiles, CommodityTier::T1, 2.0),
                ],
            ),
        );
        cfg.presets.insert(
            AssetPresetId(1401),
            preset(
                1401,
                ClassAArchetype::Hospital,
                AssetOutput::Service(ServiceKind::Healthcare),
                1.0,
                &[inp(ResourceCategory::Aid, CommodityTier::T1, 0.5)],
            ),
        );
        cfg.presets.insert(
            AssetPresetId(1801),
            preset(
                1801,
                ClassAArchetype::RetailHub,
                AssetOutput::Service(ServiceKind::Distribution),
                1.0,
                &[inp(ResourceCategory::Goods, CommodityTier::T1, 0.4)],
            ),
        );
        cfg.presets.insert(
            AssetPresetId(1501),
            preset(
                1501,
                ClassAArchetype::School,
                AssetOutput::Service(ServiceKind::BasicEducation),
                1.0,
                &[inp(ResourceCategory::Goods, CommodityTier::T1, 0.2)],
            ),
        );
        world.insert_resource(cfg);

        let mut fed = StockpileGrid::boxed_default();
        set_cell(&mut fed, ResourceCategory::Food, CommodityTier::T1, 50.0, 100.0, 50.0, 0.0);
        set_cell(&mut fed, ResourceCategory::Volatiles, CommodityTier::T1, 50.0, 100.0, 50.0, 0.0);
        set_cell(&mut fed, ResourceCategory::Aid, CommodityTier::T1, 50.0, 100.0, 50.0, 0.0);
        set_cell(&mut fed, ResourceCategory::Goods, CommodityTier::T1, 50.0, 100.0, 50.0, 0.0);

        let mut starved = StockpileGrid::boxed_default();
        set_cell(&mut starved, ResourceCategory::Food, CommodityTier::T1, 0.0, 100.0, 50.0, 0.0);
        set_cell(&mut starved, ResourceCategory::Volatiles, CommodityTier::T1, 0.0, 100.0, 50.0, 0.0);
        set_cell(&mut starved, ResourceCategory::Aid, CommodityTier::T1, 0.0, 100.0, 50.0, 0.0);
        set_cell(&mut starved, ResourceCategory::Goods, CommodityTier::T1, 0.0, 100.0, 50.0, 0.0);

        if reverse_spawn {
            spawn_node(&mut world, 1, SurfaceDomain::Lithic, &[0], 0.5, NodeDeposits::default(), starved, 250_000);
            spawn_node(&mut world, 0, SurfaceDomain::Lithic, &[1], 0.5, NodeDeposits::default(), fed, 250_000);
            spawn_stack(&mut world, 6, 1, ClassAArchetype::Hospital, 1401, ORG_A, 1, 1.0);
            spawn_stack(&mut world, 5, 1, ClassAArchetype::Housing, 1301, ORG_A, 1, 1.0);
            spawn_stack(&mut world, 4, 0, ClassAArchetype::School, 1501, ORG_A, 1, 1.0);
            spawn_stack(&mut world, 3, 0, ClassAArchetype::RetailHub, 1801, ORG_A, 1, 1.0);
            spawn_stack(&mut world, 2, 0, ClassAArchetype::Hospital, 1401, ORG_A, 1, 1.0);
            spawn_stack(&mut world, 1, 0, ClassAArchetype::Housing, 1301, ORG_A, 1, 1.0);
        } else {
            spawn_node(&mut world, 0, SurfaceDomain::Lithic, &[1], 0.5, NodeDeposits::default(), fed, 250_000);
            spawn_node(&mut world, 1, SurfaceDomain::Lithic, &[0], 0.5, NodeDeposits::default(), starved, 250_000);
            spawn_stack(&mut world, 1, 0, ClassAArchetype::Housing, 1301, ORG_A, 1, 1.0);
            spawn_stack(&mut world, 2, 0, ClassAArchetype::Hospital, 1401, ORG_A, 1, 1.0);
            spawn_stack(&mut world, 3, 0, ClassAArchetype::RetailHub, 1801, ORG_A, 1, 1.0);
            spawn_stack(&mut world, 4, 0, ClassAArchetype::School, 1501, ORG_A, 1, 1.0);
            spawn_stack(&mut world, 5, 1, ClassAArchetype::Housing, 1301, ORG_A, 1, 1.0);
            spawn_stack(&mut world, 6, 1, ClassAArchetype::Hospital, 1401, ORG_A, 1, 1.0);
        }

        let mut last = EconomyStepSummary::default();
        for _ in 0..5 {
            last = step_daily_economy(&mut world).expect("step");
        }
        let hash = compute_world_state_hash(&mut world);
        (last, hash)
    };

    let (s_fwd, h_fwd) = run_world(false);
    let (s_rev, h_rev) = run_world(true);
    assert_eq!(h_fwd, h_rev, "world state hash must be spawn-order deterministic");
    assert_eq!(s_fwd, s_rev, "EconomyStepSummary must be spawn-order deterministic");
    assert!(s_fwd.min_life_support_fulfillment < 0.30, "starved node must report low life support");
    assert!(s_fwd.mean_life_support_fulfillment > 0.50, "fed + starved average should be mid-range");
    assert!(s_fwd.median_price_ratio >= 0.35 && s_fwd.median_price_ratio <= 4.0);
}

#[test]
fn refinery_residual_respects_fuel_t1_headroom_and_conserves_mass() {
    let mut world = World::new();
    let mut cfg = EconomySolverConfig {
        daily_wear_rate: 0.0,
        ..EconomySolverConfig::default()
    };
    cfg.presets.insert(
        AssetPresetId(707),
        preset(
            707,
            ClassAArchetype::Processor,
            AssetOutput::Stockpile(cid(ResourceCategory::Fuel, CommodityTier::T2)),
            12.0,
            &[
                inp(ResourceCategory::Volatiles, CommodityTier::T3, 14.0),
                inp(ResourceCategory::Volatiles, CommodityTier::T1, 1.0),
            ],
        ),
    );
    world.insert_resource(cfg);

    let mut grid = StockpileGrid::boxed_default();
    // Fuel T1 has only 0.5 kt headroom (less than 0.15 * 12.0 = 1.8 kt).
    set_cell(&mut grid, ResourceCategory::Fuel, CommodityTier::T1, 99.5, 100.0, 50.0, 0.0);
    set_cell(&mut grid, ResourceCategory::Fuel, CommodityTier::T2, 10.0, 100.0, 50.0, 0.0);
    set_cell(&mut grid, ResourceCategory::Volatiles, CommodityTier::T3, 50.0, 100.0, 50.0, 0.0);
    set_cell(&mut grid, ResourceCategory::Volatiles, CommodityTier::T1, 50.0, 100.0, 50.0, 0.0);

    spawn_node(&mut world, 0, SurfaceDomain::Lithic, &[], 0.5, NodeDeposits::default(), grid, 0);
    spawn_stack(&mut world, 1, 0, ClassAArchetype::Processor, 707, ORG_A, 1, 1.0);

    let before = total_stockpile_mass(&mut world);
    let summary = step_daily_economy(&mut world).expect("step");
    let after = total_stockpile_mass(&mut world);
    assert_mass_conserved(&before, &after, &summary);

    let fuel1 = summary.produced_by_commodity_kt[ResourceCategory::Fuel.index()][0];
    let fuel2 = summary.produced_by_commodity_kt[ResourceCategory::Fuel.index()][1];
    assert!((fuel2 - 12.0).abs() < 1.0e-12, "primary Fuel T2 must not be throttled by Fuel T1 cap");
    assert!((fuel1 - 0.5).abs() < 1.0e-12, "residual Fuel T1 must cap at 0.5 kt headroom, got {fuel1}");
}
