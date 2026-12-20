//! Hermetic Slice 2 surface logistics solver invariants:
//! - Maritime A* synthetic edge injection vs `gate_radius_km` gated-edge blocking
//! - Suez-like rerouting with increased delay, preserved in-transit mass, and reverse index rebuild
//! - Hormuz-like stall & resume with sparse `StalledCargo`, zero promoted ocean entities, and exact fleet lock/unlock
//! - Dual-potential routing (`P_spot` for `AirCargo`/`LocalFeeder`; `P_pipeline` for `Maritime`/`Rail`/`Pipeline`)
//! - `Pipeline` commodity eligibility (`Volatiles T1..T4`, `Fuel T2..T3`) and `Cryospheric` feeder penalty
//! - Multi-day mass conservation (`<= 1e-12 kt`) across fuel burn, pipeline loss, restricted caps, and headroom re-queuing
//! - Exact ECS-spawn-order-independent determinism via `compute_world_state_hash`

use std::collections::VecDeque;

use bevy_ecs::prelude::World;
use glam::{DVec3, Vec3};
use sim_core::{
    ActorId, AdminStatus, AstroNode, AstroNodeId, BodyKind, BodyTier, CargoBatch, ChokepointId,
    ChokepointInstance, ChokepointKind, ChokepointStatus, ClassCFleetKind, CohortGrid,
    CommodityId, CommodityTier, CorridorId, EARTH_RADIUS_KM, FleetPoolId, HouseholdCashPools,
    LogisticsSolverConfig, NodeEconomy, NodeEnvironment, NodeSociety, NodeSpatial, OrganisationId,
    ResourceCategory, ScalarFleetPool, StockpileGrid, SurfaceDomain, SurfaceLogisticsGraph,
    SurfaceNodeId, TransportCorridor, TransportMode, TrialStage, build_simulation_world,
    compute_world_state_hash, great_circle_distance_km, rebuild_node_to_routes,
    route_corridor_astar, route_corridor_astar_on_graph, set_chokepoint_status,
    step_daily_logistics,
};
use smallvec::{SmallVec, smallvec};

const BODY: AstroNodeId = AstroNodeId(1);

fn nid(node_index: u32) -> SurfaceNodeId {
    SurfaceNodeId { body_id: BODY, node_index }
}

fn unit_from_lat_lon(lat_deg: f64, lon_deg: f64) -> DVec3 {
    let lat = lat_deg.to_radians();
    let lon = lon_deg.to_radians();
    DVec3::new(lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin()).normalize()
}

fn make_earth_body(node_count: u32) -> AstroNode {
    AstroNode {
        id: BODY,
        name: "TestEarth",
        kind: BodyKind::Planet,
        tier: BodyTier::Homeworld,
        parent_id: None,
        radius_km: EARTH_RADIUS_KM,
        mass_kg: 5.972_2e24,
        axial_tilt_rad: 0.4091,
        rotation_period_sec: 86_164.1,
        node_count,
        default_rgb: [200, 210, 220],
        orbit: None,
    }
}

fn spawn_surface_node(
    world: &mut World,
    idx: u32,
    pos: DVec3,
    substrate: SurfaceDomain,
    nbrs: &[(u32, DVec3)],
    sovereign: Option<OrganisationId>,
    stockpiles: Box<StockpileGrid>,
) {
    let mut neighbors = SmallVec::new();
    for &(j, npos) in nbrs {
        let d = great_circle_distance_km(pos, npos, EARTH_RADIUS_KM) as f32;
        neighbors.push((nid(j), d));
    }
    world.spawn((
        NodeSpatial {
            id: nid(idx),
            unit_pos: Vec3::new(pos.x as f32, pos.y as f32, pos.z as f32),
            lat_deg: pos.z.asin().to_degrees() as f32,
            lon_deg: pos.y.atan2(pos.x).to_degrees() as f32,
            area_km2: 10_000.0,
            neighbors,
        },
        NodeEnvironment {
            substrate,
            elevation_m: if substrate == SurfaceDomain::Hydrospheric { -1_000.0 } else { 100.0 },
            ruggedness: 0.1,
            geo_rgb: [120, 140, 120],
            land_fraction: if substrate == SurfaceDomain::Hydrospheric { 0.0 } else { 1.0 },
            subsurface_shelter: 0.0,
            local_insolation_factor: 1.0,
            local_thermal_offset_k: 0.0,
            local_radiation_shielding: 1.0,
            geothermal_kinetic_potential: 0.1,
            wind_capacity_factor: 0.3,
            hydro_potential: 0.2,
            biosphere_fertility: 0.5,
        },
        NodeEconomy {
            stockpiles,
            assets: Vec::new(),
            local_logistics_throughput: if substrate == SurfaceDomain::Lithic { 100.0 } else { 0.0 },
            local_grp: 0.0,
            life_support_fulfillment: 1.0,
            consumer_fulfillment: 1.0,
            household_cash: HouseholdCashPools { by_wealth_bucket: [0.0; 5] },
        },
        NodeSociety {
            sovereign_org_id: sovereign,
            admin_status: AdminStatus::Core,
            primary_culture: None,
            culture_origins: SmallVec::new(),
            cohort: CohortGrid::boxed_zero(),
            local_inequality: 0.3,
            local_cohesion: 0.7,
            local_unrest: 0.1,
            political_clout: 1.0,
        },
    ));
}

fn set_cell(grid: &mut StockpileGrid, cid: CommodityId, current_kt: f64, max_cap_kt: f64, target_kt: f64) {
    let cell = grid.get_mut(cid);
    cell.current_kt = current_kt;
    cell.max_cap_kt = max_cap_kt;
    cell.target_buffer_kt = target_kt;
}

fn total_world_mass_kt(world: &mut World) -> f64 {
    let mut total = 0.0;
    {
        let mut q = world.query::<&NodeEconomy>();
        for econ in q.iter(world) {
            for row in &econ.stockpiles.cells {
                for cell in row {
                    total += cell.current_kt;
                }
            }
        }
    }
    if let Some(graph) = world.get_resource::<SurfaceLogisticsGraph>() {
        for c in &graph.corridors {
            for (_, b) in &c.in_transit {
                total += b.mass_kt;
            }
        }
        for e in graph.stalled_cargo.values() {
            for b in &e.batches {
                total += b.mass_kt;
            }
        }
    }
    total
}

fn validate_all_stockpiles(world: &mut World) {
    let mut q = world.query::<&NodeEconomy>();
    for econ in q.iter(world) {
        econ.stockpiles.validate_invariants().expect("stockpile invariants valid");
    }
}

fn assert_exact_zero(val: f64, msg: &str) {
    assert_eq!(val.to_bits(), 0.0_f64.to_bits(), "{msg}: got {val}");
}

#[test]
fn maritime_astar_synthetic_edge_and_gated_edge_blocking() {
    let pos = vec![
        unit_from_lat_lon(10.0, 0.0),
        unit_from_lat_lon(10.0, 4.0),
        unit_from_lat_lon(12.0, 8.0),
        unit_from_lat_lon(8.0, 8.0),
        unit_from_lat_lon(10.0, 12.0),
        unit_from_lat_lon(10.0, 16.0),
    ];
    let substrates = vec![
        SurfaceDomain::Lithic,
        SurfaceDomain::Hydrospheric,
        SurfaceDomain::Hydrospheric,
        SurfaceDomain::Hydrospheric,
        SurfaceDomain::Hydrospheric,
        SurfaceDomain::Lithic,
    ];
    let sovereigns = vec![Some(OrganisationId(0)), None, None, None, None, Some(OrganisationId(1))];

    let canal_neighbors = vec![vec![1], vec![0], vec![], vec![], vec![5], vec![4]];
    let mut canal = ChokepointInstance {
        id: ChokepointId(10),
        slug: "suez_synthetic".to_string(),
        kind: ChokepointKind::Canal,
        anchor_lat_deg: 10.0,
        anchor_lon_deg: 8.0,
        resolved_edge: (nid(1), nid(4)),
        injected_synthetic_edge: true,
        gated_edges: Vec::new(),
        sovereign_orgs: smallvec![OrganisationId(0)],
        daily_cap_kt: 4_000.0,
        toll_credits_per_kt: 1.0,
        transit_delay_days: 2,
        status: ChokepointStatus::Open,
    };

    let open_route = route_corridor_astar_on_graph(
        BODY, &pos, &substrates, &canal_neighbors, &sovereigns, &[canal.clone()],
        EARTH_RADIUS_KM, TransportMode::Maritime, 0, 5, 650.0,
    )
    .expect("open synthetic canal must be routable");
    assert_eq!(open_route.path, vec![nid(0), nid(1), nid(4), nid(5)]);
    assert_eq!(open_route.chokepoints_crossed.as_slice(), &[ChokepointId(10)]);
    let base_travel = (open_route.distance_km / 650.0).ceil() as u32;
    assert_eq!(open_route.delay_days, base_travel + 2);
    assert_eq!(open_route.transit_orgs.as_slice(), &[OrganisationId(0), OrganisationId(1)]);

    canal.status = ChokepointStatus::Closed;
    assert!(
        route_corridor_astar_on_graph(
            BODY, &pos, &substrates, &canal_neighbors, &sovereigns, &[canal],
            EARTH_RADIUS_KM, TransportMode::Maritime, 0, 5, 650.0,
        )
        .is_none(),
        "closed synthetic edge must sever route"
    );

    let strait_neighbors = vec![vec![1], vec![0, 2, 3], vec![1, 4], vec![1, 4], vec![2, 3, 5], vec![4]];
    let mut strait = ChokepointInstance {
        id: ChokepointId(11),
        slug: "wide_strait".to_string(),
        kind: ChokepointKind::Strait,
        anchor_lat_deg: 10.0,
        anchor_lon_deg: 8.0,
        resolved_edge: (nid(1), nid(2)),
        injected_synthetic_edge: false,
        gated_edges: vec![(nid(1), nid(2)), (nid(1), nid(3)), (nid(2), nid(4)), (nid(3), nid(4))],
        sovereign_orgs: smallvec![OrganisationId(0)],
        daily_cap_kt: 5_000.0,
        toll_credits_per_kt: 0.0,
        transit_delay_days: 1,
        status: ChokepointStatus::Open,
    };
    let open_strait = route_corridor_astar_on_graph(
        BODY, &pos, &substrates, &strait_neighbors, &sovereigns, &[strait.clone()],
        EARTH_RADIUS_KM, TransportMode::Maritime, 0, 5, 650.0,
    )
    .expect("open wide strait routable");
    assert_eq!(open_strait.chokepoints_crossed.as_slice(), &[ChokepointId(11)]);

    strait.status = ChokepointStatus::Blockaded;
    assert!(route_corridor_astar_on_graph(
        BODY, &pos, &substrates, &strait_neighbors, &sovereigns, &[strait.clone()],
        EARTH_RADIUS_KM, TransportMode::Maritime, 0, 5, 650.0,
    ).is_none());
    assert!(route_corridor_astar_on_graph(
        BODY, &pos, &substrates, &strait_neighbors, &sovereigns, &[strait],
        EARTH_RADIUS_KM, TransportMode::Maritime, 5, 0, 650.0,
    ).is_none());
}

fn build_suez_world() -> (World, ChokepointId, f64, u32) {
    let pts = [
        unit_from_lat_lon(32.0, 28.0),
        unit_from_lat_lon(31.0, 31.0),
        unit_from_lat_lon(28.0, 34.0),
        unit_from_lat_lon(26.0, 38.0),
        unit_from_lat_lon(36.0, -5.0),
        unit_from_lat_lon(-35.0, 18.0),
        unit_from_lat_lon(0.0, 50.0),
    ];
    let adj: [Vec<u32>; 7] = [
        vec![1], vec![0, 4], vec![3, 6], vec![2], vec![1, 5], vec![4, 6], vec![5, 2],
    ];
    let subs = [
        SurfaceDomain::Lithic, SurfaceDomain::Hydrospheric, SurfaceDomain::Hydrospheric,
        SurfaceDomain::Lithic, SurfaceDomain::Hydrospheric, SurfaceDomain::Hydrospheric,
        SurfaceDomain::Hydrospheric,
    ];
    let mut world = build_simulation_world(vec![make_earth_body(7)]);
    let metal1 = CommodityId::new(ResourceCategory::Metal, CommodityTier::T1);
    let bunker = CommodityId::new(ResourceCategory::Fuel, CommodityTier::T1);

    for i in 0..7usize {
        let mut stock = StockpileGrid::boxed_default();
        if i == 0 {
            set_cell(&mut stock, metal1, 950.0, 1_000.0, 500.0);
            set_cell(&mut stock, bunker, 500.0, 1_000.0, 500.0);
        } else if i == 3 {
            set_cell(&mut stock, metal1, 50.0, 1_000.0, 500.0);
        }
        let nbrs: Vec<(u32, DVec3)> = adj[i].iter().map(|&j| (j, pts[j as usize])).collect();
        let sov = if i == 0 { Some(OrganisationId(0)) } else if i == 3 { Some(OrganisationId(1)) } else { None };
        spawn_surface_node(&mut world, i as u32, pts[i], subs[i], &nbrs, sov, stock);
    }

    let suez_id = ChokepointId(1);
    let mut graph = SurfaceLogisticsGraph {
        chokepoints: vec![ChokepointInstance {
            id: suez_id,
            slug: "suez".to_string(),
            kind: ChokepointKind::Canal,
            anchor_lat_deg: 30.0,
            anchor_lon_deg: 32.5,
            resolved_edge: (nid(1), nid(2)),
            injected_synthetic_edge: true,
            gated_edges: Vec::new(),
            sovereign_orgs: smallvec![OrganisationId(0)],
            daily_cap_kt: 4_000.0,
            toll_credits_per_kt: 1.5,
            transit_delay_days: 1,
            status: ChokepointStatus::Open,
        }],
        ..Default::default()
    };
    world.insert_resource(graph.clone());

    let cfg = LogisticsSolverConfig::default();
    let routed = route_corridor_astar(&mut world, TransportMode::Maritime, nid(0), nid(3), cfg.maritime.speed_km_day)
        .expect("initial Suez maritime route");
    assert!(routed.chokepoints_crossed.contains(&suez_id));
    let (old_dist, old_delay) = (routed.distance_km, routed.delay_days);

    graph.insert_corridor(TransportCorridor {
        id: CorridorId(1),
        mode: TransportMode::Maritime,
        origin: nid(0),
        destination: nid(3),
        path: routed.path,
        distance_km: routed.distance_km,
        capacity_kt_day: 200.0,
        conductance_k: 1.0,
        delay_days: routed.delay_days,
        transit_orgs: routed.transit_orgs,
        chokepoints_crossed: routed.chokepoints_crossed,
        in_transit: VecDeque::new(),
    });
    rebuild_node_to_routes(&mut graph);
    world.insert_resource(graph);
    world.insert_resource(cfg);
    (world, suez_id, old_dist, old_delay)
}

#[test]
fn suez_closure_reroutes_around_detour_preserving_in_transit_mass() {
    let (mut world, suez_id, old_dist, old_delay) = build_suez_world();
    let initial_mass = total_world_mass_kt(&mut world);
    let mut cumulative_burn = 0.0;
    for _ in 0..2 {
        let step = step_daily_logistics(&mut world).expect("day step");
        cumulative_burn += step.total_fuel_burned_kt + step.total_pipeline_loss_kt;
        assert!(step.dispatched_kt > 0.0);
    }

    let before_close_transit: f64 = world.resource::<SurfaceLogisticsGraph>().corridors[0]
        .in_transit.iter().map(|(_, b)| b.mass_kt).sum();
    let before_close_days: Vec<u64> = world.resource::<SurfaceLogisticsGraph>().corridors[0]
        .in_transit.iter().map(|(d, _)| *d).collect();
    assert!(before_close_transit > 0.0);

    let cur_day = world.resource::<LogisticsSolverConfig>().current_day;
    let ev = set_chokepoint_status(&mut world, suez_id, ChokepointStatus::Closed, cur_day).expect("close Suez");
    assert_eq!(ev.corridors_rerouted, 1);
    assert_eq!(ev.corridors_stalled, 0);

    let g_after = world.resource::<SurfaceLogisticsGraph>();
    let c_after = &g_after.corridors[0];
    assert!(g_after.stalled_cargo.is_empty());
    assert!(c_after.distance_km > old_dist * 4.0);
    assert!(c_after.delay_days > old_delay + 10);
    assert!(!c_after.chokepoints_crossed.contains(&suez_id));
    assert!(g_after.node_to_routes.get(&nid(5)).is_some_and(|v| v.contains(&CorridorId(1))));

    let after_close_transit: f64 = c_after.in_transit.iter().map(|(_, b)| b.mass_kt).sum();
    assert!((after_close_transit - before_close_transit).abs() <= 1.0e-12);
    let delta = i64::from(c_after.delay_days) - i64::from(old_delay);
    for (old_d, &(new_d, _)) in before_close_days.iter().zip(c_after.in_transit.iter()) {
        assert_eq!(new_d.cast_signed(), ((*old_d).cast_signed() + delta).max((cur_day + 1).cast_signed()));
    }

    for _ in 0..45 {
        let step = step_daily_logistics(&mut world).expect("post-detour step");
        cumulative_burn += step.total_fuel_burned_kt + step.total_pipeline_loss_kt;
    }
    let final_mass = total_world_mass_kt(&mut world);
    assert!(((final_mass - initial_mass) + cumulative_burn).abs() <= 1.0e-12);

    // Reopen Suez: corridor shortens back through Suez.
    let reopen_day = world.resource::<LogisticsSolverConfig>().current_day;
    let reopen_ev = set_chokepoint_status(&mut world, suez_id, ChokepointStatus::Open, reopen_day)
        .expect("reopen Suez");
    assert_eq!(reopen_ev.corridors_rerouted, 1);
    assert!(world.resource::<SurfaceLogisticsGraph>().corridors[0].chokepoints_crossed.contains(&suez_id));
    validate_all_stockpiles(&mut world);
}

fn build_hormuz_world() -> (World, ChokepointId) {
    let pts = [
        unit_from_lat_lon(29.0, 49.0),
        unit_from_lat_lon(26.5, 54.0),
        unit_from_lat_lon(25.0, 58.0),
        unit_from_lat_lon(19.0, 72.0),
    ];
    let adj: [Vec<u32>; 4] = [vec![1], vec![0, 2], vec![1, 3], vec![2]];
    let subs = [
        SurfaceDomain::Lithic, SurfaceDomain::Hydrospheric,
        SurfaceDomain::Hydrospheric, SurfaceDomain::Lithic,
    ];
    let mut world = build_simulation_world(vec![make_earth_body(4)]);
    let oil = CommodityId::new(ResourceCategory::Volatiles, CommodityTier::T3);
    let bunker = CommodityId::new(ResourceCategory::Fuel, CommodityTier::T1);

    for i in 0..4usize {
        let mut stock = StockpileGrid::boxed_default();
        if i == 0 {
            set_cell(&mut stock, oil, 950.0, 1_000.0, 500.0);
            set_cell(&mut stock, bunker, 500.0, 1_000.0, 500.0);
        } else if i == 3 {
            set_cell(&mut stock, oil, 20.0, 1_000.0, 500.0);
        }
        let nbrs: Vec<(u32, DVec3)> = adj[i].iter().map(|&j| (j, pts[j as usize])).collect();
        let sov = if i == 0 { Some(OrganisationId(0)) } else if i == 3 { Some(OrganisationId(1)) } else { None };
        spawn_surface_node(&mut world, i as u32, pts[i], subs[i], &nbrs, sov, stock);
    }

    world.spawn(ScalarFleetPool {
        id: FleetPoolId(7),
        kind: ClassCFleetKind::MerchantFleetPool,
        owner_org_id: OrganisationId(0),
        body_id: BODY,
        medium_component_id: 0,
        capacity_kt_km_day: 5_000_000.0,
        locked_by_stalled_kt_km_day: 0.0,
        equity_shares: smallvec![(ActorId::Organisation(OrganisationId(0)), 1.0)],
    });

    let hormuz_id = ChokepointId(2);
    let mut graph = SurfaceLogisticsGraph {
        chokepoints: vec![ChokepointInstance {
            id: hormuz_id,
            slug: "hormuz".to_string(),
            kind: ChokepointKind::Strait,
            anchor_lat_deg: 26.0,
            anchor_lon_deg: 56.0,
            resolved_edge: (nid(1), nid(2)),
            injected_synthetic_edge: false,
            gated_edges: vec![(nid(1), nid(2))],
            sovereign_orgs: smallvec![OrganisationId(0)],
            daily_cap_kt: 4_000.0,
            toll_credits_per_kt: 0.0,
            transit_delay_days: 1,
            status: ChokepointStatus::Open,
        }],
        ..Default::default()
    };
    world.insert_resource(graph.clone());

    let cfg = LogisticsSolverConfig::default();
    let routed = route_corridor_astar(&mut world, TransportMode::Maritime, nid(0), nid(3), cfg.maritime.speed_km_day)
        .expect("open Hormuz route");
    assert_eq!(routed.chokepoints_crossed.as_slice(), &[hormuz_id]);

    graph.insert_corridor(TransportCorridor {
        id: CorridorId(9),
        mode: TransportMode::Maritime,
        origin: nid(0),
        destination: nid(3),
        path: routed.path,
        distance_km: routed.distance_km,
        capacity_kt_day: 200.0,
        conductance_k: 1.0,
        delay_days: routed.delay_days,
        transit_orgs: routed.transit_orgs,
        chokepoints_crossed: routed.chokepoints_crossed,
        in_transit: VecDeque::new(),
    });
    rebuild_node_to_routes(&mut graph);
    world.insert_resource(graph);
    world.insert_resource(cfg);
    (world, hormuz_id)
}

#[test]
fn hormuz_blockade_stalls_cargo_locks_fleet_and_reopen_resumes_cleanly() {
    let (mut world, hormuz_id) = build_hormuz_world();
    let entities_before = world.entities().len();
    let initial_mass = total_world_mass_kt(&mut world);
    let mut total_loss_and_burn = 0.0;

    for _ in 0..2 {
        let s = step_daily_logistics(&mut world).expect("pre-blockade tick");
        total_loss_and_burn += s.total_fuel_burned_kt + s.total_pipeline_loss_kt;
        assert!(s.maritime_kt > 0.0);
    }

    let cur_day = world.resource::<LogisticsSolverConfig>().current_day;
    let stall_ev = set_chokepoint_status(&mut world, hormuz_id, ChokepointStatus::Blockaded, cur_day)
        .expect("blockade Hormuz");
    assert_eq!(stall_ev.corridors_stalled, 1);
    assert_eq!(stall_ev.batches_stalled, 2);
    assert!(stall_ev.stalled_mass_kt > 0.0);
    assert_eq!(world.entities().len(), entities_before);

    let expected_lock: f64 = {
        let g = world.resource::<SurfaceLogisticsGraph>();
        assert!(g.corridors[0].in_transit.is_empty());
        assert_eq!(g.stalled_cargo.len(), 1);
        let (key, entry) = g.stalled_cargo.iter().next().expect("stalled entry");
        assert_eq!(key.last_unblocked_node, nid(1));
        assert_eq!(key.corridor_id, CorridorId(9));
        entry.batches.iter().map(|b| b.locked_fleet_kt_km_day).sum()
    };
    assert!(expected_lock > 0.0);
    {
        let mut q_pool = world.query::<&ScalarFleetPool>();
        let pool = q_pool.single(&world).expect("single merchant pool");
        assert!((pool.locked_by_stalled_kt_km_day - expected_lock).abs() <= 1.0e-12);
    }

    let blocked_step = step_daily_logistics(&mut world).expect("blocked tick");
    total_loss_and_burn += blocked_step.total_fuel_burned_kt + blocked_step.total_pipeline_loss_kt;
    assert_exact_zero(blocked_step.maritime_kt, "blockaded corridor must not dispatch");
    assert!((blocked_step.stalled_kt - stall_ev.stalled_mass_kt).abs() <= 1.0e-12);

    let cur_day2 = world.resource::<LogisticsSolverConfig>().current_day;
    let resume_ev = set_chokepoint_status(&mut world, hormuz_id, ChokepointStatus::Open, cur_day2)
        .expect("reopen Hormuz");
    assert_eq!(resume_ev.corridors_resumed, 1);
    assert_eq!(resume_ev.batches_resumed, stall_ev.batches_stalled);
    assert!((resume_ev.resumed_mass_kt - stall_ev.stalled_mass_kt).abs() <= 1.0e-12);
    assert!(world.resource::<SurfaceLogisticsGraph>().stalled_cargo.is_empty());
    {
        let mut q_pool = world.query::<&ScalarFleetPool>();
        let pool = q_pool.single(&world).expect("single merchant pool");
        assert_exact_zero(pool.locked_by_stalled_kt_km_day, "fleet lock must unlock to 0.0");
    }

    for _ in 0..15 {
        let s = step_daily_logistics(&mut world).expect("post-reopen tick");
        total_loss_and_burn += s.total_fuel_burned_kt + s.total_pipeline_loss_kt;
    }
    let final_mass = total_world_mass_kt(&mut world);
    assert!(((final_mass - initial_mass) + total_loss_and_burn).abs() <= 1.0e-12);
    validate_all_stockpiles(&mut world);
}

#[test]
fn dual_potential_routing_separates_spot_and_pipeline_modes() {
    let p0 = unit_from_lat_lon(10.0, 10.0);
    let p1 = unit_from_lat_lon(10.0, 14.0);
    let gas = CommodityId::new(ResourceCategory::Volatiles, CommodityTier::T2);
    let fuel1 = CommodityId::new(ResourceCategory::Fuel, CommodityTier::T1);
    let fuel2 = CommodityId::new(ResourceCategory::Fuel, CommodityTier::T2);
    let fuel3 = CommodityId::new(ResourceCategory::Fuel, CommodityTier::T3);

    let mut world = build_simulation_world(vec![make_earth_body(2)]);
    let mut s0 = StockpileGrid::boxed_default();
    let mut s1 = StockpileGrid::boxed_default();
    for cid in [gas, fuel1, fuel2, fuel3] {
        set_cell(&mut s0, cid, 500.0, 1_000.0, 500.0);
        set_cell(&mut s1, cid, 500.0, 1_000.0, 500.0);
    }
    set_cell(&mut s1, gas, 50.0, 1_000.0, 500.0);
    s1.get_mut(gas).incoming_in_transit_kt = 450.0; // P_spot HIGH, P_pipeline == P_base

    spawn_surface_node(&mut world, 0, p0, SurfaceDomain::Lithic, &[(1, p1)], Some(OrganisationId(0)), s0);
    spawn_surface_node(&mut world, 1, p1, SurfaceDomain::Lithic, &[(0, p0)], Some(OrganisationId(0)), s1);

    let mut graph = SurfaceLogisticsGraph::default();
    for (id, mode, delay) in [
        (0, TransportMode::AirCargo, 0),
        (1, TransportMode::Maritime, 3),
        (2, TransportMode::Rail, 2),
        (3, TransportMode::Pipeline, 2),
    ] {
        graph.insert_corridor(TransportCorridor {
            id: CorridorId(id),
            mode,
            origin: nid(0),
            destination: nid(1),
            path: vec![nid(0), nid(1)],
            distance_km: 400.0,
            capacity_kt_day: 50.0,
            conductance_k: 1.0,
            delay_days: delay,
            transit_orgs: smallvec![OrganisationId(0)],
            chokepoints_crossed: SmallVec::new(),
            in_transit: VecDeque::new(),
        });
    }
    world.insert_resource(graph);
    let mut cfg = LogisticsSolverConfig::default();
    cfg.has_implicit_local_feeder.insert(BODY, true);
    world.insert_resource(cfg);

    let step = step_daily_logistics(&mut world).expect("dual potential spot-only step");
    assert!(step.air_cargo_kt > 0.0);
    assert!(step.local_feeder_kt > 0.0);
    assert_exact_zero(step.maritime_kt, "Maritime follows P_pipeline");
    assert_exact_zero(step.rail_kt, "Rail follows P_pipeline");
    assert_exact_zero(step.pipeline_kt, "Pipeline follows P_pipeline");

    // Converse: explicit pipeline-only gradient with equal spot potentials.
    {
        let mut q = world.query::<(&NodeSpatial, &mut NodeEconomy)>();
        for (sp, mut econ) in q.iter_mut(&mut world) {
            let cell = econ.stockpiles.get_mut(gas);
            cell.current_kt = 500.0;
            cell.incoming_in_transit_kt = 0.0;
            cell.potential_spot = 65.0;
            cell.potential_pipeline = if sp.id == nid(0) { 40.0 } else { 200.0 };
        }
    }
    let step2 = step_daily_logistics(&mut world).expect("dual potential pipeline-only step");
    assert_exact_zero(step2.air_cargo_kt, "AirCargo follows P_spot");
    assert_exact_zero(step2.local_feeder_kt, "LocalFeeder follows P_spot");
    assert!(step2.maritime_kt > 0.0);
    assert!(step2.rail_kt > 0.0);
    assert!(step2.pipeline_kt > 0.0);
}

#[test]
fn pipeline_eligibility_and_cryospheric_feeder_penalty() {
    let p0 = unit_from_lat_lon(0.0, 0.0);
    let p1 = unit_from_lat_lon(0.0, 5.0);
    let mut world = build_simulation_world(vec![make_earth_body(2)]);
    let mut s0 = StockpileGrid::boxed_default();
    let mut s1 = StockpileGrid::boxed_default();
    for cat in ResourceCategory::ALL {
        for tier in CommodityTier::ALL {
            let cid = CommodityId::new(cat, tier);
            set_cell(&mut s0, cid, 900.0, 1_000.0, 500.0);
            set_cell(&mut s1, cid, 50.0, 1_000.0, 500.0);
        }
    }
    spawn_surface_node(&mut world, 0, p0, SurfaceDomain::Lithic, &[(1, p1)], None, s0);
    spawn_surface_node(&mut world, 1, p1, SurfaceDomain::Lithic, &[(0, p0)], None, s1);

    let mut graph = SurfaceLogisticsGraph::default();
    graph.insert_corridor(TransportCorridor {
        id: CorridorId(0),
        mode: TransportMode::Pipeline,
        origin: nid(0),
        destination: nid(1),
        path: vec![nid(0), nid(1)],
        distance_km: 500.0,
        capacity_kt_day: 2_000.0,
        conductance_k: 1.0,
        delay_days: 2,
        transit_orgs: SmallVec::new(),
        chokepoints_crossed: SmallVec::new(),
        in_transit: VecDeque::new(),
    });
    world.insert_resource(graph);
    world.insert_resource(LogisticsSolverConfig { stage: TrialStage::Trial1b, ..Default::default() });

    step_daily_logistics(&mut world).expect("pipeline eligibility step");
    let mut shipped: Vec<CommodityId> = world
        .resource::<SurfaceLogisticsGraph>()
        .corridors[0]
        .in_transit
        .iter()
        .map(|(_, b)| b.commodity)
        .collect();
    shipped.sort();
    let mut expected = vec![
        CommodityId::new(ResourceCategory::Volatiles, CommodityTier::T1),
        CommodityId::new(ResourceCategory::Volatiles, CommodityTier::T2),
        CommodityId::new(ResourceCategory::Volatiles, CommodityTier::T3),
        CommodityId::new(ResourceCategory::Volatiles, CommodityTier::T4),
        CommodityId::new(ResourceCategory::Fuel, CommodityTier::T2),
        CommodityId::new(ResourceCategory::Fuel, CommodityTier::T3),
    ];
    expected.sort();
    assert_eq!(shipped, expected);

    let mut w_feed = build_simulation_world(vec![make_earth_body(4)]);
    let ore = CommodityId::new(ResourceCategory::Ore, CommodityTier::T1);
    let pairs = [
        (0, 1, unit_from_lat_lon(50.0, 0.0), unit_from_lat_lon(50.0, 2.0), SurfaceDomain::Lithic),
        (2, 3, unit_from_lat_lon(75.0, 0.0), unit_from_lat_lon(75.0, 2.0), SurfaceDomain::Cryospheric),
    ];
    for (ia, ib, pa, pb, sub_b) in pairs {
        let mut sa = StockpileGrid::boxed_default();
        let mut sb = StockpileGrid::boxed_default();
        set_cell(&mut sa, ore, 900.0, 1_000.0, 500.0);
        set_cell(&mut sb, ore, 50.0, 1_000.0, 500.0);
        spawn_surface_node(&mut w_feed, ia, pa, SurfaceDomain::Lithic, &[(ib, pb)], None, sa);
        spawn_surface_node(&mut w_feed, ib, pb, sub_b, &[(ia, pa)], None, sb);
    }
    let mut fcfg = LogisticsSolverConfig::default();
    fcfg.has_implicit_local_feeder.insert(BODY, true);
    w_feed.insert_resource(fcfg);
    step_daily_logistics(&mut w_feed).expect("cryospheric feeder step");

    let (mut gained_lithic, mut gained_cryo) = (0.0, 0.0);
    let mut q = w_feed.query::<(&NodeSpatial, &NodeEconomy)>();
    for (sp, econ) in q.iter(&w_feed) {
        if sp.id == nid(1) {
            gained_lithic = econ.stockpiles.get(ore).current_kt - 50.0;
        } else if sp.id == nid(3) {
            gained_cryo = econ.stockpiles.get(ore).current_kt - 50.0;
        }
    }
    assert!(gained_lithic > 0.0);
    assert!((gained_cryo - gained_lithic * 0.25).abs() <= 1.0e-12);
}

fn build_conservation_world() -> (World, CommodityId) {
    let pts = [
        unit_from_lat_lon(20.0, 0.0),
        unit_from_lat_lon(20.0, 4.0),
        unit_from_lat_lon(20.0, 8.0),
        unit_from_lat_lon(20.0, 12.0),
    ];
    let mut world = build_simulation_world(vec![make_earth_body(4)]);
    let gas = CommodityId::new(ResourceCategory::Volatiles, CommodityTier::T2);
    let ore = CommodityId::new(ResourceCategory::Ore, CommodityTier::T1);
    let fuel1 = CommodityId::new(ResourceCategory::Fuel, CommodityTier::T1);
    let fuel2 = CommodityId::new(ResourceCategory::Fuel, CommodityTier::T2);
    let fuel3 = CommodityId::new(ResourceCategory::Fuel, CommodityTier::T3);

    let mut s0 = StockpileGrid::boxed_default();
    set_cell(&mut s0, gas, 900.0, 1_000.0, 500.0);
    set_cell(&mut s0, ore, 900.0, 1_000.0, 500.0);
    for fc in [fuel1, fuel2, fuel3] {
        set_cell(&mut s0, fc, 600.0, 1_000.0, 500.0);
    }
    let mut s3 = StockpileGrid::boxed_default();
    set_cell(&mut s3, gas, 40.0, 1_000.0, 500.0);
    set_cell(&mut s3, ore, 90.0, 100.0, 50.0);
    s3.get_mut(ore).incoming_in_transit_kt = 35.0;

    spawn_surface_node(&mut world, 0, pts[0], SurfaceDomain::Lithic, &[(1, pts[1])], Some(OrganisationId(0)), s0);
    spawn_surface_node(&mut world, 1, pts[1], SurfaceDomain::Hydrospheric, &[(0, pts[0]), (2, pts[2])], None, StockpileGrid::boxed_default());
    spawn_surface_node(&mut world, 2, pts[2], SurfaceDomain::Hydrospheric, &[(1, pts[1]), (3, pts[3])], None, StockpileGrid::boxed_default());
    spawn_surface_node(&mut world, 3, pts[3], SurfaceDomain::Lithic, &[(2, pts[2])], Some(OrganisationId(1)), s3);

    let restricted_cp = ChokepointId(5);
    let mut graph = SurfaceLogisticsGraph {
        chokepoints: vec![ChokepointInstance {
            id: restricted_cp,
            slug: "restricted_canal".to_string(),
            kind: ChokepointKind::Canal,
            anchor_lat_deg: 20.0,
            anchor_lon_deg: 6.0,
            resolved_edge: (nid(1), nid(2)),
            injected_synthetic_edge: false,
            gated_edges: vec![(nid(1), nid(2))],
            sovereign_orgs: smallvec![OrganisationId(0)],
            daily_cap_kt: 60.0,
            toll_credits_per_kt: 1.0,
            transit_delay_days: 1,
            status: ChokepointStatus::Restricted,
        }],
        ..Default::default()
    };

    let mut maritime_q = VecDeque::new();
    maritime_q.push_back((0, CargoBatch {
        commodity: ore,
        mass_kt: 35.0,
        origin_node: nid(0),
        owner_org: OrganisationId(0),
        fleet_pool_id: None,
        locked_fleet_kt_km_day: 0.0,
    }));
    let specs = [
        (0, TransportMode::Maritime, vec![nid(0), nid(1), nid(2), nid(3)], 1_200.0, 200.0, 3, smallvec![restricted_cp], maritime_q),
        (1, TransportMode::Pipeline, vec![nid(0), nid(3)], 1_500.0, 120.0, 4, SmallVec::new(), VecDeque::new()),
        (2, TransportMode::Rail, vec![nid(0), nid(3)], 1_200.0, 80.0, 2, SmallVec::new(), VecDeque::new()),
        (3, TransportMode::AirCargo, vec![nid(0), nid(3)], 1_200.0, 20.0, 0, SmallVec::new(), VecDeque::new()),
    ];
    for (id, mode, path, distance_km, capacity_kt_day, delay_days, chokepoints_crossed, in_transit) in specs {
        graph.insert_corridor(TransportCorridor {
            id: CorridorId(id),
            mode,
            origin: nid(0),
            destination: nid(3),
            path,
            distance_km,
            capacity_kt_day,
            conductance_k: 1.0,
            delay_days,
            transit_orgs: smallvec![OrganisationId(0), OrganisationId(1)],
            chokepoints_crossed,
            in_transit,
        });
    }
    world.insert_resource(graph);
    world.insert_resource(LogisticsSolverConfig::default());
    (world, ore)
}

#[test]
fn multi_day_mass_conservation_headroom_requeue_and_restricted_chokepoint() {
    let (mut world, ore) = build_conservation_world();
    let (mut saw_fuel_burn, mut saw_pipeline_loss) = (false, false);

    for day in 0..20 {
        let before = total_world_mass_kt(&mut world);
        let step = step_daily_logistics(&mut world).expect("conservation step");
        let after = total_world_mass_kt(&mut world);
        let residual = ((after - before) + (step.total_fuel_burned_kt + step.total_pipeline_loss_kt)).abs();
        assert!(residual <= 1.0e-12, "day {day} mass residual={residual}");
        assert!(step.maritime_kt <= 30.0 + 1.0e-9);

        if day == 0 {
            let mut q = world.query::<(&NodeSpatial, &NodeEconomy)>();
            for (sp, econ) in q.iter(&world) {
                if sp.id == nid(3) {
                    assert!((econ.stockpiles.get(ore).current_kt - 100.0).abs() <= 1.0e-12);
                    assert!((econ.stockpiles.get(ore).incoming_in_transit_kt - 25.0).abs() <= 1.0e-12);
                }
            }
            let queued_ore: f64 = world.resource::<SurfaceLogisticsGraph>().corridors[0]
                .in_transit.iter().filter(|(d, b)| *d == 1 && b.commodity == ore).map(|(_, b)| b.mass_kt).sum();
            assert!((queued_ore - 25.0).abs() <= 1.0e-12);
        }
        saw_fuel_burn |= step.total_fuel_burned_kt > 0.0;
        saw_pipeline_loss |= step.total_pipeline_loss_kt > 0.0;
        validate_all_stockpiles(&mut world);
    }
    assert!(saw_fuel_burn);
    assert!(saw_pipeline_loss);
}

fn build_determinism_world(reverse_order: bool) -> (World, ChokepointId) {
    let pts = [
        unit_from_lat_lon(30.0, 28.0),
        unit_from_lat_lon(30.0, 31.0),
        unit_from_lat_lon(28.0, 34.0),
        unit_from_lat_lon(26.0, 38.0),
        unit_from_lat_lon(10.0, 10.0),
    ];
    let adj: [Vec<u32>; 5] = [vec![1], vec![0, 2, 4], vec![1, 3, 4], vec![2], vec![1, 2]];
    let subs = [
        SurfaceDomain::Lithic, SurfaceDomain::Hydrospheric,
        SurfaceDomain::Hydrospheric, SurfaceDomain::Lithic, SurfaceDomain::Hydrospheric,
    ];
    let mut world = build_simulation_world(vec![make_earth_body(5)]);
    let metal = CommodityId::new(ResourceCategory::Metal, CommodityTier::T1);
    let gas = CommodityId::new(ResourceCategory::Volatiles, CommodityTier::T2);
    let fuel1 = CommodityId::new(ResourceCategory::Fuel, CommodityTier::T1);
    let fuel2 = CommodityId::new(ResourceCategory::Fuel, CommodityTier::T2);

    let indices: Vec<usize> = if reverse_order { (0..5).rev().collect() } else { (0..5).collect() };
    for i in indices {
        let mut stock = StockpileGrid::boxed_default();
        if i == 0 {
            for (c, v) in [(metal, 900.0), (gas, 900.0), (fuel1, 500.0), (fuel2, 500.0)] {
                set_cell(&mut stock, c, v, 1_000.0, 500.0);
            }
        } else if i == 3 {
            set_cell(&mut stock, metal, 40.0, 1_000.0, 500.0);
            set_cell(&mut stock, gas, 60.0, 1_000.0, 500.0);
        }
        let nbrs: Vec<(u32, DVec3)> = adj[i].iter().map(|&j| (j, pts[j as usize])).collect();
        let sov = if i == 0 { Some(OrganisationId(0)) } else if i == 3 { Some(OrganisationId(1)) } else { None };
        spawn_surface_node(&mut world, i as u32, pts[i], subs[i], &nbrs, sov, stock);
    }

    let cp_id = ChokepointId(1);
    let mut graph = SurfaceLogisticsGraph {
        chokepoints: vec![ChokepointInstance {
            id: cp_id,
            slug: "canal".to_string(),
            kind: ChokepointKind::Canal,
            anchor_lat_deg: 29.0,
            anchor_lon_deg: 32.5,
            resolved_edge: (nid(1), nid(2)),
            injected_synthetic_edge: false,
            gated_edges: vec![(nid(1), nid(2))],
            sovereign_orgs: smallvec![OrganisationId(0)],
            daily_cap_kt: 1_000.0,
            toll_credits_per_kt: 1.0,
            transit_delay_days: 1,
            status: ChokepointStatus::Open,
        }],
        ..Default::default()
    };
    let c0 = TransportCorridor {
        id: CorridorId(0),
        mode: TransportMode::Maritime,
        origin: nid(0),
        destination: nid(3),
        path: vec![nid(0), nid(1), nid(2), nid(3)],
        distance_km: 1_200.0,
        capacity_kt_day: 150.0,
        conductance_k: 1.0,
        delay_days: 3,
        transit_orgs: smallvec![OrganisationId(0), OrganisationId(1)],
        chokepoints_crossed: smallvec![cp_id],
        in_transit: VecDeque::new(),
    };
    let c1 = TransportCorridor {
        id: CorridorId(1),
        mode: TransportMode::Pipeline,
        origin: nid(0),
        destination: nid(3),
        path: vec![nid(0), nid(3)],
        distance_km: 1_200.0,
        capacity_kt_day: 100.0,
        conductance_k: 1.0,
        delay_days: 3,
        transit_orgs: smallvec![OrganisationId(0), OrganisationId(1)],
        chokepoints_crossed: SmallVec::new(),
        in_transit: VecDeque::new(),
    };
    if reverse_order {
        graph.insert_corridor(c1);
        graph.insert_corridor(c0);
    } else {
        graph.insert_corridor(c0);
        graph.insert_corridor(c1);
    }
    rebuild_node_to_routes(&mut graph);
    world.insert_resource(graph);
    world.insert_resource(LogisticsSolverConfig::default());
    (world, cp_id)
}

#[test]
fn logistics_solver_is_deterministic_across_ecs_spawn_order() {
    let run_scenario = |reverse_order: bool| -> (u64, Vec<u64>) {
        let (mut world, cp_id) = build_determinism_world(reverse_order);
        let mut trace = Vec::new();
        for _ in 0..5 {
            trace.push(step_daily_logistics(&mut world).expect("phase 1").dispatched_kt.to_bits());
        }
        let d = world.resource::<LogisticsSolverConfig>().current_day;
        set_chokepoint_status(&mut world, cp_id, ChokepointStatus::Closed, d).expect("close");
        for _ in 0..5 {
            trace.push(step_daily_logistics(&mut world).expect("phase 2").dispatched_kt.to_bits());
        }
        let d2 = world.resource::<LogisticsSolverConfig>().current_day;
        set_chokepoint_status(&mut world, cp_id, ChokepointStatus::Open, d2).expect("reopen");
        for _ in 0..5 {
            trace.push(step_daily_logistics(&mut world).expect("phase 3").dispatched_kt.to_bits());
        }
        (compute_world_state_hash(&mut world), trace)
    };

    let (h1, t1) = run_scenario(false);
    let (h2, t2) = run_scenario(true);
    assert_eq!(h1, h2);
    assert_eq!(t1, t2);
}

#[test]
fn rail_pipeline_cryospheric_subsea_fallback_and_air_cargo_geodesic() {
    // 0 (Lithic) -> 1 (Cryospheric, slightly shorter) vs 2 (Lithic, slightly longer) -> 3 (Lithic) -> 4 (Hydrospheric) -> 5 (Lithic island)
    let pos = vec![
        unit_from_lat_lon(60.0, 0.0),
        unit_from_lat_lon(60.2, 4.0), // Cryospheric
        unit_from_lat_lon(59.6, 4.0), // Lithic
        unit_from_lat_lon(60.0, 8.0),
        unit_from_lat_lon(60.0, 11.0), // Hydrospheric channel
        unit_from_lat_lon(60.0, 14.0), // Lithic island
    ];
    let substrates = vec![
        SurfaceDomain::Lithic,
        SurfaceDomain::Cryospheric,
        SurfaceDomain::Lithic,
        SurfaceDomain::Lithic,
        SurfaceDomain::Hydrospheric,
        SurfaceDomain::Lithic,
    ];
    let neighbors = vec![
        vec![1, 2],
        vec![0, 3],
        vec![0, 3],
        vec![1, 2, 4],
        vec![3, 5],
        vec![4],
    ];
    let sovereigns = vec![Some(OrganisationId(0)); 6];

    // Rail prefers Lithic node 2 over slightly shorter Cryospheric node 1 due to Cryospheric penalty,
    // and crosses Hydrospheric node 4 as subsea fallback to reach island 5.
    let rail = route_corridor_astar_on_graph(
        BODY, &pos, &substrates, &neighbors, &sovereigns, &[], EARTH_RADIUS_KM,
        TransportMode::Rail, 0, 5, 900.0,
    )
    .expect("rail route with subsea fallback");
    assert_eq!(rail.path, vec![nid(0), nid(2), nid(3), nid(4), nid(5)]);
    assert_eq!(rail.delay_days, (rail.distance_km / 900.0).ceil() as u32);

    // AirCargo emits compact geodesic [origin, dest] with exact great-circle distance.
    let air = route_corridor_astar_on_graph(
        BODY, &pos, &substrates, &neighbors, &sovereigns, &[], EARTH_RADIUS_KM,
        TransportMode::AirCargo, 0, 5, 8_000.0,
    )
    .expect("air cargo geodesic");
    assert_eq!(air.path, vec![nid(0), nid(5)]);
    let expected_gc = great_circle_distance_km(pos[0], pos[5], EARTH_RADIUS_KM);
    assert!((air.distance_km - expected_gc).abs() <= 1.0e-9);
    assert!(air.delay_days <= 1);
}

#[test]
fn logistics_step_telemetry_records_feeder_and_zero_delay_corridor_flows() {
    let p0 = unit_from_lat_lon(0.0, 0.0);
    let p1 = unit_from_lat_lon(0.0, 2.0);
    let mut world = build_simulation_world(vec![make_earth_body(2)]);
    let mut s0 = StockpileGrid::boxed_default();
    let mut s1 = StockpileGrid::boxed_default();
    let ore = CommodityId::new(ResourceCategory::Ore, CommodityTier::T1);
    let fuel_t2 = CommodityId::new(ResourceCategory::Fuel, CommodityTier::T2);
    let fuel_t3 = CommodityId::new(ResourceCategory::Fuel, CommodityTier::T3);
    set_cell(&mut s0, ore, 900.0, 1_000.0, 500.0);
    set_cell(&mut s0, fuel_t2, 100.0, 1_000.0, 500.0);
    set_cell(&mut s0, fuel_t3, 100.0, 1_000.0, 500.0);
    set_cell(&mut s1, ore, 50.0, 1_000.0, 500.0);
    s0.get_mut(ore).potential_spot = 40.0;
    s1.get_mut(ore).potential_spot = 200.0;
    s0.get_mut(ore).potential_pipeline = 40.0;
    s1.get_mut(ore).potential_pipeline = 200.0;

    let dist = great_circle_distance_km(p0, p1, EARTH_RADIUS_KM);
    spawn_surface_node(&mut world, 0, p0, SurfaceDomain::Lithic, &[(1, p1)], Some(OrganisationId(0)), s0);
    spawn_surface_node(&mut world, 1, p1, SurfaceDomain::Lithic, &[(0, p0)], Some(OrganisationId(0)), s1);

    let mut graph = SurfaceLogisticsGraph::default();
    graph.insert_corridor(TransportCorridor {
        id: CorridorId(10),
        mode: TransportMode::AirCargo,
        origin: nid(0),
        destination: nid(1),
        path: vec![nid(0), nid(1)],
        distance_km: dist,
        capacity_kt_day: 25.0,
        conductance_k: 1.0,
        delay_days: 0,
        transit_orgs: smallvec![OrganisationId(0)],
        chokepoints_crossed: SmallVec::new(),
        in_transit: VecDeque::new(),
    });
    graph.insert_corridor(TransportCorridor {
        id: CorridorId(11),
        mode: TransportMode::Rail,
        origin: nid(0),
        destination: nid(1),
        path: vec![nid(0), nid(1)],
        distance_km: dist,
        capacity_kt_day: 30.0,
        conductance_k: 1.0,
        delay_days: 2,
        transit_orgs: smallvec![OrganisationId(0)],
        chokepoints_crossed: SmallVec::new(),
        in_transit: VecDeque::new(),
    });
    world.insert_resource(graph);
    let mut cfg = LogisticsSolverConfig::default();
    cfg.has_implicit_local_feeder.insert(BODY, true);
    world.insert_resource(cfg);

    let summary = step_daily_logistics(&mut world).expect("telemetry logistics step");
    let telem = world
        .get_resource::<sim_core::LogisticsStepTelemetry>()
        .expect("LogisticsStepTelemetry resource");
    assert_eq!(telem.day, 0);

    let feeder_sum: f64 = telem.feeder_flows.iter().map(|f| f.mass_kt).sum();
    let air_sum: f64 = telem
        .corridor_daily_flows
        .iter()
        .filter(|f| f.corridor_id == CorridorId(10))
        .map(|f| f.mass_kt)
        .sum();
    let rail_sum: f64 = telem
        .corridor_daily_flows
        .iter()
        .filter(|f| f.corridor_id == CorridorId(11))
        .map(|f| f.mass_kt)
        .sum();
    assert!((feeder_sum - summary.local_feeder_kt).abs() <= 1.0e-9);
    assert!((air_sum - summary.air_cargo_kt).abs() <= 1.0e-9);
    assert!((rail_sum - summary.rail_kt).abs() <= 1.0e-9);
    assert!(feeder_sum > 0.0 && air_sum > 0.0 && rail_sum > 0.0);
}
