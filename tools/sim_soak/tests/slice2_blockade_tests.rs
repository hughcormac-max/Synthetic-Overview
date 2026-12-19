#![forbid(unsafe_code)]

//! Automated Slice 2 chokepoint blockade integration tests for `micro-earth` and `earth-32k`:
//! 1. Suez Canal closure -> deterministic reroute (Cape of Good Hope on earth-32k) with
//!    strictly greater distance & delay, zero Suez crossings, 100% cargo preservation, and
//!    `<= 1e-6 kt` global mass conservation through arrival.
//! 2. Strait of Hormuz closure -> sparse `StalledCargo`, positive `ScalarFleetPool` lock,
//!    zero Tier 0 ocean node ECS promotion, and clean reopen resume with lock returning to `0.0`.

use std::path::Path;

use bevy_ecs::prelude::World;
use sim_core::{
    CargoBatch, ChokepointId, ChokepointStatus, ClassCFleetKind, CommodityId, CommodityTier,
    CorridorId, FleetPoolId, LogisticsSolverConfig, NodeEconomy, NodeEnvironment, NodeSociety,
    NodeSpatial, OrganisationId, ResourceCategory, ScalarFleetPool, SurfaceDomain,
    SurfaceLogisticsGraph, SurfaceNodeId, TransportMode, TrialStage, set_chokepoint_status,
    step_daily_logistics,
};
use sim_data::{
    BalanceCatalog, build_and_hydrate_micro_earth, hydrate_earth_32k_world, load_earth_32k_bundle,
};

fn hydrate_micro_earth() -> World {
    build_and_hydrate_micro_earth(TrialStage::Trial1a)
        .expect("hydrate micro-earth")
        .1
}

fn hydrate_earth_32k() -> World {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/seeds");
    let bundle = load_earth_32k_bundle(
        &base.join("earth_32000.soseed"),
        &base.join("earth_32000_trial1.soworld"),
        &base.join("earth_countries.ron"),
    )
    .expect("load earth-32k seed bundle");
    let catalog = BalanceCatalog::load_embedded(TrialStage::Trial1a).expect("embedded catalog");
    hydrate_earth_32k_world(&bundle, &catalog).expect("hydrate earth-32k")
}

fn total_world_mass_kt(world: &mut World) -> f64 {
    let (mut sum, mut comp) = (0.0_f64, 0.0_f64);
    let mut add = |v: f64| {
        let t = sum + v;
        comp += if sum.abs() >= v.abs() { (sum - t) + v } else { (v - t) + sum };
        sum = t;
    };
    for econ in world.query::<&NodeEconomy>().iter(world) {
        for cell in econ.stockpiles.cells.iter().flatten() {
            add(cell.current_kt);
        }
    }
    if let Some(graph) = world.get_resource::<SurfaceLogisticsGraph>() {
        for (_, b) in graph.corridors.iter().flat_map(|c| c.in_transit.iter()) {
            add(b.mass_kt);
        }
        for b in graph.stalled_cargo.values().flat_map(|e| e.batches.iter()) {
            add(b.mass_kt);
        }
    }
    sum + comp
}

fn find_chokepoint_and_corridor(world: &World, slug: &str) -> (ChokepointId, CorridorId) {
    let graph = world.resource::<SurfaceLogisticsGraph>();
    let cp = graph
        .chokepoints
        .iter()
        .find(|c| c.slug == slug)
        .unwrap_or_else(|| panic!("missing chokepoint '{slug}'"));
    let corridor = graph
        .corridors
        .iter()
        .find(|c| c.mode == TransportMode::Maritime && c.chokepoints_crossed.contains(&cp.id))
        .unwrap_or_else(|| panic!("no maritime corridor crosses '{slug}'"));
    (cp.id, corridor.id)
}

fn merchant_fleet_pool_id(world: &mut World) -> FleetPoolId {
    world
        .query::<&ScalarFleetPool>()
        .iter(world)
        .find(|p| p.kind == ClassCFleetKind::MerchantFleetPool)
        .expect("missing MerchantFleetPool")
        .id
}

fn fleet_locked_kt_km_day(world: &mut World, pool_id: FleetPoolId) -> f64 {
    world
        .query::<&ScalarFleetPool>()
        .iter(world)
        .find(|p| p.id == pool_id)
        .expect("missing fleet pool")
        .locked_by_stalled_kt_km_day
}

fn count_hydrospheric_societies(world: &mut World) -> (usize, usize) {
    let mut total_soc = 0usize;
    let mut hydro_soc = 0usize;
    for (env, _) in world.query::<(&NodeEnvironment, &NodeSociety)>().iter(world) {
        total_soc += 1;
        if env.substrate == SurfaceDomain::Hydrospheric {
            hydro_soc += 1;
        }
    }
    (total_soc, hydro_soc)
}

fn pick_batch_commodity_and_mass(world: &mut World, dest: SurfaceNodeId) -> (CommodityId, f64) {
    let candidates = [
        CommodityId::new(ResourceCategory::Ore, CommodityTier::T1),
        CommodityId::new(ResourceCategory::Crop, CommodityTier::T1),
        CommodityId::new(ResourceCategory::Metal, CommodityTier::T1),
        CommodityId::new(ResourceCategory::Fuel, CommodityTier::T1),
    ];
    for (spatial, econ) in world.query::<(&NodeSpatial, &NodeEconomy)>().iter(world) {
        if spatial.id == dest {
            for cid in candidates {
                let cell = econ.stockpiles.get(cid);
                let headroom = (cell.max_cap_kt - cell.current_kt - cell.incoming_in_transit_kt).max(0.0);
                if headroom >= 1.0 {
                    return (cid, headroom.min(25.0) * 0.5);
                }
            }
        }
    }
    (CommodityId::new(ResourceCategory::Ore, CommodityTier::T1), 5.0)
}

fn seed_cargo_on_corridor(
    world: &mut World,
    corridor_id: CorridorId,
    pool_id: FleetPoolId,
    current_day: u64,
) -> (f64, u32) {
    let (origin, dest, delay_days) = {
        let g = world.resource::<SurfaceLogisticsGraph>();
        let c = g.corridors.iter().find(|c| c.id == corridor_id).unwrap();
        (c.origin, c.destination, c.delay_days)
    };
    let (commodity, mass_kt) = pick_batch_commodity_and_mass(world, dest);
    let batch = CargoBatch {
        commodity,
        mass_kt,
        origin_node: origin,
        owner_org: OrganisationId(1),
        fleet_pool_id: Some(pool_id),
        locked_fleet_kt_km_day: 0.0,
    };
    {
        let mut g = world.resource_mut::<SurfaceLogisticsGraph>();
        let c = g.corridors.iter_mut().find(|c| c.id == corridor_id).unwrap();
        c.in_transit.push_back((current_day.saturating_add(u64::from(delay_days.max(1))), batch));
    }
    for (spatial, mut econ) in world.query::<(&NodeSpatial, &mut NodeEconomy)>().iter_mut(world) {
        if spatial.id == dest {
            econ.stockpiles.get_mut(commodity).incoming_in_transit_kt += mass_kt;
            break;
        }
    }
    (mass_kt, delay_days)
}

fn min_path_latitude_deg(world: &mut World, path: &[SurfaceNodeId]) -> f64 {
    world
        .query::<&NodeSpatial>()
        .iter(world)
        .filter(|s| path.contains(&s.id))
        .map(|s| f64::from(s.lat_deg))
        .fold(f64::INFINITY, f64::min)
}

fn step_and_assert_mass_conserved(world: &mut World, days: u32, initial_mass_kt: f64, slug: &str) {
    let (mut fuel_burned, mut pipe_loss) = (0.0_f64, 0.0_f64);
    for _ in 0..=days {
        let s = step_daily_logistics(world).expect("step daily logistics");
        fuel_burned += s.total_fuel_burned_kt;
        pipe_loss += s.total_pipeline_loss_kt;
    }
    let residual = ((total_world_mass_kt(world) - initial_mass_kt) - (-fuel_burned - pipe_loss)).abs();
    assert!(residual <= 1.0e-6, "{slug}: global mass residual {residual:.3e} kt > 1e-6 kt");
    for econ in world.query::<&NodeEconomy>().iter(world) {
        econ.stockpiles.validate_invariants().expect("stockpile invariants");
    }
}

fn run_suez_reroute_scenario(mut world: World, slug: &str, expect_cape_south: bool) {
    let (suez_id, corridor_id) = find_chokepoint_and_corridor(&world, slug);
    let pool_id = merchant_fleet_pool_id(&mut world);
    let current_day = world.resource::<LogisticsSolverConfig>().current_day;
    let (seeded_mass_kt, old_delay) = seed_cargo_on_corridor(&mut world, corridor_id, pool_id, current_day);
    let (old_dist_km, old_path) = {
        let g = world.resource::<SurfaceLogisticsGraph>();
        let c = g.corridors.iter().find(|c| c.id == corridor_id).unwrap();
        (c.distance_km, c.path.clone())
    };
    let initial_mass_kt = total_world_mass_kt(&mut world);

    let evt = set_chokepoint_status(&mut world, suez_id, ChokepointStatus::Closed, current_day)
        .expect("close suez");
    assert!(evt.corridors_rerouted >= 1, "{slug}: expected rerouted corridor");

    let (new_dist_km, new_delay, new_path, crosses_suez, in_transit_mass) = {
        let g = world.resource::<SurfaceLogisticsGraph>();
        let c = g.corridors.iter().find(|c| c.id == corridor_id).unwrap();
        let m: f64 = c.in_transit.iter().map(|(_, b)| b.mass_kt).sum();
        (c.distance_km, c.delay_days, c.path.clone(), c.chokepoints_crossed.contains(&suez_id), m)
    };
    assert!(new_dist_km > old_dist_km, "{slug}: distance must increase ({old_dist_km} -> {new_dist_km})");
    assert!(new_delay > old_delay, "{slug}: delay must increase ({old_delay} -> {new_delay})");
    assert!(!crosses_suez, "{slug}: rerouted corridor still crosses Suez");
    assert!((in_transit_mass - seeded_mass_kt).abs() <= 1.0e-9, "{slug}: cargo mass mismatch");
    if expect_cape_south {
        let old_lat = min_path_latitude_deg(&mut world, &old_path);
        let new_lat = min_path_latitude_deg(&mut world, &new_path);
        assert!(new_lat < -20.0 && new_lat < old_lat, "{slug}: expected Cape detour ({old_lat:.2} -> {new_lat:.2})");
    }
    assert!((total_world_mass_kt(&mut world) - initial_mass_kt).abs() <= 1.0e-9, "{slug}: close mass drift");

    let reopen_day = world.resource::<LogisticsSolverConfig>().current_day;
    set_chokepoint_status(&mut world, suez_id, ChokepointStatus::Open, reopen_day).expect("reopen suez");
    step_and_assert_mass_conserved(&mut world, new_delay + 2, initial_mass_kt, slug);
}

fn run_hormuz_stall_resume_scenario(mut world: World, slug: &str) {
    let (hormuz_id, corridor_id) = find_chokepoint_and_corridor(&world, slug);
    let pool_id = merchant_fleet_pool_id(&mut world);
    let current_day = world.resource::<LogisticsSolverConfig>().current_day;
    let (seeded_mass_kt, delay_days) = seed_cargo_on_corridor(&mut world, corridor_id, pool_id, current_day);
    let (soc_before, hydro_before) = count_hydrospheric_societies(&mut world);
    let initial_mass_kt = total_world_mass_kt(&mut world);

    let evt = set_chokepoint_status(&mut world, hormuz_id, ChokepointStatus::Closed, current_day)
        .expect("close hormuz");
    assert!(evt.corridors_stalled >= 1, "{slug}: expected stalled corridor");

    let g = world.resource::<SurfaceLogisticsGraph>();
    assert!(!g.stalled_cargo.is_empty(), "{slug}: expected non-empty stalled_cargo");
    let stalled_mass: f64 = g.stalled_cargo.values().flat_map(|e| e.batches.iter()).map(|b| b.mass_kt).sum();
    assert!((stalled_mass - seeded_mass_kt).abs() <= 1.0e-9, "{slug}: stalled mass mismatch");
    assert!(fleet_locked_kt_km_day(&mut world, pool_id) > 0.0, "{slug}: expected fleet lock > 0");
    assert_eq!(count_hydrospheric_societies(&mut world), (soc_before, hydro_before), "{slug}: Tier 0 ocean promoted");
    assert!((total_world_mass_kt(&mut world) - initial_mass_kt).abs() <= 1.0e-9, "{slug}: stall mass drift");

    let reopen_day = world.resource::<LogisticsSolverConfig>().current_day;
    set_chokepoint_status(&mut world, hormuz_id, ChokepointStatus::Open, reopen_day).expect("reopen hormuz");
    step_and_assert_mass_conserved(&mut world, delay_days + 2, initial_mass_kt, slug);
    assert!(world.resource::<SurfaceLogisticsGraph>().stalled_cargo.is_empty(), "{slug}: stalled_cargo not cleared");
    assert!(fleet_locked_kt_km_day(&mut world, pool_id).abs() <= 1.0e-9, "{slug}: fleet lock did not return to 0");
}

#[test]
fn micro_earth_suez_closure_reroutes_and_conserves_mass() {
    run_suez_reroute_scenario(hydrate_micro_earth(), "micro_suez", false);
}

#[test]
fn micro_earth_hormuz_closure_stalls_locks_fleet_and_resumes_cleanly() {
    run_hormuz_stall_resume_scenario(hydrate_micro_earth(), "micro_hormuz");
}

#[test]
fn earth_32k_suez_closure_reroutes_via_cape_of_good_hope_and_conserves_mass() {
    run_suez_reroute_scenario(hydrate_earth_32k(), "suez_canal", true);
}

#[test]
fn earth_32k_hormuz_closure_stalls_locks_fleet_and_resumes_cleanly() {
    run_hormuz_stall_resume_scenario(hydrate_earth_32k(), "strait_of_hormuz");
}
