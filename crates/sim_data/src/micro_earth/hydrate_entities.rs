//! `Organisation`, `Agent`, `AssetStack`, `FleetPool`, and `SurfaceLogisticsGraph` hydration
//! helpers for the `320`-node synthetic Micro-Earth fixture.

use std::collections::VecDeque;

use bevy_ecs::prelude::World;
use sim_core::{
    ActorId, ActorLedger, Agent, AgentCoords, AgentId, AssetPresetId, AssetStack, AssetStackId,
    AssetStackKey, ClassAArchetype, ClassCFleetKind, CommsLayer, CorridorId, FleetPoolId,
    GovernanceSeat, GovernanceStructure, IdeologyVector, Organisation, OrganisationId,
    OrganisationKind, PriorityWeights, ScalarFleetPool, SeatDomain, SelectorSource,
    SurfaceLogisticsGraph, SurfaceNodeId, Temperament, TransportCorridor, TransportMode,
    TrialStage,
};
use smallvec::{SmallVec, smallvec};

use crate::balance::BalanceCatalog;
use crate::earth_seed::DataError;
use crate::micro_earth::MicroEarthFixture;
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
                    emp_status: 1,
                    sector: 4,
                    qual: 4,
                    edu: 3,
                    wealth: 3,
                    attitude: 3,
                    health: 3,
                    age: 2,
                    legal: 4,
                    integration: 2,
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
                GovernanceSeat {
                    domain: SeatDomain::Executive,
                    power_weight: 0.6,
                    occupant: None,
                    selector_source: SelectorSource::EquityMandate,
                },
                GovernanceSeat {
                    domain: SeatDomain::TreasuryFinance,
                    power_weight: 0.4,
                    occupant: None,
                    selector_source: SelectorSource::EquityMandate,
                },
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
                GovernanceSeat {
                    domain: SeatDomain::Executive,
                    power_weight: 0.5,
                    occupant: None,
                    selector_source: SelectorSource::EquityMandate,
                },
                GovernanceSeat {
                    domain: SeatDomain::OperationsIndustry,
                    power_weight: 0.5,
                    occupant: None,
                    selector_source: SelectorSource::EquityMandate,
                },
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

pub(super) fn spawn_asset_stacks(
    world: &mut World,
    catalog: &BalanceCatalog,
    land_indices: &[Vec<u32>; 3],
) {
    let mut stack_id = 0u32;
    for (idx, archetype) in ClassAArchetype::ALL.into_iter().enumerate() {
        let country_idx = idx % 3;
        let node_index = land_indices[country_idx][idx % land_indices[country_idx].len()];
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
        let is_gateway = matches!(
            archetype,
            ClassAArchetype::CommsHub
                | ClassAArchetype::ComputeNode
                | ClassAArchetype::FinancialHub
                | ClassAArchetype::CivicAdmin
        );

        world.spawn(AssetStack {
            id: AssetStackId(stack_id),
            key: AssetStackKey {
                node_id: SurfaceNodeId { body_id: MICRO_EARTH_BODY_ID, node_index },
                archetype,
                preset_id,
                owner_org_id: owner,
                comms_layer: layer,
            },
            count: 2,
            avg_condition_health: 0.95,
            utilization: 0.80,
            power_fulfillment: 1.0,
            compute_fulfillment: 1.0,
            stored_energy_gwh: 0.0,
            equipment_stock: 100.0,
            equity_shares: smallvec![(ActorId::Organisation(owner), 1.0)],
            is_network_gateway: is_gateway,
            has_civil_kyc_registry: archetype == ClassAArchetype::CivicAdmin,
            has_kyc_banking: archetype == ClassAArchetype::FinancialHub,
        });
        stack_id += 1;
    }

    if catalog.stage == TrialStage::Trial1b
        && let Some(nuclear) = catalog.preset_by_key("power_nuclear_fission")
    {
        world.spawn(AssetStack {
            id: AssetStackId(stack_id),
            key: AssetStackKey {
                node_id: SurfaceNodeId { body_id: MICRO_EARTH_BODY_ID, node_index: land_indices[0][0] },
                archetype: ClassAArchetype::PowerPlant,
                preset_id: nuclear.id,
                owner_org_id: OrganisationId(0),
                comms_layer: CommsLayer::AirGapped(2),
            },
            count: 1,
            avg_condition_health: 1.0,
            utilization: 0.90,
            power_fulfillment: 1.0,
            compute_fulfillment: 1.0,
            stored_energy_gwh: 0.0,
            equipment_stock: 0.0,
            equity_shares: smallvec![(ActorId::Organisation(OrganisationId(0)), 1.0)],
            is_network_gateway: false,
            has_civil_kyc_registry: false,
            has_kyc_banking: false,
        });
    }
}

pub(super) fn spawn_fleet_pools(world: &mut World) {
    world.spawn(ScalarFleetPool {
        id: FleetPoolId(0),
        kind: ClassCFleetKind::MerchantFleetPool,
        owner_org_id: OrganisationId(2),
        body_id: MICRO_EARTH_BODY_ID,
        medium_component_id: 0,
        capacity_kt_km_day: 25_000_000.0,
        locked_by_stalled_kt_km_day: 0.0,
        equity_shares: smallvec![(ActorId::Organisation(OrganisationId(2)), 1.0)],
    });
    world.spawn(ScalarFleetPool {
        id: FleetPoolId(1),
        kind: ClassCFleetKind::AirCargoFleetPool,
        owner_org_id: MEGACORP_ORG_ID,
        body_id: MICRO_EARTH_BODY_ID,
        medium_component_id: 0,
        capacity_kt_km_day: 4_000_000.0,
        locked_by_stalled_kt_km_day: 0.0,
        equity_shares: smallvec![(ActorId::Organisation(MEGACORP_ORG_ID), 1.0)],
    });
}

pub(super) fn insert_logistics_graph(
    world: &mut World,
    fixture: &MicroEarthFixture,
    land_indices: &[Vec<u32>; 3],
) {
    let mut graph = SurfaceLogisticsGraph {
        chokepoints: fixture.chokepoints.clone(),
        ..Default::default()
    };

    let n0 = SurfaceNodeId { body_id: MICRO_EARTH_BODY_ID, node_index: land_indices[0][0] };
    let n1 = SurfaceNodeId { body_id: MICRO_EARTH_BODY_ID, node_index: land_indices[1][0] };
    let n2 = SurfaceNodeId { body_id: MICRO_EARTH_BODY_ID, node_index: land_indices[2][0] };
    let modes = [
        (0, TransportMode::Rail, n0, n2),
        (1, TransportMode::Pipeline, n1, n2),
        (2, TransportMode::Maritime, n0, n1),
        (3, TransportMode::AirCargo, n0, n1),
    ];
    for (id, mode, origin, dest) in modes {
        graph.insert_corridor(TransportCorridor {
            id: CorridorId(id),
            mode,
            origin,
            destination: dest,
            path: vec![origin, dest],
            distance_km: 4_200.0,
            capacity_kt_day: 250.0,
            conductance_k: 1.0,
            delay_days: u32::from(mode == TransportMode::Maritime) * 6,
            transit_orgs: smallvec![OrganisationId(0), OrganisationId(1), OrganisationId(2)],
            chokepoints_crossed: SmallVec::new(),
            in_transit: VecDeque::new(),
        });
    }
    world.insert_resource(graph);
}
