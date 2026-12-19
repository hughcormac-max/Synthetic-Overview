//! Earth-32k Option 1 `SubOrg` hydration: 36 lightweight institutional bureaus
//! (24 sovereign ministries/commands + 12 internal `Megacorp` divisions) with
//! 100% parent equity, zero `AssetStack`/`ScalarFleetPool` ownership, and tuned
//! ideological divergence for Schmitt-trigger `SubOrgDivergenceState`.

use bevy_ecs::prelude::World;
use sim_core::{
    ActorId, ActorLedger, Agent, AgentCoords, AgentId, GovernanceSeat, GovernanceStructure,
    IdeologyVector, Organisation, OrganisationId, OrganisationKind, PriorityWeights, SeatDomain,
    SelectorSource, SurfaceNodeId, Temperament,
};
use smallvec::{SmallVec, smallvec};

use crate::earth_seed::DataError;
use crate::society_seed::{
    compute_corp_ledger, effective_regime, find_country_by_iso, seat_role_title, short_org_brand,
};
use crate::solar_system::EARTH_ID;
use crate::world_seed::{CountrySeedTable, RegimeArchetype};

#[derive(Clone, Copy)]
enum ParentRef {
    Nation([u8; 3]),
    Megacorp(usize, [u8; 3]),
}

#[derive(Clone, Copy)]
enum Mandate {
    EnergyGrid, EnergyCivic, MaritimeDefense, MaritimeLogistics, ComputeScience,
    ComputeBoard, TreasuryCivic, RiskSecurity, LogisticsSupply, IndustryOps,
}

struct SubOrgSpec {
    name: &'static str,
    parent: ParentRef,
    mandate: Mandate,
    book_value: f64,
    rent_seeking: f32,
    util_floor: f32,
    buffer_ratio: f32,
    /// Offset applied to parent archetype baseline `[econ, auth, geo, tech, sec, eco]`.
    ideology_offset: [f32; 6],
    conviction: f32,
}

const fn nat(name: &'static str, iso: [u8; 3], mandate: Mandate, bv: f64, off: [f32; 6], conv: f32) -> SubOrgSpec {
    SubOrgSpec { name, parent: ParentRef::Nation(iso), mandate, book_value: bv, rent_seeking: 0.05, util_floor: 0.62, buffer_ratio: 0.48, ideology_offset: off, conviction: conv }
}

const fn mc(name: &'static str, idx: usize, iso: [u8; 3], mandate: Mandate, bv: f64, off: [f32; 6], conv: f32) -> SubOrgSpec {
    SubOrgSpec { name, parent: ParentRef::Megacorp(idx, iso), mandate, book_value: bv, rent_seeking: 0.22, util_floor: 0.45, buffer_ratio: 0.35, ideology_offset: off, conviction: conv }
}

const SUBORG_SPECS: [SubOrgSpec; 36] = [
    // --- 4 preserved sovereign bureaus ---
    nat("Sino-Grid State Bureau", *b"CHN", Mandate::EnergyGrid, 4.5e11, [0.42, -0.35, -0.30, 0.55, -0.42, 0.38], 0.62),
    nat("Pacific Maritime Command", *b"USA", Mandate::MaritimeDefense, 4.0e11, [1.15, 1.30, 0.85, 0.15, 1.15, -1.05], 0.90),
    nat("Rhine Industrial Agency", *b"DEU", Mandate::IndustryOps, 3.2e11, [0.52, 0.40, -0.32, 0.48, -0.25, -0.18], 0.60),
    nat("Bharat Rail Directorate", *b"IND", Mandate::LogisticsSupply, 2.8e11, [-0.28, 0.42, 0.48, 0.35, 0.22, 0.18], 0.58),
    // --- 20 additional sovereign ministries & commands ---
    nat("US Strategic Compute Directorate", *b"USA", Mandate::ComputeScience, 3.4e11, [0.32, 0.24, -0.32, 0.64, 0.14, -0.14], 0.60),
    nat("US Federal Energy & Grid Authority", *b"USA", Mandate::EnergyGrid, 3.1e11, [0.32, 0.36, 0.24, 0.35, -0.18, 0.34], 0.58),
    nat("PLA Aerospace & Maritime Command", *b"CHN", Mandate::MaritimeDefense, 3.8e11, [0.44, 0.16, 0.28, 0.68, 0.52, -0.50], 0.64),
    nat("China Frontier Compute Academy", *b"CHN", Mandate::ComputeScience, 3.0e11, [0.68, -0.52, -0.58, 0.72, -0.48, 0.32], 0.66),
    nat("ISRO & National Compute Mission", *b"IND", Mandate::ComputeScience, 2.2e11, [0.38, 0.28, -0.34, 0.68, 0.12, 0.26], 0.60),
    nat("Indian Ocean Naval Command", *b"IND", Mandate::MaritimeLogistics, 2.4e11, [0.35, 0.55, 0.52, 0.18, 0.68, -0.30], 0.64),
    nat("Bundesnetz Energy & Civic Agency", *b"DEU", Mandate::EnergyCivic, 2.6e11, [-0.36, 0.26, -0.24, 0.38, -0.38, 0.52], 0.58),
    nat("METI Advanced Compute Bureau", *b"JPN", Mandate::ComputeBoard, 2.7e11, [0.42, 0.24, -0.32, 0.58, -0.14, -0.10], 0.60),
    nat("Japan Maritime Self-Defense Logistics", *b"JPN", Mandate::MaritimeLogistics, 2.3e11, [0.32, 0.52, 0.42, 0.22, 0.64, -0.24], 0.62),
    nat("UK National Grid & Energy Office", *b"GBR", Mandate::EnergyGrid, 2.2e11, [0.30, 0.24, -0.28, 0.42, -0.30, 0.44], 0.58),
    nat("Royal Maritime & Trade Security", *b"GBR", Mandate::MaritimeDefense, 2.1e11, [0.46, 0.58, 0.38, 0.18, 0.68, -0.32], 0.64),
    nat("CEA Nuclear & Grid Directorate", *b"FRA", Mandate::EnergyCivic, 2.5e11, [0.76, 0.85, 0.20, 0.52, 0.30, -0.50], 0.74),
    nat("CNRS Frontier Research Council", *b"FRA", Mandate::ComputeScience, 1.9e11, [-0.34, -0.28, -0.52, 0.66, -0.44, 0.46], 0.60),
    nat("Rosenergo Arctic Grid Directorate", *b"RUS", Mandate::EnergyGrid, 2.4e11, [0.44, 0.18, -0.32, 0.48, -0.36, -0.40], 0.62),
    nat("Northern Fleet Maritime Command", *b"RUS", Mandate::MaritimeDefense, 2.6e11, [0.80, -0.90, -0.84, 0.32, -0.74, 0.20], 0.76),
    nat("Eletrobras & Basin Grid Authority", *b"BRA", Mandate::EnergyGrid, 1.8e11, [-0.36, 0.38, 0.32, 0.36, -0.34, 0.58], 0.62),
    nat("Brazil Agro-Civic Treasury Board", *b"BRA", Mandate::TreasuryCivic, 1.7e11, [0.42, 0.20, -0.32, 0.18, -0.30, 0.32], 0.58),
    nat("Korea Semiconductor & Compute Board", *b"KOR", Mandate::ComputeBoard, 2.5e11, [0.74, 0.72, -0.46, 0.62, -0.18, -0.56], 0.72),
    nat("ROK Maritime & Shipyard Command", *b"KOR", Mandate::MaritimeLogistics, 2.0e11, [0.36, 0.50, 0.40, 0.26, 0.62, -0.24], 0.62),
    nat("Arabian Energy & Desalination Authority", *b"SAU", Mandate::EnergyCivic, 2.3e11, [-0.62, -1.02, -0.92, 0.48, -0.88, 0.68], 0.80),
    // --- 12 internal Megacorp divisions (2 per Megacorp) ---
    mc("Helios Grid Labs", 0, *b"USA", Mandate::ComputeScience, 1.8e11, [-0.52, -0.42, -0.28, 0.48, -0.18, 0.62], 0.68),
    mc("Helios Extraction Security", 0, *b"USA", Mandate::RiskSecurity, 1.4e11, [-0.72, 0.76, 1.05, -0.58, 1.08, -0.35], 0.74),
    mc("SiliconForge Frontier AI", 1, *b"JPN", Mandate::ComputeScience, 2.2e11, [-1.55, -0.88, 1.10, -1.18, 0.62, 1.24], 0.88),
    mc("SiliconForge Fab Supply", 1, *b"JPN", Mandate::LogisticsSupply, 1.6e11, [-0.42, 0.38, 0.44, -0.28, 0.34, 0.46], 0.66),
    mc("TerraBio Genomics R&D", 2, *b"BRA", Mandate::ComputeScience, 1.3e11, [-0.54, -0.36, 0.24, 0.42, -0.22, 0.64], 0.68),
    mc("TerraBio Cold-Chain Logistics", 2, *b"BRA", Mandate::LogisticsSupply, 1.1e11, [-0.36, 0.42, 0.38, -0.26, 0.28, 0.48], 0.66),
    mc("Meridian Route Analytics", 3, *b"SGP", Mandate::ComputeBoard, 1.4e11, [-0.44, -0.38, -0.24, 0.46, -0.20, 0.56], 0.66),
    mc("Meridian Maritime Security", 3, *b"SGP", Mandate::RiskSecurity, 1.3e11, [-0.78, 0.74, 1.02, -0.52, 1.08, 0.28], 0.74),
    mc("Atlas Autonomous Robotics", 4, *b"DEU", Mandate::ComputeBoard, 1.6e11, [-1.08, -0.68, 0.72, 0.48, -0.22, 1.02], 0.74),
    mc("Atlas Heavy Transport Division", 4, *b"DEU", Mandate::LogisticsSupply, 1.5e11, [-0.46, 0.48, 0.50, -0.30, 0.42, 0.48], 0.68),
    mc("Aurelia Quant Compute Group", 5, *b"CHE", Mandate::ComputeScience, 1.9e11, [-0.46, -0.34, -0.26, 0.48, -0.22, 0.52], 0.66),
    mc("Aurelia Sovereign Risk & Security", 5, *b"CHE", Mandate::RiskSecurity, 1.7e11, [-1.60, 0.90, 1.45, -1.05, 1.25, 1.10], 0.90),
];

/// Spawns all 36 Earth Option 1 `SubOrg`s with 100% parent equity and zero asset ownership.
pub(crate) fn spawn_earth_suborgs(
    world: &mut World,
    countries: &CountrySeedTable,
    country_home: &[Option<u32>],
    megacorp_ids: &[OrganisationId; 6],
    next_org: &mut u32,
    next_agent: &mut u32,
) -> Result<(), DataError> {
    for spec in &SUBORG_SPECS {
        spawn_single_suborg(world, countries, country_home, megacorp_ids, next_org, next_agent, spec)?;
    }
    Ok(())
}

fn spawn_single_suborg(
    world: &mut World,
    countries: &CountrySeedTable,
    country_home: &[Option<u32>],
    megacorp_ids: &[OrganisationId; 6],
    next_org: &mut u32,
    next_agent: &mut u32,
    spec: &SubOrgSpec,
) -> Result<(), DataError> {
    let org_id = OrganisationId(*next_org);
    *next_org += 1;
    let (parent_id, home_idx, regime, is_mc) = match spec.parent {
        ParentRef::Nation(iso) => {
            let idx = find_country_by_iso(countries, iso).unwrap_or(0);
            let reg = effective_regime(countries.countries[idx].iso_a3, countries.countries[idx].regime_archetype);
            (OrganisationId(idx as u32), idx, reg, false)
        }
        ParentRef::Megacorp(mc_idx, iso) => {
            let idx = find_country_by_iso(countries, iso).unwrap_or(0);
            (megacorp_ids[mc_idx], idx, RegimeArchetype::TradeHub, true)
        }
    };
    let home_node = SurfaceNodeId {
        body_id: EARTH_ID,
        node_index: country_home.get(home_idx).copied().flatten().unwrap_or(0),
    };
    let mut governance = build_suborg_governance(spec.mandate, is_mc && spec.conviction < 0.72);
    for (s_idx, seat) in governance.seats.iter_mut().enumerate() {
        let aid = AgentId(*next_agent);
        *next_agent += 1;
        seat.occupant = Some(aid);
        let seed = (u64::from(org_id.0) << 16) ^ (s_idx as u64) ^ 0x50B0_1260;
        let name = format!("{} {}", short_org_brand(spec.name), seat_role_title(OrganisationKind::SubOrg, seat.domain));
        world.spawn(build_suborg_agent(aid, name, home_node, is_mc, regime, spec, seed));
    }
    governance.validate()?;
    world.spawn(Organisation {
        id: org_id, iso_code: None, name: spec.name.to_string(), kind: OrganisationKind::SubOrg,
        parent_org_id: Some(parent_id), home_nation_id: Some(OrganisationId(home_idx as u32)),
        ledger: compute_corp_ledger(spec.book_value),
        equity_shares: smallvec![(ActorId::Organisation(parent_id), 1.0)],
        priorities: build_suborg_priorities(spec.mandate), governance,
        rent_seeking: spec.rent_seeking, utilization_floor: spec.util_floor, target_buffer_ratio: spec.buffer_ratio,
    });
    Ok(())
}

fn build_suborg_governance(mandate: Mandate, use_equity_selector: bool) -> GovernanceStructure {
    let sel = if use_equity_selector { SelectorSource::EquityMandate } else { SelectorSource::HierarchicalAppointment };
    let raw: &[(SeatDomain, f32)] = match mandate {
        Mandate::EnergyGrid | Mandate::LogisticsSupply | Mandate::IndustryOps => &[(SeatDomain::Executive, 0.55), (SeatDomain::OperationsIndustry, 0.45)],
        Mandate::EnergyCivic => &[(SeatDomain::Executive, 0.45), (SeatDomain::OperationsIndustry, 0.30), (SeatDomain::CivicMedia, 0.25)],
        Mandate::MaritimeDefense => &[(SeatDomain::Executive, 0.45), (SeatDomain::SecurityMilitary, 0.35), (SeatDomain::OperationsIndustry, 0.20)],
        Mandate::MaritimeLogistics | Mandate::RiskSecurity => &[(SeatDomain::Executive, 0.55), (SeatDomain::SecurityMilitary, 0.45)],
        Mandate::ComputeScience => &[(SeatDomain::Executive, 0.45), (SeatDomain::ScienceCompute, 0.35), (SeatDomain::TreasuryFinance, 0.20)],
        Mandate::ComputeBoard => &[(SeatDomain::Executive, 0.55), (SeatDomain::ScienceCompute, 0.45)],
        Mandate::TreasuryCivic => &[(SeatDomain::Executive, 0.45), (SeatDomain::TreasuryFinance, 0.35), (SeatDomain::CivicMedia, 0.20)],
    };
    let sum: f32 = raw.iter().map(|t| t.1).sum();
    let seats: SmallVec<[GovernanceSeat; 6]> = raw.iter()
        .map(|&(domain, w)| GovernanceSeat { domain, power_weight: w / sum, occupant: None, selector_source: sel })
        .collect();
    GovernanceStructure { seats, proposer_seat_index: 0 }
}

fn build_suborg_priorities(mandate: Mandate) -> PriorityWeights {
    let p = match mandate {
        Mandate::EnergyGrid | Mandate::EnergyCivic => [0.14, 0.34, 0.08, 0.14, 0.10, 0.06, 0.08, 0.06],
        Mandate::MaritimeDefense | Mandate::MaritimeLogistics | Mandate::RiskSecurity => [0.10, 0.10, 0.24, 0.04, 0.08, 0.32, 0.06, 0.06],
        Mandate::ComputeScience | Mandate::ComputeBoard => [0.14, 0.12, 0.04, 0.06, 0.42, 0.06, 0.10, 0.06],
        Mandate::TreasuryCivic => [0.10, 0.14, 0.08, 0.28, 0.06, 0.04, 0.20, 0.10],
        Mandate::LogisticsSupply | Mandate::IndustryOps => [0.28, 0.18, 0.26, 0.06, 0.06, 0.04, 0.08, 0.04],
    };
    PriorityWeights {
        industry_expansion: p[0], utilities_infra: p[1], logistics_fleets: p[2], social_welfare_civic: p[3],
        science_compute: p[4], military_security: p[5], financial_reserves_ma: p[6], diplomacy_subsidies: p[7],
    }
}

fn build_suborg_agent(
    id: AgentId, name: String, home_node: SurfaceNodeId, is_mc: bool,
    regime: RegimeArchetype, spec: &SubOrgSpec, seed: u64,
) -> Agent {
    let base: [f32; 6] = if is_mc {
        [0.68, 0.26, -0.45, 0.50, -0.20, -0.32]
    } else {
        match regime {
            RegimeArchetype::Autocracy => [-0.18, 0.62, 0.42, 0.12, 0.46, 0.12],
            RegimeArchetype::TradeHub => [0.22, 0.02, -0.46, 0.14, -0.18, 0.08],
            RegimeArchetype::Democracy => [-0.28, -0.35, 0.02, 0.12, -0.05, 0.28],
        }
    };
    let mut axes = [0.0_f32; 6];
    for i in 0..6 {
        let jitter = ((splitmix64(seed ^ (i as u64 + 1)) & 0xFFFF) as f32 / 65_535.0 * 2.0 - 1.0) * 0.04;
        axes[i] = (base[i] + spec.ideology_offset[i] + jitter).clamp(-1.0, 1.0);
    }
    let c = spec.conviction.clamp(0.15, 0.92);
    let rem = 1.0 - c;
    let (wealth, cash, credit) = if is_mc { (4, 1.5e3, 7.5e2) } else { (3, 5.0e2, 2.0e2) };
    Agent {
        id, name, home_node,
        coords: AgentCoords { emp_status: 1, sector: 4, qual: 4, edu: 3, wealth, attitude: 3, health: 3, age: 2, legal: 4, integration: 2 },
        ideology: IdeologyVector(axes),
        temperament: Temperament { conviction: c, self_interest: rem * 0.35, pragmatism: rem * 0.65 },
        ledger: ActorLedger { cash_balance: cash, debt_balance: 0.0, credit_limit: credit },
    }
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}
