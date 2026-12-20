//! Hermetic Slice 1 spherical Voronoi mesh, analytical solar/spin alignment,
//! conserved regional power grid, 3-layer compute isolation, and determinism tests.

use std::collections::{HashMap, VecDeque};
use std::f64::consts::PI;
use std::time::Instant;

use bevy_ecs::prelude::World;
use glam::{DQuat, DVec3, Vec3};
use sim_core::{
    AU_KM, AdminStatus, AssetOutput, AssetPresetId, AssetStack, AssetStackId, AssetStackKey,
    AstroNode, AstroNodeId, AstroPosition, BodyKind, BodyTier, ClassAArchetype, CohortGrid,
    CommsCorridorEdge, CommsLayer, CommodityId, CommodityTier, CorridorId, DiurnalCurveSpec,
    EARTH_RADIUS_KM, HOURLY_TICK_SEC, HouseholdCashPools, NodeDeposits, NodeEconomy,
    NodeEnvironment, NodeInfrastructure, NodeSociety, NodeSpatial, OrganisationId,
    PowerCorridorEdge, PowerPriority, PowerSourceKind, ResourceCategory, StockpileGrid,
    SurfaceDomain, SurfaceNodeId, TelemetryLens, UtilityNetworkGraph, UtilityPresetSpec,
    UtilitySolverConfig, UtilityStepTelemetry, body_orientation, build_node_spatial_neighbors,
    build_simulation_world, build_spherical_voronoi_neighbors, compute_eclipse_factor,
    compute_local_solar_hour, compute_solar_irradiance, compute_world_state_hash,
    generate_fibonacci_lattice, great_circle_distance_km, step_hourly_utilities,
};
use smallvec::SmallVec;

const EARTH_ID: AstroNodeId = AstroNodeId(3);
const SUN_ID: AstroNodeId = AstroNodeId(0);

fn preset(id: u16, archetype: ClassAArchetype, output: AssetOutput) -> UtilityPresetSpec {
    UtilityPresetSpec {
        preset_id: AssetPresetId(id),
        archetype,
        output,
        output_rate: 1.0,
        power_draw_gw: 0.0,
        power_priority: PowerPriority::P2UrbanCivic,
        applies_diurnal_curve: false,
        local_compute_gen: 0.0,
        local_compute_load: 0.0,
        exportable_compute: false,
        power_source: None,
        ocean_adjacency_bonus: 0.0,
        storage_round_trip_eta: 0.88,
    }
}

fn spawn_sun_and_earth(world: &mut World, axial_tilt_rad: f64, spin_angle_rad: f64) {
    world.spawn((
        AstroNode {
            id: SUN_ID,
            name: "Sun",
            kind: BodyKind::Star,
            tier: BodyTier::Star,
            parent_id: None,
            radius_km: 696_340.0,
            mass_kg: 1.9885e30,
            axial_tilt_rad: 0.0,
            rotation_period_sec: 2_192_832.0,
            node_count: 1,
            default_rgb: [255, 240, 200],
            orbit: None,
        },
        AstroPosition::default(),
    ));
    world.spawn((
        AstroNode {
            id: EARTH_ID,
            name: "Earth",
            kind: BodyKind::Planet,
            tier: BodyTier::Homeworld,
            parent_id: Some(SUN_ID),
            radius_km: EARTH_RADIUS_KM,
            mass_kg: 5.9722e24,
            axial_tilt_rad,
            rotation_period_sec: 86_400.0,
            node_count: 16,
            default_rgb: [90, 130, 170],
            orbit: None,
        },
        AstroPosition {
            // Earth at -X => Sun is in +X world direction from Earth.
            heliocentric_km: DVec3::new(-AU_KM, 0.0, 0.0),
            velocity_km_s: DVec3::ZERO,
            spin_angle_rad,
        },
    ));
}

fn spawn_surface_node(
    world: &mut World,
    node_index: u32,
    unit_pos: Vec3,
    sovereign: Option<OrganisationId>,
    stockpiles: Box<StockpileGrid>,
) {
    let p = unit_pos.normalize_or_zero();
    world.spawn((
        NodeSpatial {
            id: SurfaceNodeId { body_id: EARTH_ID, node_index },
            unit_pos: p,
            lat_deg: p.z.clamp(-1.0, 1.0).asin().to_degrees(),
            lon_deg: p.y.atan2(p.x).to_degrees(),
            area_km2: 15_000.0,
            neighbors: SmallVec::new(),
        },
        NodeEnvironment {
            substrate: SurfaceDomain::Lithic,
            elevation_m: 100.0,
            ruggedness: 0.1,
            geo_rgb: [120, 140, 110],
            land_fraction: 1.0,
            subsurface_shelter: 0.2,
            local_insolation_factor: 1.0,
            local_thermal_offset_k: 0.0,
            local_radiation_shielding: 1.0,
            geothermal_kinetic_potential: 0.5,
            wind_capacity_factor: 0.4,
            hydro_potential: 0.5,
            biosphere_fertility: 0.6,
        },
        NodeDeposits::default(),
        NodeInfrastructure::default(),
        NodeEconomy {
            stockpiles,
            assets: Vec::new(),
            local_logistics_throughput: 100.0,
            local_grp: 1.0e9,
            life_support_fulfillment: 1.0,
            consumer_fulfillment: 1.0,
            household_cash: HouseholdCashPools::default(),
        },
        NodeSociety {
            sovereign_org_id: sovereign,
            admin_status: AdminStatus::Core,
            primary_culture: None,
            culture_origins: SmallVec::new(),
            cohort: CohortGrid::boxed_zero(),
            local_inequality: 0.3,
            local_cohesion: 0.7,
            local_unrest: 0.05,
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
    layer: CommsLayer,
    count: u32,
    stored_energy_gwh: f64,
    is_gateway: bool,
) {
    world.spawn(AssetStack {
        id: AssetStackId(id),
        key: AssetStackKey {
            node_id: SurfaceNodeId { body_id: EARTH_ID, node_index },
            archetype,
            preset_id: AssetPresetId(preset_id),
            owner_org_id: owner,
            comms_layer: layer,
        },
        count,
        avg_condition_health: 1.0,
        utilization: 1.0,
        power_fulfillment: 1.0,
        compute_fulfillment: 1.0,
        stored_energy_gwh,
        equipment_stock: 0.0,
        equity_shares: SmallVec::new(),
        is_network_gateway: is_gateway,
        has_civil_kyc_registry: false,
        has_kyc_banking: false,
    });
}

fn check_graph_connected(adj: &[Vec<u32>]) -> bool {
    if adj.is_empty() {
        return true;
    }
    let mut visited = vec![false; adj.len()];
    let mut q = VecDeque::new();
    visited[0] = true;
    q.push_back(0usize);
    let mut seen = 1usize;
    while let Some(u) = q.pop_front() {
        for &v in &adj[u] {
            let vi = v as usize;
            if !visited[vi] {
                visited[vi] = true;
                seen += 1;
                q.push_back(vi);
            }
        }
    }
    seen == adj.len()
}

#[test]
fn voronoi_euler_symmetry_connectivity_inline_and_speed() {
    let lenses = [
        TelemetryLens::Geography,
        TelemetryLens::Potential,
        TelemetryLens::DarkNeutral,
    ];
    assert_eq!(lenses.len(), 3);

    for &n in &[1u32, 4, 7, 8, 50, 320, 32_000] {
        let lattice = generate_fibonacci_lattice(n);
        let t0 = Instant::now();
        let adj = build_spherical_voronoi_neighbors(&lattice);
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1_000.0;

        assert_eq!(adj.len(), n as usize);
        let mut edge_sum = 0usize;
        for (i, nbrs) in adj.iter().enumerate() {
            assert!(nbrs.windows(2).all(|w| w[0] < w[1]), "N={n} node {i} not strictly sorted");
            assert!(!nbrs.contains(&(i as u32)), "N={n} self-loop on {i}");
            assert!(nbrs.len() <= 8, "N={n} node {i} degree {} exceeds SmallVec inline 8", nbrs.len());
            for &j in nbrs {
                assert!(
                    adj[j as usize].binary_search(&(i as u32)).is_ok(),
                    "N={n} asymmetric edge ({i}, {j})"
                );
            }
            edge_sum += nbrs.len();
        }
        assert!(check_graph_connected(&adj), "N={n} graph disconnected");
        if n >= 4 {
            assert_eq!(edge_sum % 2, 0);
            let edges = edge_sum / 2;
            assert_eq!(edges, 3 * (n as usize) - 6, "N={n} Euler triangulation E=3V-6 failed");
        }

        if n == 320 || n == 4 {
            let spatial_nbrs = build_node_spatial_neighbors(EARTH_ID, EARTH_RADIUS_KM, &lattice);
            assert_eq!(spatial_nbrs.len(), n as usize);
            for (i, row) in spatial_nbrs.iter().enumerate() {
                assert!(!row.spilled(), "N={n} node {i} spilled out of SmallVec<[_; 8]>");
                for &(nid, dist_km) in row {
                    let expected = great_circle_distance_km(
                        lattice[i],
                        lattice[nid.node_index as usize],
                        EARTH_RADIUS_KM,
                    );
                    assert!((f64::from(dist_km) - expected).abs() < 1.0e-2);
                }
            }
        }

        #[cfg(not(debug_assertions))]
        if n == 32_000 {
            assert!(
                elapsed_ms < 30.0,
                "32k spherical Voronoi took {elapsed_ms:.2} ms (limit < 30 ms)"
            );
        }
        let _ = elapsed_ms;
    }
}

#[test]
fn analytical_solar_terminator_eclipse_and_diurnal_alignment() {
    let q = body_orientation(0.4, 1.2);
    assert_eq!(q, DQuat::from_rotation_x(0.4) * DQuat::from_rotation_z(1.2));

    let sun_dir = DVec3::X;
    let (i_noon, cz_noon) = compute_solar_irradiance(DVec3::X, sun_dir, 1.0, 1.0, 1.0, 1_361.0);
    assert!((cz_noon - 1.0).abs() < 1.0e-12);
    assert!((i_noon - 1_361.0).abs() < 1.0e-9);
    assert!((compute_local_solar_hour(DVec3::X, sun_dir) - 12.0).abs() < 1.0e-9);

    let (i_night, cz_night) = compute_solar_irradiance(DVec3::NEG_X, sun_dir, 1.0, 1.0, 1.0, 1_361.0);
    assert!(cz_night.abs() < 1.0e-12);
    assert!(i_night.abs() < 1.0e-12);
    assert!((compute_local_solar_hour(DVec3::NEG_X, sun_dir) - 0.0).abs() < 1.0e-9);

    assert!((compute_local_solar_hour(DVec3::Y, sun_dir) - 18.0).abs() < 1.0e-9);
    assert!((compute_local_solar_hour(DVec3::NEG_Y, sun_dir) - 6.0).abs() < 1.0e-9);

    // 1 hour prograde rotation advances local solar hour by +1.0 h.
    let one_hr_rad = 2.0 * PI / 24.0;
    let sun_after_1h = body_orientation(0.0, one_hr_rad).conjugate() * DVec3::X;
    assert!((compute_local_solar_hour(DVec3::X, sun_after_1h) - 13.0).abs() < 1.0e-9);

    // Total umbra eclipse behind Earth at Moon distance vs unobstructed.
    let sun_pos = DVec3::ZERO;
    let earth_pos = DVec3::new(AU_KM, 0.0, 0.0);
    let moon_umbra = DVec3::new(AU_KM + 384_400.0, 0.0, 0.0);
    let moon_clear = DVec3::new(AU_KM + 384_400.0, 20_000.0, 0.0);
    assert!(compute_eclipse_factor(moon_umbra, sun_pos, earth_pos, EARTH_RADIUS_KM).abs() < 1.0e-12);
    assert!((compute_eclipse_factor(moon_clear, sun_pos, earth_pos, EARTH_RADIUS_KM) - 1.0).abs() < 1.0e-12);

    // Diurnal demand peak at 19:00 (+105 deg E of subsolar) vs trough at 03:00 (-135 deg E).
    let mut world = build_simulation_world(Vec::new());
    spawn_sun_and_earth(&mut world, 0.0, 0.0);
    let mut urban = preset(1301, ClassAArchetype::Housing, AssetOutput::Service(sim_core::ServiceKind::Habitation));
    urban.power_draw_gw = 10.0;
    urban.applies_diurnal_curve = true;
    let mut geo_plant = preset(104, ClassAArchetype::PowerPlant, AssetOutput::PowerGw);
    geo_plant.output_rate = 100.0;
    geo_plant.power_source = Some(PowerSourceKind::Geothermal);
    let mut cfg = UtilitySolverConfig { diurnal_urban_curve: DiurnalCurveSpec::default(), ..Default::default() };
    cfg.presets.insert(urban.preset_id, urban);
    cfg.presets.insert(geo_plant.preset_id, geo_plant);
    world.insert_resource(cfg);

    let lon_19h = (105.0_f64).to_radians();
    let lon_03h = (-135.0_f64).to_radians();
    spawn_surface_node(&mut world, 0, Vec3::new(lon_19h.cos() as f32, lon_19h.sin() as f32, 0.0), None, StockpileGrid::boxed_default());
    spawn_surface_node(&mut world, 1, Vec3::new(lon_03h.cos() as f32, lon_03h.sin() as f32, 0.0), None, StockpileGrid::boxed_default());
    spawn_stack(&mut world, 0, 0, ClassAArchetype::Housing, 1301, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);
    spawn_stack(&mut world, 1, 0, ClassAArchetype::PowerPlant, 104, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);
    spawn_stack(&mut world, 2, 1, ClassAArchetype::Housing, 1301, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);
    spawn_stack(&mut world, 3, 1, ClassAArchetype::PowerPlant, 104, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);

    step_hourly_utilities(&mut world).expect("diurnal solve");
    let snaps = &world.resource::<UtilityStepTelemetry>().body_nodes[&EARTH_ID];
    assert!((snaps[0].power_load_gw - 12.5).abs() < 1.0e-3);
    assert!((snaps[1].power_load_gw - 7.5).abs() < 1.0e-3);
}

#[test]
fn fuel_burn_conservation_and_ambient_oxidizer_gate() {
    let cases = [
        (PowerSourceKind::Coal, CommodityId::new(ResourceCategory::Fuel, CommodityTier::T1), 2.3, 0usize, true),
        (PowerSourceKind::OilPeaker, CommodityId::new(ResourceCategory::Fuel, CommodityTier::T2), 4.8, 1usize, true),
        (PowerSourceKind::GasCcgt, CommodityId::new(ResourceCategory::Volatiles, CommodityTier::T2), 8.0, 2usize, true),
        (PowerSourceKind::NuclearFission, CommodityId::new(ResourceCategory::Fuel, CommodityTier::T4), 400_000.0, 3usize, false),
    ];

    for (source, cid, density, slot, requires_o2) in cases {
        let mut world = build_simulation_world(Vec::new());
        spawn_sun_and_earth(&mut world, 0.0, 0.0);
        let mut plant = preset(100, ClassAArchetype::PowerPlant, AssetOutput::PowerGw);
        plant.output_rate = 20.0;
        plant.power_source = Some(source);
        let mut load = preset(200, ClassAArchetype::Hospital, AssetOutput::Service(sim_core::ServiceKind::Healthcare));
        load.power_draw_gw = 10.0;
        load.power_priority = PowerPriority::P0LifeSupportBootstrap;
        let mut cfg = UtilitySolverConfig::default();
        cfg.presets.insert(plant.preset_id, plant);
        cfg.presets.insert(load.preset_id, load);
        world.insert_resource(cfg);

        let mut stock = StockpileGrid::boxed_default();
        stock.get_mut(cid).current_kt = 100.0;
        spawn_surface_node(&mut world, 0, Vec3::X, Some(OrganisationId(1)), stock);
        spawn_stack(&mut world, 0, 0, ClassAArchetype::PowerPlant, 100, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);
        spawn_stack(&mut world, 1, 0, ClassAArchetype::Hospital, 200, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);

        let summary = step_hourly_utilities(&mut world).expect("fuel solve");
        let expected_burn = 10.0 / density;
        assert!(summary.max_power_residual_gw <= 1.0e-9);
        assert!((summary.fuel_burned_kt_this_hour[slot] - expected_burn).abs() < 1.0e-12);
        let mut q = world.query::<&NodeEconomy>();
        let rem = q.single(&world).expect("single node").stockpiles.get(cid).current_kt;
        assert!((rem - (100.0 - expected_burn)).abs() < 1.0e-12);

        // Airless body blocks combustion fuels, permits NuclearFission.
        world.resource_mut::<UtilitySolverConfig>().has_ambient_oxidizer.insert(EARTH_ID, false);
        let airless = step_hourly_utilities(&mut world).expect("airless solve");
        if requires_o2 {
            assert!(airless.fuel_burned_kt_this_hour[slot].abs() < 1.0e-12);
            assert!(airless.p0_power_fulfillment.abs() < 1.0e-12);
        } else {
            assert!((airless.fuel_burned_kt_this_hour[slot] - expected_burn).abs() < 1.0e-12);
            assert!((airless.p0_power_fulfillment - 1.0).abs() < 1.0e-9);
        }
    }
}

#[test]
fn battery_round_trip_curtailment_and_busbar_conservation() {
    let mut world = build_simulation_world(Vec::new());
    spawn_sun_and_earth(&mut world, 0.0, 0.0);

    let mut solar = preset(101, ClassAArchetype::PowerPlant, AssetOutput::PowerGw);
    solar.output_rate = 20.0;
    solar.power_source = Some(PowerSourceKind::SolarPv);
    let mut batt = preset(201, ClassAArchetype::EnergyStorage, AssetOutput::StorageGwh);
    batt.output_rate = 10.0;
    batt.power_draw_gw = 5.0;
    batt.storage_round_trip_eta = 0.80;
    let mut load = preset(300, ClassAArchetype::Hospital, AssetOutput::Service(sim_core::ServiceKind::Healthcare));
    load.power_draw_gw = 6.0;
    load.power_priority = PowerPriority::P0LifeSupportBootstrap;

    let mut cfg = UtilitySolverConfig::default();
    cfg.presets.insert(solar.preset_id, solar);
    cfg.presets.insert(batt.preset_id, batt);
    cfg.presets.insert(load.preset_id, load);
    world.insert_resource(cfg);

    spawn_surface_node(&mut world, 0, Vec3::X, Some(OrganisationId(1)), StockpileGrid::boxed_default());
    spawn_stack(&mut world, 0, 0, ClassAArchetype::PowerPlant, 101, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);
    spawn_stack(&mut world, 1, 0, ClassAArchetype::EnergyStorage, 201, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);
    spawn_stack(&mut world, 2, 0, ClassAArchetype::Hospital, 300, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);

    // Daytime: solar produces 20 GW (clamped at 1000 W/m^2), load = 6 GW, battery charges 5 GW (stores 4.0 GWh), 9 GW curtailed.
    let day = step_hourly_utilities(&mut world).expect("day solve");
    assert!(day.max_power_residual_gw <= 1.0e-9);
    let grid_day = world.resource::<UtilityStepTelemetry>().grids[0];
    assert!((grid_day.gen_gw - 20.0).abs() < 1.0e-9);
    assert!((grid_day.load_gw - 6.0).abs() < 1.0e-9);
    assert!((grid_day.charge_gw - 5.0).abs() < 1.0e-9);
    assert!((grid_day.curtailed_gw - 9.0).abs() < 1.0e-9);
    assert!(grid_day.line_loss_gw.abs() < 1.0e-12);

    // Rotate 180 deg into night: solar = 0 GW, battery discharges 4.0 GWh, P0 sheds to 4/6.
    let mut q_astro = world.query::<(&AstroNode, &mut AstroPosition)>();
    for (a, mut pos) in q_astro.iter_mut(&mut world) {
        if a.id == EARTH_ID {
            pos.spin_angle_rad = PI;
        }
    }
    let night = step_hourly_utilities(&mut world).expect("night solve");
    assert!(night.max_power_residual_gw <= 1.0e-9);
    let grid_night = world.resource::<UtilityStepTelemetry>().grids[0];
    assert!(grid_night.gen_gw.abs() < 1.0e-12);
    assert!((grid_night.discharge_gw - 4.0).abs() < 1.0e-9);
    assert!((grid_night.load_gw - 4.0).abs() < 1.0e-9);
    assert!((night.p0_power_fulfillment - (4.0 / 6.0)).abs() < 1.0e-9);
}

#[test]
fn island_microgrid_isolation_and_p0_p3_load_shedding() {
    let mut world = build_simulation_world(Vec::new());
    spawn_sun_and_earth(&mut world, 0.0, 0.0);

    let mut geo = preset(104, ClassAArchetype::PowerPlant, AssetOutput::PowerGw);
    geo.output_rate = 100.0; // geo_pot=0.5 => 50 GW per unit
    geo.power_source = Some(PowerSourceKind::Geothermal);
    let mut p0 = preset(1, ClassAArchetype::Hospital, AssetOutput::Service(sim_core::ServiceKind::Healthcare));
    p0.power_draw_gw = 10.0;
    p0.power_priority = PowerPriority::P0LifeSupportBootstrap;
    let mut p1 = preset(2, ClassAArchetype::CommsHub, AssetOutput::Service(sim_core::ServiceKind::CommsRouting));
    p1.power_draw_gw = 10.0;
    p1.power_priority = PowerPriority::P1DefenseCommsCoreCompute;
    let mut p2 = preset(3, ClassAArchetype::Housing, AssetOutput::Service(sim_core::ServiceKind::Habitation));
    p2.power_draw_gw = 10.0;
    p2.power_priority = PowerPriority::P2UrbanCivic;
    let mut p3 = preset(4, ClassAArchetype::Manufacturer, AssetOutput::Stockpile(CommodityId::new(ResourceCategory::Goods, CommodityTier::T1)));
    p3.power_draw_gw = 10.0;
    p3.power_priority = PowerPriority::P3IndustryBulkCompute;

    let mut cfg = UtilitySolverConfig::default();
    for p in [geo, p0, p1, p2, p3] {
        cfg.presets.insert(p.preset_id, p);
    }
    world.insert_resource(cfg);
    // Mainland connects node 0 <-> node 1 (1000 km -> 3.5% line loss); node 2 is an isolated island.
    world.insert_resource(UtilityNetworkGraph {
        power_corridors: vec![PowerCorridorEdge {
            id: CorridorId(0),
            node_a: SurfaceNodeId { body_id: EARTH_ID, node_index: 0 },
            node_b: SurfaceNodeId { body_id: EARTH_ID, node_index: 1 },
            distance_km: 1_000.0,
            capacity_gw: 200.0,
            operational: true,
        }],
        comms_corridors: Vec::new(),
    });

    spawn_surface_node(&mut world, 0, Vec3::X, Some(OrganisationId(1)), StockpileGrid::boxed_default());
    spawn_surface_node(&mut world, 1, Vec3::Y, Some(OrganisationId(1)), StockpileGrid::boxed_default());
    spawn_surface_node(&mut world, 2, Vec3::Z, Some(OrganisationId(1)), StockpileGrid::boxed_default());

    // Mainland: 100 GW gen on node 0, 10 GW P0 on node 1 => fully served with > 0 line loss.
    spawn_stack(&mut world, 0, 0, ClassAArchetype::PowerPlant, 104, OrganisationId(1), CommsLayer::PublicWeb, 2, 0.0, false);
    spawn_stack(&mut world, 1, 1, ClassAArchetype::Hospital, 1, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);

    // Island (node 2): 25 GW gen (0.5 * 50) serving 10 P0 + 10 P1 + 10 P2 + 10 P3 => P0=1, P1=1, P2=0.5, P3=0.
    let mut small_geo = geo;
    small_geo.preset_id = AssetPresetId(105);
    small_geo.output_rate = 50.0;
    world.resource_mut::<UtilitySolverConfig>().presets.insert(small_geo.preset_id, small_geo);
    spawn_stack(&mut world, 2, 2, ClassAArchetype::PowerPlant, 105, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);
    spawn_stack(&mut world, 3, 2, ClassAArchetype::Hospital, 1, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);
    spawn_stack(&mut world, 4, 2, ClassAArchetype::CommsHub, 2, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);
    spawn_stack(&mut world, 5, 2, ClassAArchetype::Housing, 3, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);
    spawn_stack(&mut world, 6, 2, ClassAArchetype::Manufacturer, 4, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);

    let summary = step_hourly_utilities(&mut world).expect("island + shedding");
    assert_eq!(summary.grid_count, 2);
    assert!(summary.max_power_residual_gw <= 1.0e-9);
    let grids = &world.resource::<UtilityStepTelemetry>().grids;
    assert!(grids[0].line_loss_gw > 0.0, "mainland 1000km grid must incur line loss");
    assert!(grids[1].line_loss_gw.abs() < 1.0e-12, "isolated island microgrid must have 0.0 line loss");

    let mut by_id = HashMap::new();
    let mut q = world.query::<&AssetStack>();
    for s in q.iter(&world) {
        by_id.insert(s.id.0, s.power_fulfillment);
    }
    assert!((by_id[&3] - 1.0).abs() < 1.0e-6);
    assert!((by_id[&4] - 1.0).abs() < 1.0e-6);
    assert!((by_id[&5] - 0.5).abs() < 1.0e-6);
    assert!((by_id[&6] - 0.0).abs() < 1.0e-6);
}

#[test]
fn compute_air_gap_isolation_and_private_gateway_failover() {
    let mut world = build_simulation_world(Vec::new());
    spawn_sun_and_earth(&mut world, 0.0, 0.0);

    let mut dc = preset(301, ClassAArchetype::ComputeNode, AssetOutput::Compute);
    dc.local_compute_gen = 100.0;
    dc.local_compute_load = 0.0;
    dc.exportable_compute = true;
    dc.power_draw_gw = 1.0;
    let mut client = preset(302, ClassAArchetype::MilitaryBase, AssetOutput::Service(sim_core::ServiceKind::ForceProjection));
    client.local_compute_gen = 0.0;
    client.local_compute_load = 50.0;
    client.power_draw_gw = 0.0;
    let mut gw = preset(401, ClassAArchetype::CommsHub, AssetOutput::Service(sim_core::ServiceKind::CommsRouting));
    gw.power_draw_gw = 0.0;
    let mut geo = preset(104, ClassAArchetype::PowerPlant, AssetOutput::PowerGw);
    geo.output_rate = 100.0;
    geo.power_source = Some(PowerSourceKind::Geothermal);

    let mut cfg = UtilitySolverConfig::default();
    for p in [dc, client, gw, geo] {
        cfg.presets.insert(p.preset_id, p);
    }
    world.insert_resource(cfg);

    spawn_surface_node(&mut world, 0, Vec3::X, Some(OrganisationId(1)), StockpileGrid::boxed_default());
    // Power + PublicWeb DC + AirGapped(8) DC on node 0, but AirGapped(7) client + PrivateOrg(1) client (no gateway!).
    spawn_stack(&mut world, 0, 0, ClassAArchetype::PowerPlant, 104, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);
    spawn_stack(&mut world, 1, 0, ClassAArchetype::ComputeNode, 301, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);
    spawn_stack(&mut world, 2, 0, ClassAArchetype::ComputeNode, 301, OrganisationId(1), CommsLayer::AirGapped(8), 1, 0.0, false);
    spawn_stack(&mut world, 3, 0, ClassAArchetype::MilitaryBase, 302, OrganisationId(1), CommsLayer::AirGapped(7), 1, 0.0, false);
    spawn_stack(&mut world, 4, 0, ClassAArchetype::MilitaryBase, 302, OrganisationId(1), CommsLayer::PrivateOrg(OrganisationId(1)), 1, 0.0, false);

    let s1 = step_hourly_utilities(&mut world).expect("isolated pass");
    assert_eq!(s1.compute.air_gap_violations, 0);
    assert!(s1.compute.overuse() <= 1.0e-9);
    let mut q = world.query::<&AssetStack>();
    let mut cf: HashMap<u32, f32> = q.iter(&world).map(|s| (s.id.0, s.compute_fulfillment)).collect();
    assert!(cf[&3].abs() < 1.0e-6, "AirGapped(7) must not touch PublicWeb or AirGapped(8)");
    assert!(cf[&4].abs() < 1.0e-6, "PrivateOrg(1) must not fail over without operational gateway");

    // Add operational gateway on node 0: PrivateOrg(1) fails over to PublicWeb, AirGapped(7) STILL isolated!
    spawn_stack(&mut world, 5, 0, ClassAArchetype::CommsHub, 401, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, true);
    let s2 = step_hourly_utilities(&mut world).expect("gateway failover pass");
    assert_eq!(s2.compute.air_gap_violations, 0);
    cf = q.iter(&world).map(|s| (s.id.0, s.compute_fulfillment)).collect();
    assert!(cf[&3].abs() < 1.0e-6, "AirGapped(7) must remain isolated even when gateway exists");
    assert!((cf[&4] - 1.0).abs() < 1.0e-6, "PrivateOrg(1) should fail over via gateway");
}

#[test]
fn splinternet_firewall_and_provider_directed_failover() {
    let mut world = build_simulation_world(Vec::new());
    spawn_sun_and_earth(&mut world, 0.0, 0.0);

    let mut dc = preset(301, ClassAArchetype::ComputeNode, AssetOutput::Compute);
    dc.local_compute_gen = 40.0;
    dc.exportable_compute = true;
    dc.power_draw_gw = 1.0;
    let mut client = preset(302, ClassAArchetype::Manufacturer, AssetOutput::Stockpile(CommodityId::new(ResourceCategory::Goods, CommodityTier::T1)));
    client.local_compute_load = 60.0;
    let mut geo = preset(104, ClassAArchetype::PowerPlant, AssetOutput::PowerGw);
    geo.output_rate = 100.0;
    geo.power_source = Some(PowerSourceKind::Geothermal);

    let mut cfg = UtilitySolverConfig::default();
    cfg.presets.insert(dc.preset_id, dc);
    cfg.presets.insert(client.preset_id, client);
    cfg.presets.insert(geo.preset_id, geo);
    // Org(1) contracts Org(2) as primary provider; Org(3) is spot-only.
    cfg.provider_contracts.insert(OrganisationId(1), OrganisationId(2));
    world.insert_resource(cfg);
    world.insert_resource(UtilityNetworkGraph {
        power_corridors: Vec::new(),
        comms_corridors: vec![
            CommsCorridorEdge {
                id: CorridorId(0),
                node_a: SurfaceNodeId { body_id: EARTH_ID, node_index: 0 },
                node_b: SurfaceNodeId { body_id: EARTH_ID, node_index: 1 },
                distance_km: 500.0,
                capacity_compute: 500.0,
                layer: CommsLayer::PublicWeb,
                operational: true,
            },
            CommsCorridorEdge {
                id: CorridorId(1),
                node_a: SurfaceNodeId { body_id: EARTH_ID, node_index: 0 },
                node_b: SurfaceNodeId { body_id: EARTH_ID, node_index: 2 },
                distance_km: 500.0,
                capacity_compute: 500.0,
                layer: CommsLayer::PublicWeb,
                operational: true,
            },
        ],
    });

    // Node 0 (Org 1): client needs 60; Node 1 (Org 2): provider DC has 40; Node 2 (Org 3): spot DC has 40.
    spawn_surface_node(&mut world, 0, Vec3::X, Some(OrganisationId(1)), StockpileGrid::boxed_default());
    spawn_surface_node(&mut world, 1, Vec3::Y, Some(OrganisationId(2)), StockpileGrid::boxed_default());
    spawn_surface_node(&mut world, 2, Vec3::Z, Some(OrganisationId(3)), StockpileGrid::boxed_default());
    for n in 0..3 {
        spawn_stack(&mut world, 10 + n, n, ClassAArchetype::PowerPlant, 104, OrganisationId(n + 1), CommsLayer::PublicWeb, 1, 0.0, false);
    }
    spawn_stack(&mut world, 1, 0, ClassAArchetype::Manufacturer, 302, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);
    spawn_stack(&mut world, 2, 1, ClassAArchetype::ComputeNode, 301, OrganisationId(2), CommsLayer::PublicWeb, 1, 0.0, false);
    spawn_stack(&mut world, 3, 2, ClassAArchetype::ComputeNode, 301, OrganisationId(3), CommsLayer::PublicWeb, 1, 0.0, false);

    // Open internet: Org(2) contracted provider saturates to 1.0 (40 used), Org(3) spot serves remaining 20 (0.5 util).
    step_hourly_utilities(&mut world).expect("provider failover");
    let mut q = world.query::<&AssetStack>();
    let utils: HashMap<u32, f32> = q.iter(&world).map(|s| (s.id.0, s.utilization)).collect();
    assert!((utils[&2] - 1.0).abs() < 1.0e-5, "contracted provider must be drawn first");
    assert!((utils[&3] - 0.5).abs() < 1.0e-5, "spot provider should serve residual 20/40");

    // Enable Splinternet firewall on Org(1): cross-border PublicWeb corridors cut => client gets 0!
    world.resource_mut::<UtilitySolverConfig>().public_web_firewalls.insert(OrganisationId(1));
    step_hourly_utilities(&mut world).expect("splinternet firewall");
    let cf: HashMap<u32, f32> = q.iter(&world).map(|s| (s.id.0, s.compute_fulfillment)).collect();
    assert!(cf[&1].abs() < 1.0e-6, "Splinternet firewall must sever cross-border PublicWeb compute");
}

#[test]
fn bit_exact_determinism_and_soak_hash_sensitivity() {
    fn build_world(reverse_spawn: bool) -> World {
        let mut world = build_simulation_world(Vec::new());
        spawn_sun_and_earth(&mut world, 0.409, 0.3);
        let mut solar = preset(101, ClassAArchetype::PowerPlant, AssetOutput::PowerGw);
        solar.output_rate = 10.0;
        solar.power_source = Some(PowerSourceKind::SolarPv);
        let mut coal = preset(105, ClassAArchetype::PowerPlant, AssetOutput::PowerGw);
        coal.output_rate = 20.0;
        coal.power_source = Some(PowerSourceKind::Coal);
        let mut dc = preset(301, ClassAArchetype::ComputeNode, AssetOutput::Compute);
        dc.local_compute_gen = 50.0;
        dc.local_compute_load = 5.0;
        dc.exportable_compute = true;
        dc.power_draw_gw = 4.0;
        let mut urban = preset(1301, ClassAArchetype::Housing, AssetOutput::Service(sim_core::ServiceKind::Habitation));
        urban.power_draw_gw = 8.0;
        urban.applies_diurnal_curve = true;
        urban.local_compute_load = 20.0;

        let mut cfg = UtilitySolverConfig::default();
        for p in [solar, coal, dc, urban] {
            cfg.presets.insert(p.preset_id, p);
        }
        world.insert_resource(cfg);
        world.insert_resource(UtilityNetworkGraph {
            power_corridors: vec![PowerCorridorEdge {
                id: CorridorId(0),
                node_a: SurfaceNodeId { body_id: EARTH_ID, node_index: 0 },
                node_b: SurfaceNodeId { body_id: EARTH_ID, node_index: 1 },
                distance_km: 300.0,
                capacity_gw: 100.0,
                operational: true,
            }],
            comms_corridors: vec![CommsCorridorEdge {
                id: CorridorId(1),
                node_a: SurfaceNodeId { body_id: EARTH_ID, node_index: 0 },
                node_b: SurfaceNodeId { body_id: EARTH_ID, node_index: 1 },
                distance_km: 300.0,
                capacity_compute: 100.0,
                layer: CommsLayer::PublicWeb,
                operational: true,
            }],
        });

        let mut order = [0u32, 1u32];
        if reverse_spawn {
            order.reverse();
        }
        for n in order {
            let mut stock = StockpileGrid::boxed_default();
            stock.get_mut(CommodityId::new(ResourceCategory::Fuel, CommodityTier::T1)).current_kt = 500.0;
            let pos = if n == 0 { Vec3::X } else { Vec3::new(0.5, 0.866, 0.0) };
            spawn_surface_node(&mut world, n, pos, Some(OrganisationId(1)), stock);
        }
        if reverse_spawn {
            spawn_stack(&mut world, 3, 1, ClassAArchetype::Housing, 1301, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);
            spawn_stack(&mut world, 2, 0, ClassAArchetype::ComputeNode, 301, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, true);
            spawn_stack(&mut world, 1, 0, ClassAArchetype::PowerPlant, 105, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);
            spawn_stack(&mut world, 0, 0, ClassAArchetype::PowerPlant, 101, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);
        } else {
            spawn_stack(&mut world, 0, 0, ClassAArchetype::PowerPlant, 101, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);
            spawn_stack(&mut world, 1, 0, ClassAArchetype::PowerPlant, 105, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);
            spawn_stack(&mut world, 2, 0, ClassAArchetype::ComputeNode, 301, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, true);
            spawn_stack(&mut world, 3, 1, ClassAArchetype::Housing, 1301, OrganisationId(1), CommsLayer::PublicWeb, 1, 0.0, false);
        }
        world
    }

    let mut w1 = build_world(false);
    let mut w2 = build_world(true);
    for _ in 0..6 {
        let s1 = step_hourly_utilities(&mut w1).expect("w1 step");
        let s2 = step_hourly_utilities(&mut w2).expect("w2 step");
        assert_eq!(s1, s2);
        w1.resource_mut::<sim_core::SimClock>().sim_time_sec += HOURLY_TICK_SEC;
        w2.resource_mut::<sim_core::SimClock>().sim_time_sec += HOURLY_TICK_SEC;
    }
    let h1 = compute_world_state_hash(&mut w1);
    let h2 = compute_world_state_hash(&mut w2);
    assert_eq!(h1, h2, "world state hash must be spawn-order independent");

    // Verify soak hash is sensitive to power_fulfillment & compute_fulfillment.
    let mut q = w2.query::<&mut AssetStack>();
    if let Some(mut s) = q.iter_mut(&mut w2).next() {
        s.power_fulfillment = 0.42;
    }
    let h3 = compute_world_state_hash(&mut w2);
    assert_ne!(h1, h3, "hash must detect power_fulfillment mutation");

    if let Some(mut s) = q.iter_mut(&mut w2).next() {
        s.compute_fulfillment = 0.37;
    }
    let h4 = compute_world_state_hash(&mut w2);
    assert_ne!(h3, h4, "hash must detect compute_fulfillment mutation");
}

#[test]
fn earth_32k_hourly_utility_performance_and_conservation() {
    let mut world = build_simulation_world(Vec::new());
    spawn_sun_and_earth(&mut world, 0.409, 0.0);
    let lattice = generate_fibonacci_lattice(32_000);

    let mut solar = preset(101, ClassAArchetype::PowerPlant, AssetOutput::PowerGw);
    solar.output_rate = 2.0;
    solar.power_source = Some(PowerSourceKind::SolarPv);
    let mut coal = preset(105, ClassAArchetype::PowerPlant, AssetOutput::PowerGw);
    coal.output_rate = 4.0;
    coal.power_source = Some(PowerSourceKind::Coal);
    let mut dc = preset(301, ClassAArchetype::ComputeNode, AssetOutput::Compute);
    dc.local_compute_gen = 100.0;
    dc.local_compute_load = 8.0;
    dc.exportable_compute = true;
    dc.power_draw_gw = 0.2;
    let mut urban = preset(1301, ClassAArchetype::Housing, AssetOutput::Service(sim_core::ServiceKind::Habitation));
    urban.power_draw_gw = 0.5;
    urban.applies_diurnal_curve = true;
    urban.local_compute_load = 10.0;

    let mut cfg = UtilitySolverConfig::default();
    for p in [solar, coal, dc, urban] {
        cfg.presets.insert(p.preset_id, p);
    }
    world.insert_resource(cfg);

    let mut power_edges = Vec::new();
    let mut comms_edges = Vec::new();
    let mut stack_id = 0u32;
    let mut edge_id = 0u32;

    for (idx, &p) in lattice.iter().enumerate() {
        let i = idx as u32;
        let inhabited = idx % 16 == 0;
        let mut stock = StockpileGrid::boxed_default();
        if inhabited {
            stock.get_mut(CommodityId::new(ResourceCategory::Fuel, CommodityTier::T1)).current_kt = 1_000.0;
        }
        spawn_surface_node(
            &mut world,
            i,
            p.as_vec3(),
            inhabited.then_some(OrganisationId((idx % 20) as u32)),
            stock,
        );
        if inhabited {
            let org = OrganisationId((idx % 20) as u32);
            spawn_stack(&mut world, stack_id, i, ClassAArchetype::PowerPlant, 101, org, CommsLayer::PublicWeb, 1, 0.0, false);
            stack_id += 1;
            spawn_stack(&mut world, stack_id, i, ClassAArchetype::PowerPlant, 105, org, CommsLayer::PublicWeb, 1, 0.0, false);
            stack_id += 1;
            spawn_stack(&mut world, stack_id, i, ClassAArchetype::ComputeNode, 301, org, CommsLayer::PublicWeb, 1, 0.0, true);
            stack_id += 1;
            spawn_stack(&mut world, stack_id, i, ClassAArchetype::Housing, 1301, org, CommsLayer::PublicWeb, 1, 0.0, false);
            stack_id += 1;
            if idx >= 16 {
                power_edges.push(PowerCorridorEdge {
                    id: CorridorId(edge_id),
                    node_a: SurfaceNodeId { body_id: EARTH_ID, node_index: i - 16 },
                    node_b: SurfaceNodeId { body_id: EARTH_ID, node_index: i },
                    distance_km: 150.0,
                    capacity_gw: 50.0,
                    operational: true,
                });
                edge_id += 1;
                comms_edges.push(CommsCorridorEdge {
                    id: CorridorId(edge_id),
                    node_a: SurfaceNodeId { body_id: EARTH_ID, node_index: i - 16 },
                    node_b: SurfaceNodeId { body_id: EARTH_ID, node_index: i },
                    distance_km: 150.0,
                    capacity_compute: 500.0,
                    layer: CommsLayer::PublicWeb,
                    operational: true,
                });
                edge_id += 1;
            }
        }
    }
    world.insert_resource(UtilityNetworkGraph {
        power_corridors: power_edges,
        comms_corridors: comms_edges,
    });

    // Warm-up tick initializes reusable Vec capacities.
    let s0 = step_hourly_utilities(&mut world).expect("32k warmup");
    assert!(s0.max_power_residual_gw <= 1.0e-9);
    assert!(s0.compute.overuse() <= 1.0e-9);
    assert_eq!(s0.compute.air_gap_violations, 0);

    let t0 = Instant::now();
    let s1 = step_hourly_utilities(&mut world).expect("32k steady hour");
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1_000.0;
    assert!(s1.max_power_residual_gw <= 1.0e-9);
    assert!(s1.weighted_power_fulfillment >= 0.99);
    assert!(s1.p0_power_fulfillment >= 0.99);

    #[cfg(not(debug_assertions))]
    assert!(
        elapsed_ms < 3.0,
        "32k Earth hourly utility solve took {elapsed_ms:.2} ms (limit < 3 ms)"
    );
    let _ = elapsed_ms;
}

fn build_dc_flow_world(
    node_count: u32,
    gen_nodes: &[(u32, u32)],
    load_nodes: &[(u32, u32)],
    edges: &[(u32, u32, f64, f64, bool)],
) -> World {
    let mut world = World::new();
    spawn_sun_and_earth(&mut world, 0.0, 0.0);
    let mut gen_preset = preset(901, ClassAArchetype::PowerPlant, AssetOutput::PowerGw);
    gen_preset.output_rate = 10.0;
    gen_preset.power_source = Some(PowerSourceKind::Geothermal);
    let mut load_preset = preset(902, ClassAArchetype::Housing, AssetOutput::PowerGw);
    load_preset.power_draw_gw = 5.0;
    load_preset.power_priority = PowerPriority::P0LifeSupportBootstrap;
    let mut presets = HashMap::new();
    presets.insert(gen_preset.preset_id, gen_preset);
    presets.insert(load_preset.preset_id, load_preset);
    world.insert_resource(UtilitySolverConfig {
        presets,
        ..UtilitySolverConfig::default()
    });
    for i in 0..node_count {
        let mut stock = StockpileGrid::boxed_default();
        stock.get_mut(CommodityId::new(ResourceCategory::Fuel, CommodityTier::T1)).current_kt = 10.0;
        spawn_surface_node(&mut world, i, Vec3::X, Some(OrganisationId(0)), stock);
        let mut env = world
            .query::<(&NodeSpatial, &mut NodeEnvironment)>()
            .iter_mut(&mut world)
            .find(|(sp, _)| sp.id.node_index == i)
            .expect("node env").1;
        env.geothermal_kinetic_potential = 1.0;
    }
    let mut sid = 0u32;
    for &(ni, count) in gen_nodes {
        spawn_stack(&mut world, sid, ni, ClassAArchetype::PowerPlant, 901, OrganisationId(0), CommsLayer::PublicWeb, count, 0.0, false);
        sid += 1;
    }
    for &(ni, count) in load_nodes {
        spawn_stack(&mut world, sid, ni, ClassAArchetype::Housing, 902, OrganisationId(0), CommsLayer::PublicWeb, count, 0.0, false);
        sid += 1;
    }
    let power_corridors = edges
        .iter()
        .enumerate()
        .map(|(idx, &(a, b, dist, cap, op))| PowerCorridorEdge {
            id: CorridorId(idx as u32),
            node_a: SurfaceNodeId { body_id: EARTH_ID, node_index: a },
            node_b: SurfaceNodeId { body_id: EARTH_ID, node_index: b },
            distance_km: dist,
            capacity_gw: cap,
            operational: op,
        })
        .collect();
    world.insert_resource(UtilityNetworkGraph {
        power_corridors,
        comms_corridors: Vec::new(),
    });
    world
}

#[test]
fn dc_power_flow_kirchhoff_sign_parallel_loop_and_non_operational() {
    // 1. Two-node sign test: node 0 generates, node 1 loads -> positive flow_gw.
    let mut w_fwd = build_dc_flow_world(2, &[(0, 2)], &[(1, 2)], &[(0, 1, 100.0, 50.0, true)]);
    step_hourly_utilities(&mut w_fwd).expect("fwd dc flow");
    let fwd_flows = &w_fwd.resource::<UtilityStepTelemetry>().power_corridor_flows;
    assert_eq!(fwd_flows.len(), 1);
    assert!(fwd_flows[0].flow_gw > 9.0, "expected positive 0->1 flow, got {}", fwd_flows[0].flow_gw);

    // Swap gen/load -> negative flow_gw of identical magnitude.
    let mut w_rev = build_dc_flow_world(2, &[(1, 2)], &[(0, 2)], &[(0, 1, 100.0, 50.0, true)]);
    step_hourly_utilities(&mut w_rev).expect("rev dc flow");
    let rev_flows = &w_rev.resource::<UtilityStepTelemetry>().power_corridor_flows;
    assert!((rev_flows[0].flow_gw + fwd_flows[0].flow_gw).abs() < 1.0e-4);

    // Non-operational edge carries exact zero flow.
    let mut w_off = build_dc_flow_world(2, &[(0, 2)], &[(1, 2)], &[(0, 1, 100.0, 50.0, false)]);
    step_hourly_utilities(&mut w_off).expect("off dc flow");
    let off_flows = &w_off.resource::<UtilityStepTelemetry>().power_corridor_flows;
    assert_eq!(off_flows[0].flow_gw.to_bits(), 0.0_f32.to_bits());
    assert!(!off_flows[0].operational);

    // 2. Four-node parallel diamond (0 -> 1 -> 3 and 0 -> 2 -> 3), upper branch 2x conductance.
    let edges = [
        (0, 1, 100.0, 100.0, true),
        (1, 3, 100.0, 100.0, true),
        (0, 2, 100.0, 50.0, true),
        (2, 3, 100.0, 50.0, true),
    ];
    let mut w_loop = build_dc_flow_world(4, &[(0, 3)], &[(3, 3)], &edges);
    step_hourly_utilities(&mut w_loop).expect("loop dc flow");
    let flows_a: Vec<f32> = w_loop
        .resource::<UtilityStepTelemetry>()
        .power_corridor_flows
        .iter()
        .map(|f| f.flow_gw)
        .collect();
    assert_eq!(flows_a.len(), 4);
    // Upper branch (cap 100) carries 2x the flow of lower branch (cap 50).
    let ratio = flows_a[0] / flows_a[2];
    assert!((ratio - 2.0).abs() < 1.0e-3, "expected 2:1 loop share, got {ratio}");
    // Kirchhoff conservation at intermediate nodes 1 and 2.
    assert!((flows_a[0] - flows_a[1]).abs() < 1.0e-3, "KCL node 1");
    assert!((flows_a[2] - flows_a[3]).abs() < 1.0e-3, "KCL node 2");
    assert!((flows_a[0] + flows_a[2] - 15.0).abs() < 1.0e-2, "total injected = 15 GW");

    // Bit-determinism on repeated step.
    step_hourly_utilities(&mut w_loop).expect("loop dc flow repeat");
    let flows_b: Vec<f32> = w_loop
        .resource::<UtilityStepTelemetry>()
        .power_corridor_flows
        .iter()
        .map(|f| f.flow_gw)
        .collect();
    for (a, b) in flows_a.iter().zip(flows_b.iter()) {
        assert_eq!(a.to_bits(), b.to_bits(), "DC power flow must be bit-deterministic");
    }
}
