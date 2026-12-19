//! Full 32,000-node Earth Trial-1 ECS world hydration from paired `SOEARTH1`,
//! `SOWORLD1`, and `earth_countries.ron` seeds plus validated `BalanceCatalog`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use bevy_ecs::prelude::World;
use glam::{DVec3, Vec3};
use sim_core::{
    AssetPresetId, CohortGrid, ConstructionQueue, CultureAffinityMatrix, DepositState,
    EARTH_RADIUS_KM, HouseholdCashPools, NodeDeposits, NodeEconomy, NodeEnvironment,
    NodeInfrastructure, NodeSociety, NodeSpatial, OrganisationId, StockpileGrid,
    SubOrgDivergenceState, SurfaceDomain, SurfaceNodeId, UtilityFuelSpec, UtilityPresetSpec,
    UtilitySolverConfig, build_node_spatial_neighbors, build_simulation_world,
    build_spherical_voronoi_neighbors, generate_fibonacci_lattice, rebuild_nation_org_rollups,
    step_ephemeris, unit_pos_to_lat_lon_deg,
};
use smallvec::{SmallVec, smallvec};

use crate::balance::{AssetPresetSpec, BalanceCatalog};
use crate::chokepoints::resolve_chokepoints;
use crate::earth_hydrate_assets::{build_utility_networks, hydrate_earth_asset_stacks};
use crate::earth_hydrate_logistics::{
    build_earth_logistics_graph, classify_earth_hubs, spawn_earth_fleet_pools,
};
use crate::earth_hydrate_orgs::{
    reassign_non_state_assets, reassign_non_state_fleets, spawn_earth_orgs,
};
use crate::earth_seed::{DataError, EarthSeed};
use crate::society_seed::{CREDIT_PER_USD, compute_node_household_cash};
use crate::solar_system::{EARTH_ID, first_pass_solar_system};
use crate::solver_configs::{
    build_default_operating_permits, build_economy_solver_config,
    build_governance_solver_config, build_logistics_solver_config, build_macro_solver_config,
    build_society_solver_config,
};
use crate::world_seed::{CountrySeedProfile, CountrySeedTable, EarthWorldSeed, NO_SOVEREIGN_COUNTRY};

/// Paired Earth 32k geographic, socio-resource, and country-table seeds.
#[derive(Debug, Clone)]
pub struct Earth32kSeedBundle {
    pub earth_seed: EarthSeed,
    pub world_seed: EarthWorldSeed,
    pub countries: CountrySeedTable,
}

/// Builds a pure `UtilitySolverConfig` resource from a validated `BalanceCatalog`.
pub fn build_utility_solver_config(catalog: &BalanceCatalog) -> UtilitySolverConfig {
    let fuel_specs = catalog
        .utilities
        .fuel_densities
        .iter()
        .map(|f| UtilityFuelSpec {
            source: f.source,
            fuel_commodity: f.fuel_commodity,
            gwh_e_per_kt: f.gwh_e_per_kt,
            thermal_efficiency: f.thermal_efficiency,
            requires_oxidizer: f.requires_oxidizer,
        })
        .collect();

    let presets: HashMap<AssetPresetId, UtilityPresetSpec> = catalog
        .presets
        .iter()
        .map(|p| (p.id, preset_to_utility_spec(p, catalog)))
        .collect();

    let mut has_ambient_oxidizer = HashMap::new();
    has_ambient_oxidizer.insert(EARTH_ID, true);

    UtilitySolverConfig {
        solar_constant_w_m2: catalog.utilities.solar_constant_w_m2,
        diurnal_urban_curve: catalog.utilities.diurnal_urban_curve,
        compute_idle_power_fraction: catalog.utilities.compute_idle_power_fraction,
        power_line_loss_per_1000km: catalog.utilities.power_line_loss_per_1000km,
        fuel_specs,
        presets,
        provider_contracts: HashMap::new(),
        public_web_firewalls: HashSet::new(),
        has_ambient_oxidizer,
    }
}

fn preset_to_utility_spec(p: &AssetPresetSpec, catalog: &BalanceCatalog) -> UtilityPresetSpec {
    let eta = match p.key.as_str() {
        "storage_battery_bank" => catalog.utilities.storage_battery_round_trip_eta,
        "storage_pumped_hydro" => catalog.utilities.storage_pumped_hydro_round_trip_eta,
        _ => 1.0,
    };
    UtilityPresetSpec {
        preset_id: p.id,
        archetype: p.archetype,
        output: p.output,
        output_rate: p.output_rate,
        power_draw_gw: p.power_draw_gw,
        power_priority: p.power_priority,
        applies_diurnal_curve: p.applies_diurnal_curve,
        local_compute_gen: p.local_compute_gen,
        local_compute_load: p.local_compute_load,
        exportable_compute: p.exportable_compute,
        power_source: p.power_source,
        ocean_adjacency_bonus: p.ocean_adjacency_bonus,
        storage_round_trip_eta: eta,
    }
}

/// Loads and validates `SOEARTH1`, `SOWORLD1`, and `earth_countries.ron` from disk.
pub fn load_earth_32k_bundle(
    earth_seed_path: &Path,
    world_seed_path: &Path,
    countries_path: &Path,
) -> Result<Earth32kSeedBundle, DataError> {
    let earth_seed = EarthSeed::read_from_path(earth_seed_path)?;
    let world_seed = EarthWorldSeed::read_from_path(world_seed_path)?;
    if earth_seed.node_count != world_seed.node_count {
        return Err(DataError::NodeCountMismatch {
            header: earth_seed.node_count,
            actual: world_seed.node_count as usize,
        });
    }
    let countries_src = fs::read_to_string(countries_path)?;
    let countries: CountrySeedTable = ron::from_str(&countries_src).map_err(|source| {
        DataError::RonParse {
            context: "earth_countries.ron",
            source,
        }
    })?;
    Ok(Earth32kSeedBundle {
        earth_seed,
        world_seed,
        countries,
    })
}

/// Hydrates a complete deterministic 32k Earth `bevy_ecs::World` with solar ephemeris,
/// spherical Voronoi topology, 13 chokepoints, country orgs, regional power/comms grids,
/// and balanced Slice 1 generation/storage/compute/urban stacks with 90-day fuel reserves.
pub fn hydrate_earth_32k_world(
    bundle: &Earth32kSeedBundle,
    catalog: &BalanceCatalog,
) -> Result<World, DataError> {
    let node_count = bundle.earth_seed.node_count;
    if bundle.world_seed.node_count != node_count
        || bundle.earth_seed.records.len() != node_count as usize
        || bundle.world_seed.records.len() != node_count as usize
    {
        return Err(DataError::NodeCountMismatch {
            header: node_count,
            actual: bundle.world_seed.records.len(),
        });
    }

    let mut world = build_simulation_world(first_pass_solar_system());
    step_ephemeris(&mut world, 0.0)?;
    world.insert_resource(CultureAffinityMatrix::identity(bundle.countries.countries.len()));
    world.insert_resource(build_utility_solver_config(catalog));
    world.insert_resource(build_economy_solver_config(catalog));
    world.insert_resource(ConstructionQueue::default());
    world.insert_resource(build_logistics_solver_config(catalog));

    let lattice = generate_fibonacci_lattice(node_count);
    let voronoi = build_spherical_voronoi_neighbors(&lattice);
    let spatial_neighbors = build_node_spatial_neighbors(EARTH_ID, EARTH_RADIUS_KM, &lattice);

    let (node_entities, country_home) =
        spawn_earth_nodes(&mut world, bundle, &lattice, spatial_neighbors)?;
    let org_roster = spawn_earth_orgs(&mut world, &bundle.countries, &country_home)?;
    let chokepoints = resolve_chokepoints(
        EARTH_ID,
        &bundle.earth_seed,
        Some(&voronoi),
        &catalog.chokepoints,
        250.0,
        |iso| org_roster.iso_map.get(iso).copied(),
    )?;

    let hub_tiers = classify_earth_hubs(bundle, &lattice, &voronoi);
    hydrate_earth_asset_stacks(&mut world, bundle, catalog, &voronoi, &hub_tiers, &node_entities);
    reassign_non_state_assets(&mut world, &org_roster);
    spawn_earth_fleet_pools(&mut world, bundle, &country_home);
    reassign_non_state_fleets(&mut world, &org_roster);
    let logistics = build_earth_logistics_graph(
        bundle, catalog, &lattice, &voronoi, &hub_tiers, chokepoints,
    );
    world.insert_resource(logistics);

    let networks = build_utility_networks(bundle, &lattice, &voronoi);
    world.insert_resource(networks);
    insert_slice3_resources(&mut world, catalog)?;
    Ok(world)
}

fn insert_slice3_resources(world: &mut World, catalog: &BalanceCatalog) -> Result<(), DataError> {
    world.insert_resource(build_society_solver_config(catalog));
    world.insert_resource(build_macro_solver_config(catalog));
    world.insert_resource(build_governance_solver_config(catalog));
    let permits = build_default_operating_permits(world);
    world.insert_resource(permits);
    world.insert_resource(SubOrgDivergenceState::default());
    rebuild_nation_org_rollups(world)?;
    Ok(())
}

fn spawn_earth_nodes(
    world: &mut World,
    bundle: &Earth32kSeedBundle,
    lattice: &[DVec3],
    neighbors: Vec<SmallVec<[(SurfaceNodeId, f32); 8]>>,
) -> Result<(Vec<bevy_ecs::prelude::Entity>, Vec<Option<u32>>), DataError> {
    let area_km2 = (4.0 * std::f64::consts::PI * EARTH_RADIUS_KM * EARTH_RADIUS_KM
        / f64::from(bundle.earth_seed.node_count.max(1))) as f32;
    let mut entities = Vec::with_capacity(lattice.len());
    let mut country_home = vec![None; bundle.countries.countries.len()];

    for (idx, (&pos, nbrs)) in lattice.iter().zip(neighbors).enumerate() {
        let geo = bundle.earth_seed.records[idx];
        let wrec = bundle.world_seed.records[idx];
        let (lat, lon) = unit_pos_to_lat_lon_deg(pos);
        let c_idx = wrec.sovereign_country_idx;
        let sov_org = if c_idx != NO_SOVEREIGN_COUNTRY && usize::from(c_idx) < country_home.len() {
            let slot = &mut country_home[usize::from(c_idx)];
            if slot.is_none() {
                *slot = Some(idx as u32);
            }
            Some(OrganisationId(u32::from(c_idx)))
        } else {
            None
        };
        let cohort = build_node_cohort(wrec.population, sov_org, &bundle.countries)?;
        let household_cash = sov_org.map_or(
            HouseholdCashPools { by_wealth_bucket: [0.0; 5] },
            |org| {
                let profile = &bundle.countries.countries[org.0 as usize];
                compute_node_household_cash(wrec.population, profile.gdp_per_capita_ppp, &profile.wealth)
            },
        );
        let culture = sov_org.map(|o| sim_core::CultureId(o.0 as u16));
        let entity = world
            .spawn((
                NodeSpatial {
                    id: SurfaceNodeId { body_id: EARTH_ID, node_index: idx as u32 },
                    unit_pos: Vec3::new(pos.x as f32, pos.y as f32, pos.z as f32),
                    lat_deg: lat as f32,
                    lon_deg: lon as f32,
                    area_km2,
                    neighbors: nbrs,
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
                build_deposits(&wrec.deposit_grades, geo.substrate),
                NodeInfrastructure::default(),
                NodeEconomy {
                    stockpiles: StockpileGrid::boxed_default(),
                    assets: Vec::new(),
                    local_logistics_throughput: if geo.substrate == SurfaceDomain::Lithic { 100.0 } else { 0.0 },
                    local_grp: (wrec.population as f64)
                        * sov_org.map_or(20_000.0, |o| {
                            bundle.countries.countries[o.0 as usize].gdp_per_capita_ppp.max(1_000.0)
                        })
                        * CREDIT_PER_USD,
                    life_support_fulfillment: 1.0,
                    consumer_fulfillment: 1.0,
                    household_cash,
                },
                NodeSociety {
                    sovereign_org_id: sov_org,
                    admin_status: wrec.admin_status,
                    primary_culture: culture,
                    culture_origins: culture
                        .map(|cid| smallvec![(cid, wrec.population)])
                        .unwrap_or_default(),
                    cohort,
                    local_inequality: 0.35,
                    local_cohesion: 0.65,
                    local_unrest: 0.10,
                    political_clout: 1.0,
                },
            ))
            .id();
        entities.push(entity);
    }
    Ok((entities, country_home))
}

fn build_node_cohort(
    pop: u64,
    sov_org: Option<OrganisationId>,
    countries: &CountrySeedTable,
) -> Result<Box<CohortGrid>, DataError> {
    if pop == 0 {
        return Ok(CohortGrid::boxed_zero());
    }
    let Some(org) = sov_org else {
        return Ok(CohortGrid::boxed_zero());
    };
    let profile: &CountrySeedProfile = &countries.countries[org.0 as usize];
    Ok(CohortGrid::seed_from_marginals_product(pop, &profile.marginals_as_slices())?)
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
