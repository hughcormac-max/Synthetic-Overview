//! Balanced Slice 1 `AssetStack` seeding, 90-day fuel reserve provisioning,
//! and regional `UtilityNetworkGraph` construction for 32k Earth hydration.

use bevy_ecs::prelude::{Entity, World};
use glam::DVec3;
use sim_core::{
    ActorId, AssetPresetId, AssetStack, AssetStackId, AssetStackKey, ClassAArchetype,
    CommsCorridorEdge, CommsLayer, CommodityId, CommodityTier, CorridorId, EARTH_RADIUS_KM,
    NodeEconomy, OrganisationId, PowerCorridorEdge, ResourceCategory, SurfaceDomain,
    SurfaceNodeId, TrialStage, UtilityNetworkGraph, great_circle_distance_km,
};
use smallvec::smallvec;

use crate::balance::BalanceCatalog;
use crate::earth_hydrate::Earth32kSeedBundle;
use crate::solar_system::EARTH_ID;
use crate::world_seed::NO_SOVEREIGN_COUNTRY;

struct PresetIds {
    solar: AssetPresetId,
    wind: AssetPresetId,
    coal: AssetPresetId,
    gas: AssetPresetId,
    oil: AssetPresetId,
    nuclear: Option<AssetPresetId>,
    battery: AssetPresetId,
    datacenter: AssetPresetId,
    housing: AssetPresetId,
    hospital: AssetPresetId,
    civic_admin: AssetPresetId,
}

impl PresetIds {
    fn from_catalog(catalog: &BalanceCatalog) -> Self {
        let req = |k: &str| catalog.preset_by_key(k).map_or(AssetPresetId(0), |p| p.id);
        Self {
            solar: req("power_solar_pv"),
            wind: req("power_wind"),
            coal: req("power_coal"),
            gas: req("power_gas_ccgt"),
            oil: req("power_oil_peaker"),
            nuclear: (catalog.stage == TrialStage::Trial1b)
                .then(|| catalog.preset_by_key("power_nuclear_fission").map(|p| p.id))
                .flatten(),
            battery: req("storage_battery_bank"),
            datacenter: req("compute_datacenter_t3"),
            housing: req("housing_urban_district"),
            hospital: req("civic_hospital"),
            civic_admin: req("civic_admin_ministry"),
        }
    }
}

pub(crate) fn hydrate_earth_asset_stacks(
    world: &mut World,
    bundle: &Earth32kSeedBundle,
    catalog: &BalanceCatalog,
    entities: &[Entity],
) {
    let ids = PresetIds::from_catalog(catalog);
    let mut next_stack = 0u32;

    for (idx, &entity) in entities.iter().enumerate() {
        let geo = bundle.earth_seed.records[idx];
        let wrec = bundle.world_seed.records[idx];
        if geo.substrate != SurfaceDomain::Lithic || wrec.population == 0 {
            continue;
        }
        let owner = if wrec.sovereign_country_idx != NO_SOVEREIGN_COUNTRY
            && usize::from(wrec.sovereign_country_idx) < bundle.countries.countries.len()
        {
            OrganisationId(u32::from(wrec.sovereign_country_idx))
        } else {
            OrganisationId(0)
        };
        let node_id = SurfaceNodeId { body_id: EARTH_ID, node_index: idx as u32 };
        let mut spawned_ids = Vec::new();
        let mut fuel_needs = [0.0_f64; 4]; // [Coal T1, Oil T2, Gas Vol2, Nuclear T4]

        seed_node_stacks(
            world,
            node_id,
            owner,
            wrec.population,
            wrec.local_insolation_factor,
            wrec.wind_capacity_factor,
            wrec.deposit_grades[8],
            &ids,
            &mut next_stack,
            &mut spawned_ids,
            &mut fuel_needs,
        );
        if let Some(mut econ) = world.get_mut::<NodeEconomy>(entity) {
            econ.assets = spawned_ids;
            provision_fuel_reserves(&mut econ, &fuel_needs);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn seed_node_stacks(
    world: &mut World,
    node_id: SurfaceNodeId,
    owner: OrganisationId,
    pop: u64,
    insolation: f32,
    wind_cf: f32,
    coal_grade: f32,
    ids: &PresetIds,
    next_id: &mut u32,
    out_ids: &mut Vec<AssetStackId>,
    fuel_needs: &mut [f64; 4],
) {
    let housing_cnt = pop.div_ceil(250_000).clamp(1, 40) as u32;
    let dc_cnt = if pop >= 1_000_000 { (pop / 2_000_000).clamp(1, 8) as u32 } else { 0 };
    let has_civic = pop >= 1_000_000;
    let peak_demand_gw = f64::from(housing_cnt) * 0.15
        + f64::from(dc_cnt) * 0.10
        + if has_civic { 0.065 } else { 0.0 };

    spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::Housing, ids.housing, owner, housing_cnt, 0.0, false);
    if insolation >= 0.40 {
        let solar_cnt = ((peak_demand_gw * 1.1) / 0.50).ceil().clamp(1.0, 40.0) as u32;
        spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::PowerPlant, ids.solar, owner, solar_cnt, 0.0, false);
    }
    if wind_cf >= 0.25 {
        let wind_cnt = ((peak_demand_gw * 0.5) / 0.50).ceil().clamp(1.0, 20.0) as u32;
        spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::PowerPlant, ids.wind, owner, wind_cnt, 0.0, false);
    }
    let batt_cnt = (peak_demand_gw / 0.25).ceil().clamp(1.0, 40.0) as u32;
    spawn_one(
        world, next_id, out_ids, node_id, ClassAArchetype::EnergyStorage, ids.battery,
        owner, batt_cnt, f64::from(batt_cnt) * 0.75, false,
    );

    if pop < 50_000 {
        let oil_cnt = 1u32;
        spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::PowerPlant, ids.oil, owner, oil_cnt, 0.0, false);
        fuel_needs[1] += f64::from(oil_cnt) * 0.50;
    } else if coal_grade > 0.75 {
        let coal_cnt = ((peak_demand_gw * 1.35) / 1.00).ceil().clamp(1.0, 24.0) as u32;
        spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::PowerPlant, ids.coal, owner, coal_cnt, 0.0, false);
        fuel_needs[0] += f64::from(coal_cnt) * 1.00;
    } else {
        let gas_cnt = ((peak_demand_gw * 1.35) / 1.00).ceil().clamp(1.0, 24.0) as u32;
        spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::PowerPlant, ids.gas, owner, gas_cnt, 0.0, false);
        fuel_needs[2] += f64::from(gas_cnt) * 1.00;
    }

    if let Some(nuc_id) = ids.nuclear
        && pop >= 5_000_000
    {
        spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::PowerPlant, nuc_id, owner, 1, 0.0, false);
        fuel_needs[3] += 1.50;
    }
    if has_civic {
        spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::Hospital, ids.hospital, owner, 1, 0.0, false);
        spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::CivicAdmin, ids.civic_admin, owner, 1, 0.0, true);
    }
    if dc_cnt > 0 {
        spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::ComputeNode, ids.datacenter, owner, dc_cnt, 0.0, true);
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_one(
    world: &mut World,
    next_id: &mut u32,
    out_ids: &mut Vec<AssetStackId>,
    node_id: SurfaceNodeId,
    archetype: ClassAArchetype,
    preset_id: AssetPresetId,
    owner: OrganisationId,
    count: u32,
    stored_energy_gwh: f64,
    is_network_gateway: bool,
) {
    let id = AssetStackId(*next_id);
    *next_id += 1;
    out_ids.push(id);
    world.spawn(AssetStack {
        id,
        key: AssetStackKey {
            node_id,
            archetype,
            preset_id,
            owner_org_id: owner,
            comms_layer: CommsLayer::PublicWeb,
        },
        count,
        avg_condition_health: 1.0,
        utilization: 0.70,
        power_fulfillment: 1.0,
        compute_fulfillment: 1.0,
        stored_energy_gwh,
        equipment_stock: 0.0,
        equity_shares: smallvec![(ActorId::Organisation(owner), 1.0)],
        is_network_gateway,
        has_civil_kyc_registry: archetype == ClassAArchetype::CivicAdmin,
        has_kyc_banking: false,
    });
}

fn provision_fuel_reserves(econ: &mut NodeEconomy, fuel_gw: &[f64; 4]) {
    // 90 days (2,160 hours) at rated output provides a 3x safety margin over 30-day soaks.
    let specs = [
        (ResourceCategory::Fuel, CommodityTier::T1, fuel_gw[0], 2.3),
        (ResourceCategory::Fuel, CommodityTier::T2, fuel_gw[1], 4.8),
        (ResourceCategory::Volatiles, CommodityTier::T2, fuel_gw[2], 8.0),
        (ResourceCategory::Fuel, CommodityTier::T4, fuel_gw[3], 400_000.0),
    ];
    for (cat, tier, gw, gwh_per_kt) in specs {
        if gw <= 0.0 {
            continue;
        }
        let reserve_kt = (gw * 2_160.0 / gwh_per_kt).max(0.05);
        let cell = econ.stockpiles.get_mut(CommodityId::new(cat, tier));
        cell.current_kt = reserve_kt;
        cell.target_buffer_kt = reserve_kt;
        cell.max_cap_kt = reserve_kt * 1.5;
    }
}

pub(crate) fn build_utility_networks(
    bundle: &Earth32kSeedBundle,
    lattice: &[DVec3],
    voronoi: &[Vec<u32>],
) -> UtilityNetworkGraph {
    let mut graph = UtilityNetworkGraph::default();
    let mut next_pwr = 0u32;
    let mut next_comms = 0u32;

    for (u, nbrs) in voronoi.iter().enumerate() {
        let wu = bundle.world_seed.records[u];
        if bundle.earth_seed.records[u].substrate != SurfaceDomain::Lithic
            || wu.population == 0
            || wu.sovereign_country_idx == NO_SOVEREIGN_COUNTRY
        {
            continue;
        }
        for &v in nbrs {
            if (v as usize) <= u {
                continue;
            }
            let wv = bundle.world_seed.records[v as usize];
            if bundle.earth_seed.records[v as usize].substrate != SurfaceDomain::Lithic
                || wv.population == 0
                || wv.sovereign_country_idx != wu.sovereign_country_idx
            {
                continue;
            }
            let dist = great_circle_distance_km(lattice[u], lattice[v as usize], EARTH_RADIUS_KM);
            if dist > 450.0 {
                continue;
            }
            let node_a = SurfaceNodeId { body_id: EARTH_ID, node_index: u as u32 };
            let node_b = SurfaceNodeId { body_id: EARTH_ID, node_index: v };
            graph.power_corridors.push(PowerCorridorEdge {
                id: CorridorId(next_pwr),
                node_a,
                node_b,
                distance_km: dist,
                capacity_gw: 25.0,
                operational: true,
            });
            next_pwr += 1;
            graph.comms_corridors.push(CommsCorridorEdge {
                id: CorridorId(next_comms),
                node_a,
                node_b,
                distance_km: dist,
                capacity_compute: 500.0,
                layer: CommsLayer::PublicWeb,
                operational: true,
            });
            next_comms += 1;
        }
    }
    graph
}
