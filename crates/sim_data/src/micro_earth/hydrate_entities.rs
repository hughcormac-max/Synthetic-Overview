//! `Organisation`, `Agent`, and `AssetStack` hydration helpers for the `320`-node
//! synthetic Micro-Earth fixture (all 21 Class A archetypes + `Trial1b` T4 overlay).

use std::collections::HashMap;

use bevy_ecs::prelude::{Entity, World};
use sim_core::{
    ActorId, ActorLedger, Agent, AgentCoords, AgentId, AssetPresetId, AssetStack, AssetStackId,
    AssetStackKey, ClassAArchetype, CommsLayer, GovernanceSeat, GovernanceStructure,
    IdeologyVector, Organisation, OrganisationId, OrganisationKind, PriorityWeights, SeatDomain,
    SelectorSource, SurfaceNodeId, Temperament, TrialStage,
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
use crate::world_seed::RegimeArchetype;

const MEGACORP_ORG_ID: OrganisationId = OrganisationId(3);
const JV_ORG_ID: OrganisationId = OrganisationId(4);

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
        let mut seats = default_governance(profile.regime_archetype);
        for seat in &mut seats.seats {
            let aid = AgentId(next_agent);
            next_agent += 1;
            seat.occupant = Some(aid);
            world.spawn(Agent {
                id: aid,
                name: format!("{} Official {}", profile.name, aid.0),
                home_node,
                coords: AgentCoords {
                    emp_status: 1, sector: 4, qual: 4, edu: 3, wealth: 3,
                    attitude: 3, health: 3, age: 2, legal: 4, integration: 2,
                },
                ideology: IdeologyVector([0.0; 6]),
                temperament: Temperament::default(),
                ledger: ActorLedger { cash_balance: 5.0e6, debt_balance: 0.0, credit_limit: 2.0e6 },
            });
        }
        seats.validate()?;
        world.spawn(Organisation {
            id: org_id,
            iso_code: Some(profile.iso_a3),
            name: profile.name.clone(),
            kind: OrganisationKind::NationState,
            parent_org_id: None,
            home_nation_id: Some(org_id),
            ledger: ActorLedger { cash_balance: 5.0e11, debt_balance: 1.0e11, credit_limit: 1.0e12 },
            equity_shares: SmallVec::new(),
            priorities: PriorityWeights::default(),
            governance: seats,
            rent_seeking: 0.0,
            utilization_floor: 0.65,
            target_buffer_ratio: 0.45,
        });
    }
    spawn_non_state_orgs(world);
    Ok(())
}

fn spawn_non_state_orgs(world: &mut World) {
    world.spawn(Organisation {
        id: MEGACORP_ORG_ID,
        iso_code: None,
        name: "Helios Global Corp".to_string(),
        kind: OrganisationKind::Megacorp,
        parent_org_id: None,
        home_nation_id: Some(OrganisationId(0)),
        ledger: ActorLedger { cash_balance: 2.0e11, debt_balance: 5.0e10, credit_limit: 5.0e11 },
        equity_shares: smallvec![
            (ActorId::Organisation(OrganisationId(0)), 0.6),
            (ActorId::Organisation(OrganisationId(2)), 0.4)
        ],
        priorities: PriorityWeights::default(),
        governance: GovernanceStructure {
            seats: smallvec![
                GovernanceSeat { domain: SeatDomain::Executive, power_weight: 0.6, occupant: None, selector_source: SelectorSource::EquityMandate },
                GovernanceSeat { domain: SeatDomain::TreasuryFinance, power_weight: 0.4, occupant: None, selector_source: SelectorSource::EquityMandate },
            ],
            proposer_seat_index: 0,
        },
        rent_seeking: 0.85,
        utilization_floor: 0.15,
        target_buffer_ratio: 0.20,
    });

    world.spawn(Organisation {
        id: JV_ORG_ID,
        iso_code: None,
        name: "Trans-Oceanic JV".to_string(),
        kind: OrganisationKind::JointVenture,
        parent_org_id: None,
        home_nation_id: Some(OrganisationId(2)),
        ledger: ActorLedger { cash_balance: 8.0e10, debt_balance: 1.0e10, credit_limit: 2.0e11 },
        equity_shares: smallvec![
            (ActorId::Organisation(OrganisationId(0)), 0.5),
            (ActorId::Organisation(OrganisationId(1)), 0.5)
        ],
        priorities: PriorityWeights::default(),
        governance: GovernanceStructure {
            seats: smallvec![
                GovernanceSeat { domain: SeatDomain::Executive, power_weight: 0.5, occupant: None, selector_source: SelectorSource::EquityMandate },
                GovernanceSeat { domain: SeatDomain::OperationsIndustry, power_weight: 0.5, occupant: None, selector_source: SelectorSource::EquityMandate },
            ],
            proposer_seat_index: 0,
        },
        rent_seeking: 0.35,
        utilization_floor: 0.40,
        target_buffer_ratio: 0.35,
    });
}

fn default_governance(regime: RegimeArchetype) -> GovernanceStructure {
    let seats = match regime {
        RegimeArchetype::Democracy => smallvec![
            GovernanceSeat { domain: SeatDomain::Executive, power_weight: 0.30, occupant: None, selector_source: SelectorSource::CohortMandate },
            GovernanceSeat { domain: SeatDomain::LegislatureBoard, power_weight: 0.30, occupant: None, selector_source: SelectorSource::CohortMandate },
            GovernanceSeat { domain: SeatDomain::TreasuryFinance, power_weight: 0.20, occupant: None, selector_source: SelectorSource::HierarchicalAppointment },
            GovernanceSeat { domain: SeatDomain::SecurityMilitary, power_weight: 0.20, occupant: None, selector_source: SelectorSource::PeerCooptation },
        ],
        RegimeArchetype::Autocracy => smallvec![
            GovernanceSeat { domain: SeatDomain::Executive, power_weight: 0.55, occupant: None, selector_source: SelectorSource::PeerCooptation },
            GovernanceSeat { domain: SeatDomain::SecurityMilitary, power_weight: 0.25, occupant: None, selector_source: SelectorSource::HierarchicalAppointment },
            GovernanceSeat { domain: SeatDomain::OperationsIndustry, power_weight: 0.20, occupant: None, selector_source: SelectorSource::HierarchicalAppointment },
        ],
        RegimeArchetype::TradeHub => smallvec![
            GovernanceSeat { domain: SeatDomain::Executive, power_weight: 0.40, occupant: None, selector_source: SelectorSource::EquityMandate },
            GovernanceSeat { domain: SeatDomain::TreasuryFinance, power_weight: 0.35, occupant: None, selector_source: SelectorSource::EquityMandate },
            GovernanceSeat { domain: SeatDomain::OperationsIndustry, power_weight: 0.25, occupant: None, selector_source: SelectorSource::CohortMandate },
        ],
    };
    GovernanceStructure { seats, proposer_seat_index: 0 }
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
        equity_shares: smallvec![(ActorId::Organisation(owner), 1.0)],
        is_network_gateway: is_gateway,
        has_civil_kyc_registry: archetype == ClassAArchetype::CivicAdmin,
        has_kyc_banking: archetype == ClassAArchetype::FinancialHub,
    });
    push_asset_id(world, node_entities[node_index as usize], id);
    node_role_presets.entry(node_index).or_default().push((preset_id, count));
}
