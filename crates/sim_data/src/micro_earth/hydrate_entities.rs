//! `Organisation`, `Agent`, and `AssetStack` hydration helpers for the `320`-node
//! synthetic Micro-Earth fixture (all 21 Class A archetypes + `Trial1b` T4 overlay).

use std::collections::HashMap;

use bevy_ecs::prelude::{Entity, World};
use sim_core::{
    ActorId, AgentId, AssetPresetId, AssetStack, AssetStackId, AssetStackKey, ClassAArchetype,
    CommsLayer, Organisation, OrganisationId, OrganisationKind, SurfaceNodeId, TrialStage,
};
use smallvec::{SmallVec, smallvec};

use crate::balance::BalanceCatalog;
use crate::earth_seed::DataError;
use crate::micro_earth::MicroEarthFixture;
use crate::micro_earth::hydrate_utilities::{
    is_isolated_island, push_asset_id, spawn_continental_and_island_grids,
};
pub(super) use crate::micro_earth::hydrate_utilities::insert_utility_networks;
use crate::micro_earth::topology::MICRO_EARTH_BODY_ID;
use crate::society_seed::{
    build_agent, build_country_governance, build_non_state_governance, compute_corp_ledger,
    compute_country_ledger, country_priorities, non_state_priorities, seat_role_title,
    short_org_brand,
};
use crate::world_seed::RegimeArchetype;

const MEGACORP_ORG_ID: OrganisationId = OrganisationId(3);
const JV_ORG_ID: OrganisationId = OrganisationId(4);
const SUBORG_ORG_ID: OrganisationId = OrganisationId(5);

pub(super) fn spawn_organisations_and_agents(
    world: &mut World,
    fixture: &MicroEarthFixture,
    land_indices: &[Vec<u32>; 3],
) -> Result<(), DataError> {
    let mut next_agent = 0u32;
    for (idx, profile) in fixture.countries.countries.iter().enumerate() {
        let org_id = OrganisationId(idx as u32);
        let home_node = SurfaceNodeId {
            body_id: MICRO_EARTH_BODY_ID,
            node_index: land_indices[idx][0],
        };
        let regime = profile.regime_archetype;
        let seat_count = match regime {
            RegimeArchetype::Democracy => 4,
            RegimeArchetype::Autocracy | RegimeArchetype::TradeHub => 3,
        };
        let mut governance = build_country_governance(regime, seat_count);
        for (s_idx, seat) in governance.seats.iter_mut().enumerate() {
            let aid = AgentId(next_agent);
            next_agent += 1;
            seat.occupant = Some(aid);
            let seed = (u64::from(org_id.0) << 16) ^ (s_idx as u64) ^ 0x51A7;
            let iso = String::from_utf8_lossy(&profile.iso_a3);
            let name = format!("{iso} {}", seat_role_title(OrganisationKind::NationState, seat.domain));
            world.spawn(build_agent(aid, name, home_node, OrganisationKind::NationState, regime, *seat, seed));
        }
        governance.validate()?;
        let (rent, floor, buf) = match regime {
            RegimeArchetype::TradeHub => (0.12, 0.50, 0.38),
            RegimeArchetype::Autocracy => (0.04, 0.65, 0.50),
            RegimeArchetype::Democracy => (0.0, 0.65, 0.55),
        };
        world.spawn(Organisation {
            id: org_id,
            iso_code: Some(profile.iso_a3),
            name: profile.name.clone(),
            kind: OrganisationKind::NationState,
            parent_org_id: None,
            home_nation_id: Some(org_id),
            ledger: compute_country_ledger(profile),
            equity_shares: SmallVec::new(),
            priorities: country_priorities(regime),
            governance,
            rent_seeking: rent,
            utilization_floor: floor,
            target_buffer_ratio: buf,
        });
    }
    spawn_non_state_orgs(world, land_indices, &mut next_agent)?;
    Ok(())
}

fn spawn_non_state_orgs(
    world: &mut World,
    land_indices: &[Vec<u32>; 3],
    next_agent: &mut u32,
) -> Result<(), DataError> {
    let mc_home = SurfaceNodeId { body_id: MICRO_EARTH_BODY_ID, node_index: land_indices[0][0] };
    let jv_home = SurfaceNodeId { body_id: MICRO_EARTH_BODY_ID, node_index: land_indices[2][0] };

    let mc_exec = spawn_one_non_state(
        world, next_agent, MEGACORP_ORG_ID, "Helios Global Corp", OrganisationKind::Megacorp,
        None, OrganisationId(0), mc_home, 8.0e11,
        smallvec![(ActorId::Organisation(OrganisationId(0)), 0.6), (ActorId::Organisation(OrganisationId(2)), 0.4)],
        3, None, 0.85, 0.15, 0.20,
    )?;
    spawn_one_non_state(
        world, next_agent, JV_ORG_ID, "Trans-Oceanic JV", OrganisationKind::JointVenture,
        None, OrganisationId(2), jv_home, 3.2e11,
        smallvec![(ActorId::Organisation(OrganisationId(0)), 0.5), (ActorId::Organisation(OrganisationId(1)), 0.5)],
        2, Some(mc_exec), 0.35, 0.40, 0.35,
    )?;
    spawn_one_non_state(
        world, next_agent, SUBORG_ORG_ID, "IND Industrial Directorate", OrganisationKind::SubOrg,
        Some(OrganisationId(0)), OrganisationId(0), mc_home, 1.5e11,
        smallvec![(ActorId::Organisation(OrganisationId(0)), 1.0)],
        2, None, 0.05, 0.62, 0.48,
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn spawn_one_non_state(
    world: &mut World,
    next_agent: &mut u32,
    id: OrganisationId,
    name: &str,
    kind: OrganisationKind,
    parent_org_id: Option<OrganisationId>,
    home_nation_id: OrganisationId,
    home_node: SurfaceNodeId,
    book_value: f64,
    equity_shares: SmallVec<[(ActorId, f64); 8]>,
    seat_count: usize,
    interlock_seat_1: Option<AgentId>,
    rent_seeking: f32,
    utilization_floor: f32,
    target_buffer_ratio: f32,
) -> Result<AgentId, DataError> {
    let mut governance = build_non_state_governance(kind, seat_count);
    let mut exec_id = AgentId(0);
    for (s_idx, seat) in governance.seats.iter_mut().enumerate() {
        if s_idx == 1 && let Some(shared) = interlock_seat_1 {
            seat.occupant = Some(shared);
            continue;
        }
        let aid = AgentId(*next_agent);
        *next_agent += 1;
        if s_idx == 0 {
            exec_id = aid;
        }
        seat.occupant = Some(aid);
        let seed = (u64::from(id.0) << 16) ^ (s_idx as u64) ^ 0xBEEF;
        let agent_name = format!("{} {}", short_org_brand(name), seat_role_title(kind, seat.domain));
        world.spawn(build_agent(aid, agent_name, home_node, kind, RegimeArchetype::TradeHub, *seat, seed));
    }
    governance.validate()?;
    world.spawn(Organisation {
        id,
        iso_code: None,
        name: name.to_string(),
        kind,
        parent_org_id,
        home_nation_id: Some(home_nation_id),
        ledger: compute_corp_ledger(book_value),
        equity_shares,
        priorities: non_state_priorities(kind),
        governance,
        rent_seeking,
        utilization_floor,
        target_buffer_ratio,
    });
    Ok(exec_id)
}

/// Spawns all 21 Class A archetypes, core T1..T3 supply chains, optional `Trial1b` T4
/// overlay presets, and sized continental/island utility stacks.
pub(super) fn spawn_asset_stacks(
    world: &mut World,
    fixture: &MicroEarthFixture,
    catalog: &BalanceCatalog,
    node_entities: &[Entity],
    land_indices: &[Vec<u32>; 3],
) -> HashMap<u32, [f64; 4]> {
    let mut stack_id = 0u32;
    let mut node_role_presets: HashMap<u32, Vec<(AssetPresetId, u32)>> = HashMap::new();
    let mainland_nodes: [Vec<u32>; 3] = std::array::from_fn(|c| {
        let filtered: Vec<u32> = land_indices[c]
            .iter()
            .copied()
            .filter(|&n| !is_isolated_island(fixture, n))
            .collect();
        if filtered.is_empty() { land_indices[c].clone() } else { filtered }
    });

    // 1. Ensure all 21 Class A archetypes + all 3 CommsLayers + 5 org owners exist.
    for (idx, archetype) in ClassAArchetype::ALL.into_iter().enumerate() {
        let country_idx = idx % 3;
        let node_index = mainland_nodes[country_idx][idx % mainland_nodes[country_idx].len()];
        let preset_id = catalog
            .presets
            .iter()
            .find(|p| p.archetype == archetype)
            .map_or(AssetPresetId(0), |p| p.id);
        let owner = match idx % 5 {
            3 => MEGACORP_ORG_ID,
            4 => JV_ORG_ID,
            _ => OrganisationId(country_idx as u32),
        };
        let layer = match idx % 3 {
            0 => CommsLayer::PublicWeb,
            1 => CommsLayer::PrivateOrg(MEGACORP_ORG_ID),
            _ => CommsLayer::AirGapped(1),
        };
        spawn_one_role(world, node_entities, &mut stack_id, &mut node_role_presets, node_index, archetype, preset_id, owner, layer, 2);
    }

    // 2. Seed balanced core T1..T3 supply chains on mainland nodes (and T4 in Trial1b).
    let mut chain_keys: Vec<&str> = vec![
        "ext_water_air_utility", "ext_gas_wellfield", "ext_oil_wellfield", "ext_coal_mine",
        "ext_aggregate_quarry", "ext_base_metal_mine", "ext_critical_mineral_mine",
        "agri_staple_farm", "agri_poultry_fishery", "agri_timber_plantation",
        "proc_synthetics_1", "proc_synthetics_2", "proc_metal_1", "proc_metal_2",
        "proc_oil_refinery_fuel_2", "proc_fuel_3_jet", "proc_food_1", "proc_aid_1",
        "mfg_components_1", "mfg_structures_1", "mfg_electronics_1", "mfg_goods_1",
        "yard_shipyard", "yard_aircraft_plant", "yard_defense_plant",
        "hub_maritime_port", "hub_airport",
    ];
    if catalog.stage == TrialStage::Trial1b {
        chain_keys.extend([
            "ext_rare_gas_asu", "ext_rare_earth_fissile_mine",
            "agri_botanical_plantation", "agri_prime_bio_stock",
            "proc_synthetics_4", "proc_metal_4", "proc_nuclear_enrichment",
            "proc_food_4", "proc_aid_4",
            "mfg_components_4", "mfg_structures_4",
            "mfg_electronics_4_quantum", "mfg_goods_4_luxury",
            "compute_supercomputer_quantum",
        ]);
    }
    for (i, key) in chain_keys.into_iter().enumerate() {
        let Some(preset) = catalog.preset_by_key(key) else {
            continue;
        };
        let country_idx = i % 3;
        let node_index = mainland_nodes[country_idx][(i + 1) % mainland_nodes[country_idx].len()];
        let owner = OrganisationId(country_idx as u32);
        spawn_one_role(world, node_entities, &mut stack_id, &mut node_role_presets, node_index, preset.archetype, preset.id, owner, CommsLayer::PublicWeb, 1);
    }

    spawn_continental_and_island_grids(
        world, fixture, catalog, node_entities, land_indices, &node_role_presets, &mut stack_id,
    )
}

#[allow(clippy::too_many_arguments)]
fn spawn_one_role(
    world: &mut World,
    node_entities: &[Entity],
    stack_id: &mut u32,
    node_role_presets: &mut HashMap<u32, Vec<(AssetPresetId, u32)>>,
    node_index: u32,
    archetype: ClassAArchetype,
    preset_id: AssetPresetId,
    owner: OrganisationId,
    layer: CommsLayer,
    count: u32,
) {
    let is_gateway = matches!(
        archetype,
        ClassAArchetype::CommsHub
            | ClassAArchetype::ComputeNode
            | ClassAArchetype::FinancialHub
            | ClassAArchetype::CivicAdmin
    );
    let id = AssetStackId(*stack_id);
    *stack_id += 1;
    world.spawn(AssetStack {
        id,
        key: AssetStackKey {
            node_id: SurfaceNodeId { body_id: MICRO_EARTH_BODY_ID, node_index },
            archetype,
            preset_id,
            owner_org_id: owner,
            comms_layer: layer,
        },
        count,
        avg_condition_health: 0.95,
        utilization: 0.80,
        power_fulfillment: 1.0,
        compute_fulfillment: 1.0,
        stored_energy_gwh: 0.0,
        equipment_stock: if archetype == ClassAArchetype::MilitaryBase { 100.0 } else { 0.0 },
        equity_shares: match owner {
            MEGACORP_ORG_ID => smallvec![
                (ActorId::Organisation(OrganisationId(0)), 0.6),
                (ActorId::Organisation(OrganisationId(2)), 0.4),
            ],
            JV_ORG_ID => smallvec![
                (ActorId::Organisation(OrganisationId(0)), 0.5),
                (ActorId::Organisation(OrganisationId(1)), 0.5),
            ],
            _ => smallvec![(ActorId::Organisation(owner), 1.0)],
        },
        is_network_gateway: is_gateway,
        has_civil_kyc_registry: archetype == ClassAArchetype::CivicAdmin,
        has_kyc_banking: archetype == ClassAArchetype::FinancialHub,
    });
    push_asset_id(world, node_entities[node_index as usize], id);
    node_role_presets.entry(node_index).or_default().push((preset_id, count));
}
