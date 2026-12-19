//! Earth-32k `Organisation` hydration: sovereign `NationState`s, `6` global `Megacorp`s,
//! `3` international `JointVenture`s, `4` `SubOrg`s, interlocking-directorate `Agent`s,
//! and balanced non-state `AssetStack` / `ScalarFleetPool` assignment.

use std::collections::HashMap;

use bevy_ecs::prelude::World;
use sim_core::{
    ActorId, AgentId, AssetStack, ClassAArchetype, ClassCFleetKind, Organisation, OrganisationId,
    OrganisationKind, ScalarFleetPool, SurfaceNodeId,
};
use smallvec::SmallVec;

use crate::earth_seed::DataError;
use crate::society_seed::{
    build_agent, build_country_governance, build_non_state_governance, compute_corp_ledger,
    compute_country_ledger, country_priorities, country_seat_count, effective_regime,
    find_country_by_iso, non_state_priorities, seat_role_title, short_org_brand,
};
use crate::solar_system::EARTH_ID;
use crate::world_seed::{CountrySeedTable, RegimeArchetype};

type OrgEquity = SmallVec<[(ActorId, f64); 8]>;
type StackEquity = SmallVec<[(ActorId, f64); 4]>;

/// Handles returned by `spawn_earth_orgs` for chokepoint lookup and non-state asset assignment.
pub(crate) struct EarthOrgRoster {
    pub iso_map: HashMap<String, OrganisationId>,
    pub megacorps: [(OrganisationId, StackEquity); 6],
    pub jvs: [(OrganisationId, StackEquity); 3],
}

struct NonStateSpec {
    name: &'static str,
    kind: OrganisationKind,
    seats: usize,
    home_iso: [u8; 3],
    parent_iso: Option<[u8; 3]>,
    book_value: f64,
    rent_seeking: f32,
    util_floor: f32,
    buffer_ratio: f32,
    shares: &'static [([u8; 3], f64)],
}

const MEGACORP_SPECS: [NonStateSpec; 6] = [
    NonStateSpec {
        name: "Helios Energy Global", kind: OrganisationKind::Megacorp, seats: 5,
        home_iso: *b"USA", parent_iso: None, book_value: 1.8e12,
        rent_seeking: 0.85, util_floor: 0.20, buffer_ratio: 0.20,
        shares: &[(*b"USA", 0.45), (*b"GBR", 0.20), (*b"SAU", 0.20), (*b"DEU", 0.15)],
    },
    NonStateSpec {
        name: "SiliconForge Quantum", kind: OrganisationKind::Megacorp, seats: 5,
        home_iso: *b"JPN", parent_iso: None, book_value: 2.1e12,
        rent_seeking: 0.88, util_floor: 0.18, buffer_ratio: 0.18,
        shares: &[(*b"JPN", 0.35), (*b"USA", 0.35), (*b"KOR", 0.20), (*b"NLD", 0.10)],
    },
    NonStateSpec {
        name: "TerraBio AgriSystems", kind: OrganisationKind::Megacorp, seats: 5,
        home_iso: *b"BRA", parent_iso: None, book_value: 1.2e12,
        rent_seeking: 0.72, util_floor: 0.25, buffer_ratio: 0.24,
        shares: &[(*b"BRA", 0.35), (*b"USA", 0.30), (*b"NLD", 0.20), (*b"IND", 0.15)],
    },
    NonStateSpec {
        name: "Meridian Maritime Holdings", kind: OrganisationKind::Megacorp, seats: 5,
        home_iso: *b"SGP", parent_iso: None, book_value: 1.4e12,
        rent_seeking: 0.80, util_floor: 0.22, buffer_ratio: 0.20,
        shares: &[(*b"SGP", 0.35), (*b"DEU", 0.25), (*b"CHN", 0.25), (*b"JPN", 0.15)],
    },
    NonStateSpec {
        name: "Atlas Heavy Industries", kind: OrganisationKind::Megacorp, seats: 5,
        home_iso: *b"DEU", parent_iso: None, book_value: 1.6e12,
        rent_seeking: 0.78, util_floor: 0.24, buffer_ratio: 0.22,
        shares: &[(*b"DEU", 0.35), (*b"CHN", 0.30), (*b"JPN", 0.20), (*b"KOR", 0.15)],
    },
    NonStateSpec {
        name: "Aurelia Global Capital", kind: OrganisationKind::Megacorp, seats: 5,
        home_iso: *b"CHE", parent_iso: None, book_value: 2.5e12,
        rent_seeking: 0.86, util_floor: 0.15, buffer_ratio: 0.18,
        shares: &[(*b"CHE", 0.35), (*b"USA", 0.35), (*b"GBR", 0.20), (*b"SGP", 0.10)],
    },
];

const JV_SPECS: [NonStateSpec; 3] = [
    NonStateSpec {
        name: "Eurasia Grid & Rail Consortium", kind: OrganisationKind::JointVenture, seats: 3,
        home_iso: *b"DEU", parent_iso: None, book_value: 9.0e11,
        rent_seeking: 0.38, util_floor: 0.40, buffer_ratio: 0.35,
        shares: &[(*b"DEU", 0.40), (*b"CHN", 0.35), (*b"RUS", 0.25)],
    },
    NonStateSpec {
        name: "Indo-Pacific Maritime JV", kind: OrganisationKind::JointVenture, seats: 3,
        home_iso: *b"SGP", parent_iso: None, book_value: 8.5e11,
        rent_seeking: 0.42, util_floor: 0.38, buffer_ratio: 0.32,
        shares: &[(*b"SGP", 0.30), (*b"IND", 0.25), (*b"JPN", 0.25), (*b"AUS", 0.20)],
    },
    NonStateSpec {
        name: "Trans-Atlantic Energy Alliance", kind: OrganisationKind::JointVenture, seats: 3,
        home_iso: *b"USA", parent_iso: None, book_value: 1.0e12,
        rent_seeking: 0.35, util_floor: 0.42, buffer_ratio: 0.36,
        shares: &[(*b"USA", 0.35), (*b"GBR", 0.25), (*b"FRA", 0.20), (*b"CAN", 0.20)],
    },
];

const SUBORG_SPECS: [NonStateSpec; 4] = [
    NonStateSpec {
        name: "Sino-Grid State Bureau", kind: OrganisationKind::SubOrg, seats: 2,
        home_iso: *b"CHN", parent_iso: Some(*b"CHN"), book_value: 4.5e11,
        rent_seeking: 0.05, util_floor: 0.65, buffer_ratio: 0.50,
        shares: &[(*b"CHN", 1.0)],
    },
    NonStateSpec {
        name: "Pacific Maritime Command", kind: OrganisationKind::SubOrg, seats: 2,
        home_iso: *b"USA", parent_iso: Some(*b"USA"), book_value: 4.0e11,
        rent_seeking: 0.05, util_floor: 0.62, buffer_ratio: 0.48,
        shares: &[(*b"USA", 1.0)],
    },
    NonStateSpec {
        name: "Rhine Industrial Agency", kind: OrganisationKind::SubOrg, seats: 2,
        home_iso: *b"DEU", parent_iso: Some(*b"DEU"), book_value: 3.2e11,
        rent_seeking: 0.04, util_floor: 0.60, buffer_ratio: 0.46,
        shares: &[(*b"DEU", 1.0)],
    },
    NonStateSpec {
        name: "Bharat Rail Directorate", kind: OrganisationKind::SubOrg, seats: 2,
        home_iso: *b"IND", parent_iso: Some(*b"IND"), book_value: 2.8e11,
        rent_seeking: 0.03, util_floor: 0.64, buffer_ratio: 0.52,
        shares: &[(*b"IND", 1.0)],
    },
];

pub(crate) fn spawn_earth_orgs(
    world: &mut World,
    countries: &CountrySeedTable,
    country_home: &[Option<u32>],
) -> Result<EarthOrgRoster, DataError> {
    let mut ranked: Vec<(f64, usize)> = countries
        .countries
        .iter()
        .enumerate()
        .map(|(i, c)| (c.gdp_per_capita_ppp.max(1.0) * (c.target_pop_2030 as f64), i))
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut rank_of = vec![0usize; countries.countries.len()];
    for (rank, &(_, idx)) in ranked.iter().enumerate() {
        rank_of[idx] = rank;
    }

    let mut iso_map = HashMap::with_capacity(countries.countries.len());
    let mut next_agent = 0u32;
    let mut tradehub_execs: Vec<AgentId> = Vec::new();

    for (idx, profile) in countries.countries.iter().enumerate() {
        let org_id = OrganisationId(idx as u32);
        iso_map.insert(String::from_utf8_lossy(&profile.iso_a3).into_owned(), org_id);
        let regime = effective_regime(profile.iso_a3, profile.regime_archetype);
        let home_node = SurfaceNodeId {
            body_id: EARTH_ID,
            node_index: country_home.get(idx).copied().flatten().unwrap_or(0),
        };
        let mut governance = build_country_governance(regime, country_seat_count(rank_of[idx], profile.target_pop_2030));
        for (s_idx, seat) in governance.seats.iter_mut().enumerate() {
            let aid = AgentId(next_agent);
            next_agent += 1;
            seat.occupant = Some(aid);
            if regime == RegimeArchetype::TradeHub && s_idx == 0 {
                tradehub_execs.push(aid);
            }
            let seed = (u64::from(org_id.0) << 16) ^ (s_idx as u64) ^ 0x000A_11CE;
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

    let mut next_org = countries.countries.len() as u32;
    let mut mc_agents: Vec<AgentId> = Vec::with_capacity(6);
    let mut megacorps = Vec::with_capacity(6);
    for (i, spec) in MEGACORP_SPECS.iter().enumerate() {
        let interlock = match i {
            1 => Some(mc_agents[0]),
            3 | 5 => tradehub_execs.pop(),
            _ => None,
        };
        let (oid, eq, first_agent) = spawn_non_state(world, countries, country_home, &mut next_org, &mut next_agent, spec, interlock)?;
        mc_agents.push(first_agent);
        megacorps.push((oid, eq));
    }
    let mut jvs = Vec::with_capacity(3);
    let jv_interlocks = [Some(mc_agents[4]), Some(mc_agents[3]), Some(mc_agents[0])];
    for (spec, interlock) in JV_SPECS.iter().zip(jv_interlocks) {
        let (oid, eq, _) = spawn_non_state(world, countries, country_home, &mut next_org, &mut next_agent, spec, interlock)?;
        jvs.push((oid, eq));
    }
    for spec in &SUBORG_SPECS {
        spawn_non_state(world, countries, country_home, &mut next_org, &mut next_agent, spec, None)?;
    }

    Ok(EarthOrgRoster {
        iso_map,
        megacorps: megacorps.try_into().expect("6 megacorps"),
        jvs: jvs.try_into().expect("3 jvs"),
    })
}

fn spawn_non_state(
    world: &mut World,
    countries: &CountrySeedTable,
    country_home: &[Option<u32>],
    next_org: &mut u32,
    next_agent: &mut u32,
    spec: &NonStateSpec,
    interlock_seat_1: Option<AgentId>,
) -> Result<(OrganisationId, StackEquity, AgentId), DataError> {
    let org_id = OrganisationId(*next_org);
    *next_org += 1;
    let home_idx = find_country_by_iso(countries, spec.home_iso).unwrap_or(0);
    let parent_org_id = spec.parent_iso.map(|iso| OrganisationId(find_country_by_iso(countries, iso).unwrap_or(0) as u32));
    let home_node = SurfaceNodeId {
        body_id: EARTH_ID,
        node_index: country_home.get(home_idx).copied().flatten().unwrap_or(0),
    };
    let equity_shares = build_equity_shares(countries, spec.shares);
    let mut governance = build_non_state_governance(spec.kind, spec.seats);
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
        let seed = (u64::from(org_id.0) << 16) ^ (s_idx as u64) ^ 0x00C0_FFEE;
        let name = format!("{} {}", short_org_brand(spec.name), seat_role_title(spec.kind, seat.domain));
        world.spawn(build_agent(aid, name, home_node, spec.kind, RegimeArchetype::TradeHub, *seat, seed));
    }
    governance.validate()?;
    world.spawn(Organisation {
        id: org_id,
        iso_code: None,
        name: spec.name.to_string(),
        kind: spec.kind,
        parent_org_id,
        home_nation_id: Some(OrganisationId(home_idx as u32)),
        ledger: compute_corp_ledger(spec.book_value),
        equity_shares: equity_shares.clone(),
        priorities: non_state_priorities(spec.kind),
        governance,
        rent_seeking: spec.rent_seeking,
        utilization_floor: spec.util_floor,
        target_buffer_ratio: spec.buffer_ratio,
    });
    let stack_equity: StackEquity = equity_shares.iter().copied().collect();
    Ok((org_id, stack_equity, exec_id))
}

fn build_equity_shares(countries: &CountrySeedTable, spec_shares: &[([u8; 3], f64)]) -> OrgEquity {
    let mut out: OrgEquity = SmallVec::new();
    for &(iso, weight) in spec_shares {
        let idx = find_country_by_iso(countries, iso).unwrap_or(0);
        let actor = ActorId::Organisation(OrganisationId(idx as u32));
        if let Some((_, existing)) = out.iter_mut().find(|(a, _)| *a == actor) {
            *existing += weight;
        } else {
            out.push((actor, weight));
        }
    }
    let sum: f64 = out.iter().map(|(_, w)| *w).sum();
    if sum > 0.0 {
        for (_, w) in &mut out {
            *w /= sum;
        }
    }
    out
}

/// Assigns a balanced deterministic subset of non-essential industrial, logistics,
/// and corporate `AssetStack`s to `Megacorp`s and `JointVenture`s for Option C rent.
pub(crate) fn reassign_non_state_assets(world: &mut World, roster: &EarthOrgRoster) {
    let mut q = world.query::<&mut AssetStack>();
    for mut stack in q.iter_mut(world) {
        let idx = stack.key.node_id.node_index;
        let pick: Option<&(OrganisationId, StackEquity)> = match stack.key.archetype {
            ClassAArchetype::FinancialHub | ClassAArchetype::RetailHub | ClassAArchetype::MediaHub
                if idx.is_multiple_of(2) => Some(&roster.megacorps[5]),
            ClassAArchetype::TransportHub | ClassAArchetype::Warehouse if idx.is_multiple_of(3) => {
                if idx.is_multiple_of(2) { Some(&roster.megacorps[3]) } else { Some(&roster.jvs[1]) }
            }
            ClassAArchetype::HeavyYard | ClassAArchetype::Manufacturer if idx.is_multiple_of(3) => {
                if idx.is_multiple_of(2) { Some(&roster.megacorps[4]) } else { Some(&roster.jvs[0]) }
            }
            ClassAArchetype::Processor if idx.is_multiple_of(3) => Some(&roster.megacorps[4]),
            ClassAArchetype::AgriProducer if idx.is_multiple_of(4) => Some(&roster.megacorps[2]),
            ClassAArchetype::Extractor if idx.is_multiple_of(3) => {
                if idx.is_multiple_of(2) { Some(&roster.megacorps[0]) } else { Some(&roster.jvs[2]) }
            }
            ClassAArchetype::ComputeNode if idx.is_multiple_of(5) => Some(&roster.megacorps[1]),
            _ => None,
        };
        if let Some((org_id, shares)) = pick {
            stack.key.owner_org_id = *org_id;
            stack.equity_shares.clone_from(shares);
        }
    }
}

/// Assigns a deterministic subset of `ScalarFleetPool`s to maritime/logistics orgs.
pub(crate) fn reassign_non_state_fleets(world: &mut World, roster: &EarthOrgRoster) {
    let mut q = world.query::<&mut ScalarFleetPool>();
    for mut pool in q.iter_mut(world) {
        let pick = match (pool.kind, pool.id.0 % 4) {
            (ClassCFleetKind::MerchantFleetPool, 2) => Some(&roster.megacorps[3]),
            (ClassCFleetKind::MerchantFleetPool, 3) => Some(&roster.jvs[1]),
            (ClassCFleetKind::AirCargoFleetPool, 3) => Some(&roster.megacorps[4]),
            _ => None,
        };
        if let Some((org_id, shares)) = pick {
            pool.owner_org_id = *org_id;
            pool.equity_shares.clone_from(shares);
        }
    }
}
