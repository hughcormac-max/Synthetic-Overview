//! Hydrates a `MicroEarthFixture` + `BalanceCatalog` into a valid `bevy_ecs::World`.

use bevy_ecs::prelude::{Entity, World};
use glam::Vec3;
use sim_core::{
    AdminStatus, AstroNode, BodyKind, BodyTier, CohortGrid, ConstructionQueue,
    CultureAffinityMatrix, CultureId, DepositState, HouseholdCashPools, KeplerianElements,
    NodeDeposits, NodeEconomy, NodeEnvironment, NodeInfrastructure, NodeSociety, NodeSpatial,
    OrganisationId, StockpileGrid, SubOrgDivergenceState, SurfaceDomain, SurfaceNodeId,
    build_simulation_world, rebuild_nation_org_rollups, step_ephemeris, unit_pos_to_lat_lon_deg,
};
use smallvec::{SmallVec, smallvec};

use crate::balance::BalanceCatalog;
use crate::earth_hydrate::build_utility_solver_config;
use crate::earth_seed::DataError;
use crate::logistics_seed::{hub_buffer_multiplier, seed_balanced_stockpiles};
use crate::micro_earth::MicroEarthFixture;
use crate::micro_earth::hydrate_entities::{
    insert_utility_networks, spawn_asset_stacks, spawn_organisations_and_agents,
};
use crate::micro_earth::hydrate_logistics::{
    classify_micro_hubs, insert_micro_logistics_graph, spawn_micro_fleet_pools,
};
use crate::micro_earth::topology::MICRO_EARTH_BODY_ID;
use crate::society_seed::{CREDIT_PER_USD, compute_node_household_cash};
use crate::solar_system::SUN_ID;
use crate::solver_configs::{
    build_default_operating_permits, build_economy_solver_config,
    build_governance_solver_config, build_logistics_solver_config, build_macro_solver_config,
    build_society_solver_config,
};
use crate::world_seed::NO_SOVEREIGN_COUNTRY;

/// Hydrates a complete deterministic `bevy_ecs::World` covering all `28` primitives,
/// `3` `CommsLayer`s, `5` `Organisation`s, `Agent`s, `SurfaceLogisticsGraph`,
/// `UtilitySolverConfig`, and `UtilityNetworkGraph`.
pub fn hydrate_micro_earth_world(
    fixture: &MicroEarthFixture,
    catalog: &BalanceCatalog,
) -> Result<World, DataError> {
    let mut world = build_simulation_world(vec![micro_sun_body(), micro_earth_body()]);
    step_ephemeris(&mut world, 0.0)?;
    world.insert_resource(CultureAffinityMatrix::identity(fixture.countries.countries.len()));

    let mut util_cfg = build_utility_solver_config(catalog);
    util_cfg.has_ambient_oxidizer.insert(MICRO_EARTH_BODY_ID, true);
    world.insert_resource(util_cfg);
    world.insert_resource(build_economy_solver_config(catalog));
    world.insert_resource(ConstructionQueue::default());
    world.insert_resource(build_logistics_solver_config(catalog));

    let (node_entities, land_indices) = spawn_surface_nodes(&mut world, fixture)?;
    spawn_organisations_and_agents(&mut world, fixture, &land_indices)?;
    let hub_tiers = classify_micro_hubs(fixture, &land_indices);
    let fuel_gw_by_node =
        spawn_asset_stacks(&mut world, fixture, catalog, &node_entities, &land_indices);
    for (idx, &entity) in node_entities.iter().enumerate() {
        let geo = fixture.earth_seed.records[idx];
        let wrec = fixture.world_seed.records[idx];
        if geo.substrate != SurfaceDomain::Lithic {
            continue;
        }
        let hub_mult = hub_buffer_multiplier(hub_tiers[idx], catalog);
        let fuel_gw = fuel_gw_by_node.get(&(idx as u32)).copied().unwrap_or([0.0; 4]);
        if let Some(mut econ) = world.get_mut::<NodeEconomy>(entity) {
            econ.local_logistics_throughput = (100.0 * hub_mult) as f32;
            seed_balanced_stockpiles(
                &mut econ, catalog, hub_mult, wrec.population, idx as u64, &fuel_gw,
            );
        }
    }
    spawn_micro_fleet_pools(&mut world);
    insert_micro_logistics_graph(&mut world, fixture, catalog, &land_indices);
    insert_utility_networks(&mut world, fixture, &land_indices);
    world.insert_resource(build_society_solver_config(catalog));
    world.insert_resource(build_macro_solver_config(catalog));
    world.insert_resource(build_governance_solver_config(catalog));
    let permits = build_default_operating_permits(&mut world);
    world.insert_resource(permits);
    world.insert_resource(SubOrgDivergenceState::default());
    rebuild_nation_org_rollups(&mut world)?;
    Ok(world)
}

fn micro_sun_body() -> AstroNode {
    AstroNode {
        id: SUN_ID,
        name: "Sun",
        kind: BodyKind::Star,
        tier: BodyTier::Star,
        parent_id: None,
        radius_km: 696_340.0,
        mass_kg: 1.988_5e30,
        axial_tilt_rad: 0.1265,
        rotation_period_sec: 2_192_832.0,
        node_count: 36_000,
        default_rgb: [255, 240, 210],
        orbit: None,
    }
}

fn micro_earth_body() -> AstroNode {
    AstroNode {
        id: MICRO_EARTH_BODY_ID,
        name: "Micro-Earth",
        kind: BodyKind::Planet,
        tier: BodyTier::Homeworld,
        parent_id: Some(SUN_ID),
        radius_km: 6_371.0,
        mass_kg: 5.972_2e24,
        axial_tilt_rad: 0.4091,
        rotation_period_sec: 86_164.1,
        node_count: crate::micro_earth::MICRO_EARTH_NODE_COUNT,
        default_rgb: [215, 222, 228],
        orbit: Some(KeplerianElements {
            semi_major_axis_km: 149_597_870.7,
            eccentricity: 0.0167,
            inclination_rad: 0.0,
            lon_asc_node_rad: 0.0,
            arg_periapsis_rad: 1.796,
            mean_anomaly_epoch_rad: 6.24,
            mu_parent_km3_s2: 1.327_124_400_18e11,
        }),
    }
}

fn spawn_surface_nodes(
    world: &mut World,
    fixture: &MicroEarthFixture,
) -> Result<(Vec<Entity>, [Vec<u32>; 3]), DataError> {
    let area_km2 = (4.0 * std::f64::consts::PI * 6_371.0 * 6_371.0
        / f64::from(fixture.earth_seed.node_count)) as f32;
    let mut node_entities = Vec::with_capacity(fixture.lattice.len());
    let mut country_land = [Vec::new(), Vec::new(), Vec::new()];

    for idx in 0..fixture.lattice.len() {
        let entity = spawn_one_surface_node(world, fixture, idx, area_km2, &mut country_land)?;
        node_entities.push(entity);
    }
    Ok((node_entities, country_land))
}

fn spawn_one_surface_node(
    world: &mut World,
    fixture: &MicroEarthFixture,
    idx: usize,
    area_km2: f32,
    country_land: &mut [Vec<u32>; 3],
) -> Result<Entity, DataError> {
    let pos = fixture.lattice[idx];
    let (lat, lon) = unit_pos_to_lat_lon_deg(pos);
    let geo = fixture.earth_seed.records[idx];
    let wrec = fixture.world_seed.records[idx];
    let node_id = SurfaceNodeId {
        body_id: MICRO_EARTH_BODY_ID,
        node_index: idx as u32,
    };

    let mut neighbors = SmallVec::new();
    for &nbr in &fixture.neighbors[idx] {
        let nbr_pos = fixture.lattice[nbr as usize];
        let dist = crate::chokepoints::geodesic_distance_km(pos, nbr_pos, 6_371.0) as f32;
        neighbors.push((
            SurfaceNodeId {
                body_id: MICRO_EARTH_BODY_ID,
                node_index: nbr,
            },
            dist,
        ));
    }

    let deposits = build_deposits(&wrec.deposit_grades, geo.substrate);
    let stockpiles = StockpileGrid::boxed_default();
    let cohort = if wrec.sovereign_country_idx == NO_SOVEREIGN_COUNTRY {
        CohortGrid::boxed_zero()
    } else {
        let c_idx = usize::from(wrec.sovereign_country_idx);
        country_land[c_idx].push(idx as u32);
        let profile = &fixture.countries.countries[c_idx];
        CohortGrid::seed_from_marginals_product(wrec.population, &profile.marginals_as_slices())?
    };

    let sov_org = (wrec.sovereign_country_idx != NO_SOVEREIGN_COUNTRY)
        .then(|| OrganisationId(u32::from(wrec.sovereign_country_idx)));
    let household_cash = sov_org.map_or(
        HouseholdCashPools { by_wealth_bucket: [0.0; 5] },
        |org| {
            let profile = &fixture.countries.countries[org.0 as usize];
            compute_node_household_cash(wrec.population, profile.gdp_per_capita_ppp, &profile.wealth)
        },
    );

    let entity = world
        .spawn((
            NodeSpatial {
                id: node_id,
                unit_pos: Vec3::new(pos.x as f32, pos.y as f32, pos.z as f32),
                lat_deg: lat as f32,
                lon_deg: lon as f32,
                area_km2,
                neighbors,
            },
            NodeEnvironment {
                substrate: geo.substrate,
                elevation_m: geo.elevation_m,
                ruggedness: geo.ruggedness,
                geo_rgb: geo.geo_rgb,
                land_fraction: geo.land_fraction,
                subsurface_shelter: 0.0,
                local_insolation_factor: wrec.local_insolation_factor,
                local_thermal_offset_k: 0.0,
                local_radiation_shielding: 1.0,
                geothermal_kinetic_potential: wrec.geothermal_kinetic_potential,
                wind_capacity_factor: wrec.wind_capacity_factor,
                hydro_potential: wrec.hydro_potential,
                biosphere_fertility: wrec.biosphere_fertility,
            },
            deposits,
            NodeInfrastructure::default(),
            NodeEconomy {
                stockpiles,
                assets: Vec::new(),
                local_logistics_throughput: if geo.substrate == SurfaceDomain::Lithic { 100.0 } else { 0.0 },
                local_grp: (wrec.population as f64) * 25_000.0 * CREDIT_PER_USD,
                life_support_fulfillment: 1.0,
                consumer_fulfillment: 1.0,
                household_cash,
            },
            NodeSociety {
                sovereign_org_id: sov_org,
                admin_status: AdminStatus::Core,
                primary_culture: sov_org.map(|o| CultureId(o.0 as u16)),
                culture_origins: sov_org
                    .map(|o| smallvec![(CultureId(o.0 as u16), wrec.population)])
                    .unwrap_or_default(),
                cohort,
                local_inequality: 0.32,
                local_cohesion: 0.65,
                local_unrest: 0.12,
                political_clout: 1.0,
            },
        ))
        .id();
    Ok(entity)
}

fn build_deposits(grades: &[f32; 9], substrate: SurfaceDomain) -> NodeDeposits {
    let scale = if substrate == SurfaceDomain::Lithic { 1.0e6 } else { 0.0 };
    let make = |g: f32| DepositState {
        proven_reserve_kt: f64::from(g) * scale,
        undiscovered_reserve_kt: f64::from(g) * scale * 0.5,
        richness_grade: g,
    };
    NodeDeposits {
        volatiles: [make(grades[0]), make(grades[1]), make(grades[2]), make(grades[3])],
        ores: [make(grades[4]), make(grades[5]), make(grades[6]), make(grades[7])],
        coal: make(grades[8]),
    }
}
