//! Slice 1 balanced power/storage/compute seeding and regional `UtilityNetworkGraph`
//! wiring for the 320-node synthetic Micro-Earth fixture.

use bevy_ecs::prelude::{Entity, World};
use sim_core::{
    ActorId, AssetPresetId, AssetStack, AssetStackId, AssetStackKey, ClassAArchetype,
    CommsCorridorEdge, CommsLayer, CorridorId, EARTH_RADIUS_KM, NodeEconomy, OrganisationId,
    PowerCorridorEdge, SurfaceNodeId, TrialStage, UtilityNetworkGraph, great_circle_distance_km,
    unit_pos_to_lat_lon_deg,
};
use smallvec::smallvec;

use crate::balance::BalanceCatalog;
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

pub(super) fn spawn_continental_and_island_grids(
    world: &mut World,
    fixture: &MicroEarthFixture,
    catalog: &BalanceCatalog,
    node_entities: &[Entity],
    land_indices: &[Vec<u32>; 3],
    next_stack_id: &mut u32,
) {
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

        if let Some(&hub) = mainland.first() {
            spawn_grid_stack(world, node_entities, next_stack_id, hub, ClassAArchetype::PowerPlant, solar, owner, CommsLayer::PublicWeb, 3, 0.0, false);
            spawn_grid_stack(world, node_entities, next_stack_id, hub, ClassAArchetype::PowerPlant, wind, owner, CommsLayer::PublicWeb, 2, 0.0, false);
            spawn_grid_stack(world, node_entities, next_stack_id, hub, ClassAArchetype::PowerPlant, gas, owner, CommsLayer::PublicWeb, 4, 0.0, false);
            spawn_grid_stack(world, node_entities, next_stack_id, hub, ClassAArchetype::EnergyStorage, battery, owner, CommsLayer::PublicWeb, 4, 3.0, false);
            spawn_grid_stack(world, node_entities, next_stack_id, hub, ClassAArchetype::ComputeNode, datacenter, owner, CommsLayer::PublicWeb, 1, 0.0, true);
            if country_idx == 0
                && let Some(nuc_id) = nuclear
            {
                spawn_grid_stack(world, node_entities, next_stack_id, hub, ClassAArchetype::PowerPlant, nuc_id, owner, CommsLayer::AirGapped(2), 1, 0.0, false);
            }
        }
        for island_node in islands {
            spawn_grid_stack(world, node_entities, next_stack_id, island_node, ClassAArchetype::PowerPlant, solar, owner, CommsLayer::PublicWeb, 1, 0.0, false);
            spawn_grid_stack(world, node_entities, next_stack_id, island_node, ClassAArchetype::PowerPlant, oil, owner, CommsLayer::PublicWeb, 2, 0.0, false);
            spawn_grid_stack(world, node_entities, next_stack_id, island_node, ClassAArchetype::EnergyStorage, battery, owner, CommsLayer::PublicWeb, 2, 1.5, false);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_grid_stack(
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
            capacity_compute: 500.0,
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
            capacity_gw: 50.0,
            operational: true,
        });
        *next_pwr += 1;
        graph.comms_corridors.push(CommsCorridorEdge {
            id: CorridorId(*next_comms),
            node_a,
            node_b,
            distance_km: dist,
            capacity_compute: 500.0,
            layer,
            operational: true,
        });
        *next_comms += 1;
    }
}
