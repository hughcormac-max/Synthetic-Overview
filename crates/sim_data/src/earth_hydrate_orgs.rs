//! Country `Organisation` and governance-seat hydration helpers for 32k Earth.

use std::collections::HashMap;

use bevy_ecs::prelude::World;
use sim_core::{
    ActorLedger, Agent, AgentCoords, AgentId, GovernanceSeat, GovernanceStructure, IdeologyVector,
    Organisation, OrganisationId, OrganisationKind, PriorityWeights, SeatDomain, SelectorSource,
    SurfaceNodeId, Temperament,
};
use smallvec::{SmallVec, smallvec};

use crate::earth_seed::DataError;
use crate::solar_system::EARTH_ID;
use crate::world_seed::{CountrySeedTable, RegimeArchetype};

pub(crate) fn spawn_country_orgs(
    world: &mut World,
    countries: &CountrySeedTable,
    country_home: &[Option<u32>],
) -> Result<HashMap<String, OrganisationId>, DataError> {
    let mut iso_map = HashMap::with_capacity(countries.countries.len());
    let mut next_agent = 0u32;
    for (idx, profile) in countries.countries.iter().enumerate() {
        let org_id = OrganisationId(idx as u32);
        let iso_str = String::from_utf8_lossy(&profile.iso_a3).into_owned();
        iso_map.insert(iso_str, org_id);
        let home_node = SurfaceNodeId {
            body_id: EARTH_ID,
            node_index: country_home.get(idx).copied().flatten().unwrap_or(0),
        };
        let mut governance = default_governance(profile.regime_archetype);
        for seat in &mut governance.seats {
            let aid = AgentId(next_agent);
            next_agent += 1;
            seat.occupant = Some(aid);
            world.spawn(default_official(aid, &profile.name, home_node));
        }
        governance.validate()?;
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
            governance,
            rent_seeking: 0.0,
            utilization_floor: 0.65,
            target_buffer_ratio: 0.45,
        });
    }
    Ok(iso_map)
}

fn default_official(id: AgentId, country_name: &str, home_node: SurfaceNodeId) -> Agent {
    Agent {
        id,
        name: format!("{country_name} Official {}", id.0),
        home_node,
        coords: AgentCoords {
            emp_status: 1, sector: 4, qual: 4, edu: 3, wealth: 3,
            attitude: 3, health: 3, age: 2, legal: 4, integration: 2,
        },
        ideology: IdeologyVector([0.0; 6]),
        temperament: Temperament::default(),
        ledger: ActorLedger { cash_balance: 5.0e6, debt_balance: 0.0, credit_limit: 2.0e6 },
    }
}

fn default_governance(regime: RegimeArchetype) -> GovernanceStructure {
    let seats = match regime {
        RegimeArchetype::Democracy => smallvec![
            GovernanceSeat { domain: SeatDomain::Executive, power_weight: 0.5, occupant: None, selector_source: SelectorSource::CohortMandate },
            GovernanceSeat { domain: SeatDomain::TreasuryFinance, power_weight: 0.5, occupant: None, selector_source: SelectorSource::HierarchicalAppointment },
        ],
        RegimeArchetype::Autocracy => smallvec![
            GovernanceSeat { domain: SeatDomain::Executive, power_weight: 0.65, occupant: None, selector_source: SelectorSource::PeerCooptation },
            GovernanceSeat { domain: SeatDomain::SecurityMilitary, power_weight: 0.35, occupant: None, selector_source: SelectorSource::HierarchicalAppointment },
        ],
        RegimeArchetype::TradeHub => smallvec![
            GovernanceSeat { domain: SeatDomain::Executive, power_weight: 0.55, occupant: None, selector_source: SelectorSource::EquityMandate },
            GovernanceSeat { domain: SeatDomain::TreasuryFinance, power_weight: 0.45, occupant: None, selector_source: SelectorSource::CohortMandate },
        ],
    };
    GovernanceStructure { seats, proposer_seat_index: 0 }
}
