//! Slice 1/2 balanced power/storage/compute/T4 seeding and regional `UtilityNetworkGraph`
//! wiring for the 320-node synthetic Micro-Earth fixture.

use std::collections::HashMap;

use bevy_ecs::prelude::{Entity, World};
use sim_core::{
    ActorId, AssetPresetId, AssetStack, AssetStackId, AssetStackKey, ClassAArchetype,
    CommsCorridorEdge, CommsLayer, CorridorId, EARTH_RADIUS_KM, NodeEconomy, OrganisationId,
    PowerCorridorEdge, PowerSourceKind, SurfaceNodeId, TrialStage, UtilityNetworkGraph,
    great_circle_distance_km, unit_pos_to_lat_lon_deg,
};
use smallvec::smallvec;

use crate::balance::BalanceCatalog;
use crate::logistics_seed::sum_power_and_compute_demand;
use crate::micro_earth::MicroEarthFixture;
use crate::micro_earth::topology::MICRO_EARTH_BODY_ID;

const MEGACORP_ORG_ID: OrganisationId = OrganisationId(3);

pub(super) fn is_isolated_island(fixture: &MicroEarthFixture, node_index: u32) -> bool {
    let (_, lon) = unit_pos_to_lat_lon_deg(fixture.lattice[node_index as usize]);
    lon < -120.0
}

pub(super) fn push_asset_id(world: &mut World, entity: Entity, stack_id: AssetStackId) {
    if let Some(mut econ) = world.get_mut::<NodeEconomy>(entity) {
        econ.assets.push(stack_id);
    }
}

/// Returns a map from `node_index` -> `[Coal T1, Oil T2, Gas Vol2, Nuclear T4]` rated GW.
#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_continental_and_island_grids(
    world: &mut World,
    fixture: &MicroEarthFixture,
    catalog: &BalanceCatalog,
    node_entities: &[Entity],
    land_indices: &[Vec<u32>; 3],
    node_role_presets: &HashMap<u32, Vec<(AssetPresetId, u32)>>,
    next_stack_id: &mut u32,
) -> HashMap<u32, [f64; 4]> {
    let req = |k: &str| catalog.preset_by_key(k).map_or(AssetPresetId(0), |p| p.id);
    let solar = req("power_solar_pv");
    let wind = req("power_wind");
    let gas = req("power_gas_ccgt");
    let oil = req("power_oil_peaker");
    let battery = req("storage_battery_bank");
    let datacenter = req("compute_datacenter_t3");
    let nuclear = (catalog.stage == TrialStage::Trial1b)
        .then(|| catalog.preset_by_key("power_nuclear_fission").map(|p| p.id))
        .flatten();

    let mut fuel_gw_by_node: HashMap<u32, [f64; 4]> = HashMap::new();

    for (country_idx, nodes) in land_indices.iter().enumerate() {
        let owner = OrganisationId(country_idx as u32);
        let mainland: Vec<u32> = nodes
            .iter()
            .copied()
            .filter(|&n| !is_isolated_island(fixture, n))
            .collect();
        let islands: Vec<u32> = nodes
            .iter()
            .copied()
            .filter(|&n| is_isolated_island(fixture, n))
            .collect();

        // Sum demand across ALL role stacks on the continent so mainland hub covers them.
        let mut total_peak_gw = 0.0_f64;
        let mut total_compute_def = 0.0_f64;
        for &n in &mainland {
            if let Some(list) = node_role_presets.get(&n) {
                let (p, c) = sum_power_and_compute_demand(list, catalog);
                total_peak_gw += p;
                total_compute_def += c;
            }
        }

        if let Some(&hub) = mainland.first() {
            let mut fuel_gw = [0.0_f64; 4];
            let dc_cnt = ((total_compute_def * 1.25 / 92.0).ceil() as u32).max(2);
            let sized_gw = ((total_peak_gw + f64::from(dc_cnt) * 0.10) * 1.25).max(1.5);
            let gas_cnt = ((sized_gw * 1.35) / 1.00).ceil().clamp(4.0, 48.0) as u32;
            let batt_cnt = (sized_gw / 0.25).ceil().clamp(4.0, 48.0) as u32;

            spawn_grid_stack(world, node_entities, next_stack_id, hub, ClassAArchetype::PowerPlant, solar, owner, CommsLayer::PublicWeb, 4, 0.0, false);
            spawn_grid_stack(world, node_entities, next_stack_id, hub, ClassAArchetype::PowerPlant, wind, owner, CommsLayer::PublicWeb, 2, 0.0, false);
            spawn_grid_stack(world, node_entities, next_stack_id, hub, ClassAArchetype::PowerPlant, gas, owner, CommsLayer::PublicWeb, gas_cnt, 0.0, false);
            fuel_gw[2] += f64::from(gas_cnt) * 1.00;
            spawn_grid_stack(world, node_entities, next_stack_id, hub, ClassAArchetype::EnergyStorage, battery, owner, CommsLayer::PublicWeb, batt_cnt, f64::from(batt_cnt) * 0.75, false);
            spawn_grid_stack(world, node_entities, next_stack_id, hub, ClassAArchetype::ComputeNode, datacenter, owner, CommsLayer::PublicWeb, dc_cnt, 0.0, true);
            if country_idx == 0
                && let Some(nuc_id) = nuclear
            {
                spawn_grid_stack(world, node_entities, next_stack_id, hub, ClassAArchetype::PowerPlant, nuc_id, owner, CommsLayer::AirGapped(2), 1, 0.0, false);
                fuel_gw[3] += 1.50;
            }
            fuel_gw_by_node.insert(hub, fuel_gw);
        }
        for island_node in islands {
            let mut fuel_gw = [0.0_f64; 4];
            spawn_grid_stack(world, node_entities, next_stack_id, island_node, ClassAArchetype::PowerPlant, solar, owner, CommsLayer::PublicWeb, 1, 0.0, false);
            spawn_grid_stack(world, node_entities, next_stack_id, island_node, ClassAArchetype::PowerPlant, oil, owner, CommsLayer::PublicWeb, 2, 0.0, false);
            fuel_gw[1] += 1.00;
            spawn_grid_stack(world, node_entities, next_stack_id, island_node, ClassAArchetype::EnergyStorage, battery, owner, CommsLayer::PublicWeb, 2, 1.5, false);
            fuel_gw_by_node.insert(island_node, fuel_gw);
        }
    }

    // Account for any coal/oil/gas/nuclear stacks spawned as generic archetype representatives.
    for (&node_idx, list) in node_role_presets {
        let entry = fuel_gw_by_node.entry(node_idx).or_insert([0.0; 4]);
        for &(pid, count) in list {
            if let Some(p) = catalog.preset_by_id(pid)
                && let Some(src) = p.power_source
            {
                let gw = p.output_rate * f64::from(count);
                match src {
                    PowerSourceKind::Coal => entry[0] += gw,
                    PowerSourceKind::OilPeaker => entry[1] += gw,
                    PowerSourceKind::GasCcgt => entry[2] += gw,
                    PowerSourceKind::NuclearFission => entry[3] += gw,
                    _ => {}
                }
            }
        }
    }

    fuel_gw_by_node
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_grid_stack(
    world: &mut World,
    node_entities: &[Entity],
    next_id: &mut u32,
    node_index: u32,
    archetype: ClassAArchetype,
    preset_id: AssetPresetId,
    owner: OrganisationId,
    comms_layer: CommsLayer,
    count: u32,
    stored_energy_gwh: f64,
    is_network_gateway: bool,
) {
    let id = AssetStackId(*next_id);
    *next_id += 1;
    world.spawn(AssetStack {
        id,
        key: AssetStackKey {
            node_id: SurfaceNodeId { body_id: MICRO_EARTH_BODY_ID, node_index },
            archetype,
            preset_id,
            owner_org_id: owner,
            comms_layer,
        },
        count,
        avg_condition_health: 1.0,
        utilization: 0.75,
        power_fulfillment: 1.0,
        compute_fulfillment: 1.0,
        stored_energy_gwh,
        equipment_stock: 0.0,
        equity_shares: smallvec![(ActorId::Organisation(owner), 1.0)],
        is_network_gateway,
        has_civil_kyc_registry: false,
        has_kyc_banking: false,
    });
    push_asset_id(world, node_entities[node_index as usize], id);
}

pub(super) fn insert_utility_networks(
    world: &mut World,
    fixture: &MicroEarthFixture,
    land_indices: &[Vec<u32>; 3],
) {
    let mut graph = UtilityNetworkGraph::default();
    let mut next_pwr = 0u32;
    let mut next_comms = 0u32;

    for nodes in land_indices {
        let mainland: Vec<u32> = nodes
            .iter()
            .copied()
            .filter(|&n| !is_isolated_island(fixture, n))
            .collect();
        wire_clique_chain(&mut graph, fixture, &mainland, CommsLayer::PublicWeb, &mut next_pwr, &mut next_comms);

        let islands: Vec<u32> = nodes
            .iter()
            .copied()
            .filter(|&n| is_isolated_island(fixture, n))
            .collect();
        wire_clique_chain(&mut graph, fixture, &islands, CommsLayer::PublicWeb, &mut next_pwr, &mut next_comms);
    }

    // Cross-continent private corporate comms mesh between continental headquarters.
    let hqs: Vec<u32> = land_indices
        .iter()
        .filter_map(|nodes| nodes.iter().copied().find(|&n| !is_isolated_island(fixture, n)))
        .collect();
    for pair in hqs.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let dist = great_circle_distance_km(fixture.lattice[a as usize], fixture.lattice[b as usize], EARTH_RADIUS_KM);
        graph.comms_corridors.push(CommsCorridorEdge {
            id: CorridorId(next_comms),
            node_a: SurfaceNodeId { body_id: MICRO_EARTH_BODY_ID, node_index: a },
            node_b: SurfaceNodeId { body_id: MICRO_EARTH_BODY_ID, node_index: b },
            distance_km: dist,
            capacity_compute: 1_000.0,
            layer: CommsLayer::PrivateOrg(MEGACORP_ORG_ID),
            operational: true,
        });
        next_comms += 1;
    }

    world.insert_resource(graph);
}

fn wire_clique_chain(
    graph: &mut UtilityNetworkGraph,
    fixture: &MicroEarthFixture,
    group: &[u32],
    layer: CommsLayer,
    next_pwr: &mut u32,
    next_comms: &mut u32,
) {
    for pair in group.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let dist = great_circle_distance_km(fixture.lattice[a as usize], fixture.lattice[b as usize], EARTH_RADIUS_KM);
        let node_a = SurfaceNodeId { body_id: MICRO_EARTH_BODY_ID, node_index: a };
        let node_b = SurfaceNodeId { body_id: MICRO_EARTH_BODY_ID, node_index: b };
        graph.power_corridors.push(PowerCorridorEdge {
            id: CorridorId(*next_pwr),
            node_a,
            node_b,
            distance_km: dist,
            capacity_gw: 100.0,
            operational: true,
        });
        *next_pwr += 1;
        graph.comms_corridors.push(CommsCorridorEdge {
            id: CorridorId(*next_comms),
            node_a,
            node_b,
            distance_km: dist,
            capacity_compute: 1_000.0,
            layer,
            operational: true,
        });
        *next_comms += 1;
    }
}
