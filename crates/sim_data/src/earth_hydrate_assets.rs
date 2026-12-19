//! Balanced `AssetStack` seeding across all 21 Class A archetypes, power/compute pre-sizing,
//! hub-scaled `StockpileGrid` provisioning, and regional `UtilityNetworkGraph` construction.

use std::collections::HashSet;

use bevy_ecs::prelude::{Entity, World};
use glam::DVec3;
use sim_core::{
    ActorId, AssetPresetId, AssetStack, AssetStackId, AssetStackKey, ClassAArchetype,
    CommsCorridorEdge, CommsLayer, CorridorId, EARTH_RADIUS_KM, NodeEconomy, OrganisationId,
    PowerCorridorEdge, SurfaceDomain, SurfaceNodeId, TerminalTier, UtilityNetworkGraph,
    great_circle_distance_km,
};
use smallvec::smallvec;

use crate::balance::BalanceCatalog;
use crate::earth_hydrate::Earth32kSeedBundle;
use crate::earth_hydrate_roles::{EarthPresets, plan_node_role_stacks};
use crate::logistics_seed::{
    hub_buffer_multiplier, seed_balanced_stockpiles, sum_power_and_compute_demand,
};
use crate::solar_system::EARTH_ID;
use crate::world_seed::NO_SOVEREIGN_COUNTRY;

pub(crate) fn hydrate_earth_asset_stacks(
    world: &mut World,
    bundle: &Earth32kSeedBundle,
    catalog: &BalanceCatalog,
    voronoi: &[Vec<u32>],
    hub_tiers: &[TerminalTier],
    entities: &[Entity],
) {
    let ids = EarthPresets::from_catalog(catalog);
    let mut next_stack = 0u32;
    let mut planned = Vec::with_capacity(32);
    let mut demand_buf = Vec::with_capacity(32);
    let mut seen_archetypes: HashSet<ClassAArchetype> = HashSet::new();
    let mut fallback_node: Option<(usize, OrganisationId)> = None;

    for (idx, &entity) in entities.iter().enumerate() {
        let geo = bundle.earth_seed.records[idx];
        let wrec = bundle.world_seed.records[idx];
        if geo.substrate != SurfaceDomain::Lithic || wrec.population == 0 {
            continue;
        }
        let owner = resolve_owner(wrec.sovereign_country_idx, bundle.countries.countries.len());
        if fallback_node.is_none() || hub_tiers[idx] == TerminalTier::MegaportGateway {
            fallback_node = Some((idx, owner));
        }
        let is_coastal = voronoi[idx]
            .iter()
            .any(|&v| bundle.earth_seed.records[v as usize].substrate == SurfaceDomain::Hydrospheric);
        let tier = hub_tiers[idx];
        let hub_mult = hub_buffer_multiplier(tier, catalog);

        plan_node_role_stacks(idx, &wrec, tier, is_coastal, &ids, &mut planned);
        demand_buf.clear();
        for s in &planned {
            demand_buf.push((s.preset_id, s.count));
            seen_archetypes.insert(s.archetype);
        }

        let node_id = SurfaceNodeId { body_id: EARTH_ID, node_index: idx as u32 };
        let mut spawned_ids = Vec::with_capacity(planned.len() + 8);
        for s in &planned {
            spawn_one(
                world, &mut next_stack, &mut spawned_ids, node_id, s.archetype, s.preset_id,
                owner, s.count, 0.0, s.is_network_gateway,
            );
        }

        let mut fuel_needs = [0.0_f64; 4]; // [Coal T1, Oil T2, Gas Vol2, Nuclear T4]
        seed_sized_utilities(
            world, node_id, owner, wrec.population, wrec.local_insolation_factor,
            wrec.wind_capacity_factor, wrec.hydro_potential, wrec.geothermal_kinetic_potential,
            wrec.deposit_grades[8], tier, &ids, catalog, &demand_buf,
            &mut next_stack, &mut spawned_ids, &mut fuel_needs, &mut seen_archetypes,
        );

        if let Some(mut econ) = world.get_mut::<NodeEconomy>(entity) {
            econ.assets = spawned_ids;
            econ.local_logistics_throughput = (100.0 * hub_mult) as f32;
            seed_balanced_stockpiles(
                &mut econ, catalog, hub_mult, wrec.population, idx as u64, &fuel_needs,
            );
        }
    }

    ensure_all_archetypes_present(
        world, entities, catalog, &ids, fallback_node, &mut next_stack, &mut seen_archetypes,
    );
}

fn resolve_owner(country_idx: u16, count: usize) -> OrganisationId {
    if country_idx != NO_SOVEREIGN_COUNTRY && usize::from(country_idx) < count {
        OrganisationId(u32::from(country_idx))
    } else {
        OrganisationId(0)
    }
}

#[allow(clippy::too_many_arguments)]
fn seed_sized_utilities(
    world: &mut World,
    node_id: SurfaceNodeId,
    owner: OrganisationId,
    pop: u64,
    insolation: f32,
    wind_cf: f32,
    hydro_pot: f32,
    geo_pot: f32,
    coal_grade: f32,
    tier: TerminalTier,
    ids: &EarthPresets,
    catalog: &BalanceCatalog,
    role_stacks: &[(AssetPresetId, u32)],
    next_id: &mut u32,
    out_ids: &mut Vec<AssetStackId>,
    fuel_needs: &mut [f64; 4],
    seen: &mut HashSet<ClassAArchetype>,
) {
    let (mut peak_gw, compute_deficit) = sum_power_and_compute_demand(role_stacks, catalog);

    // 1. Size ComputeNode stacks first so every node covers its own compute deficit cleanly.
    let dc_export = 92.0_f64; // datacenter_t3: 100 gen - 8 self load
    let min_dc = if compute_deficit > 0.0 {
        (compute_deficit * 1.25 / dc_export).ceil() as u32
    } else {
        0
    };
    let base_dc = if pop >= 1_000_000 { (pop / 2_000_000).clamp(1, 8) as u32 } else { 0 };
    let dc_cnt = min_dc.max(base_dc).clamp(0, 64);
    if dc_cnt > 0 {
        spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::ComputeNode, ids.datacenter_t3, owner, dc_cnt, 0.0, true);
        seen.insert(ClassAArchetype::ComputeNode);
        peak_gw += f64::from(dc_cnt) * 0.10;
    }
    if tier == TerminalTier::MegaportGateway
        && let Some(sc_id) = ids.supercomputer_t4
    {
        spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::ComputeNode, sc_id, owner, 1, 0.0, true);
        peak_gw += 0.40;
    }

    // 2. Include small auxiliary margin for thermal power plants and renewables.
    let sized_gw = (peak_gw * 1.10).max(0.10);

    // 3. Renewable generation + energy storage.
    if insolation >= 0.40 {
        let solar_cnt = ((sized_gw * 0.90) / 0.50).ceil().clamp(1.0, 60.0) as u32;
        spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::PowerPlant, ids.solar, owner, solar_cnt, 0.0, false);
        seen.insert(ClassAArchetype::PowerPlant);
    }
    if wind_cf >= 0.25 {
        let wind_cnt = ((sized_gw * 0.45) / 0.50).ceil().clamp(1.0, 30.0) as u32;
        spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::PowerPlant, ids.wind, owner, wind_cnt, 0.0, false);
        seen.insert(ClassAArchetype::PowerPlant);
    }
    if hydro_pot >= 0.45 && tier != TerminalTier::Regional {
        spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::PowerPlant, ids.hydro, owner, 1, 0.0, false);
        spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::EnergyStorage, ids.pumped_hydro, owner, 1, 6.0, false);
        seen.insert(ClassAArchetype::EnergyStorage);
    }
    if geo_pot >= 0.55 && tier == TerminalTier::MegaportGateway {
        spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::PowerPlant, ids.geo, owner, 1, 0.0, false);
    }

    let batt_cnt = (sized_gw / 0.25).ceil().clamp(1.0, 60.0) as u32;
    spawn_one(
        world, next_id, out_ids, node_id, ClassAArchetype::EnergyStorage, ids.battery,
        owner, batt_cnt, f64::from(batt_cnt) * 0.75, false,
    );
    seen.insert(ClassAArchetype::EnergyStorage);

    // 4. Dispatchable thermal backup covering 100% of peak demand + plant auxiliary load.
    if pop < 50_000 && tier == TerminalTier::Regional {
        let oil_cnt = (sized_gw * 1.35 / 0.50).ceil().clamp(1.0, 24.0) as u32;
        spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::PowerPlant, ids.oil, owner, oil_cnt, 0.0, false);
        fuel_needs[1] += f64::from(oil_cnt) * 0.50;
    } else if coal_grade > 0.75 {
        let coal_cnt = (sized_gw * 1.35 / 1.00).ceil().clamp(1.0, 48.0) as u32;
        spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::PowerPlant, ids.coal, owner, coal_cnt, 0.0, false);
        fuel_needs[0] += f64::from(coal_cnt) * 1.00;
    } else {
        let gas_cnt = (sized_gw * 1.35 / 1.00).ceil().clamp(1.0, 48.0) as u32;
        spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::PowerPlant, ids.gas, owner, gas_cnt, 0.0, false);
        fuel_needs[2] += f64::from(gas_cnt) * 1.00;
    }
    seen.insert(ClassAArchetype::PowerPlant);

    if let Some(nuc_id) = ids.nuclear
        && (pop >= 5_000_000 || tier == TerminalTier::MegaportGateway)
    {
        spawn_one(world, next_id, out_ids, node_id, ClassAArchetype::PowerPlant, nuc_id, owner, 1, 0.0, false);
        fuel_needs[3] += 1.50;
    }
}

fn ensure_all_archetypes_present(
    world: &mut World,
    entities: &[Entity],
    catalog: &BalanceCatalog,
    ids: &EarthPresets,
    fallback: Option<(usize, OrganisationId)>,
    next_id: &mut u32,
    seen: &mut HashSet<ClassAArchetype>,
) {
    let Some((idx, owner)) = fallback else {
        return;
    };
    let node_id = SurfaceNodeId { body_id: EARTH_ID, node_index: idx as u32 };
    let mut added = Vec::new();
    for arch in ClassAArchetype::ALL {
        if seen.contains(&arch) {
            continue;
        }
        let preset_id = catalog
            .presets
            .iter()
            .find(|p| p.archetype == arch)
            .map_or(ids.warehouse, |p| p.id);
        let gw = matches!(
            arch,
            ClassAArchetype::CommsHub
                | ClassAArchetype::ComputeNode
                | ClassAArchetype::CivicAdmin
                | ClassAArchetype::FinancialHub
        );
        spawn_one(world, next_id, &mut added, node_id, arch, preset_id, owner, 1, 0.0, gw);
        seen.insert(arch);
    }
    if !added.is_empty()
        && let Some(mut econ) = world.get_mut::<NodeEconomy>(entities[idx])
    {
        econ.assets.extend(added);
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
        equipment_stock: if archetype == ClassAArchetype::MilitaryBase { 50.0 } else { 0.0 },
        equity_shares: smallvec![(ActorId::Organisation(owner), 1.0)],
        is_network_gateway,
        has_civil_kyc_registry: archetype == ClassAArchetype::CivicAdmin,
        has_kyc_banking: archetype == ClassAArchetype::FinancialHub,
    });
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
                capacity_gw: 50.0,
                operational: true,
            });
            next_pwr += 1;
            graph.comms_corridors.push(CommsCorridorEdge {
                id: CorridorId(next_comms),
                node_a,
                node_b,
                distance_km: dist,
                capacity_compute: 1_000.0,
                layer: CommsLayer::PublicWeb,
                operational: true,
            });
            next_comms += 1;
        }
    }
    graph
}
