//! Deterministic Slice 3 society seeding helpers: economic-weight `ActorLedger`s,
//! per-node `HouseholdCashPools`, ISO-A3 regime classification, `1..=6` seat
//! `GovernanceStructure`s, and differentiated 6-axis `IdeologyVector`s.
//!
//! Canonical `IdeologyVector([f32; 6])` axis order:
//! - `[0]` `EconomicOrder` (`-1` State/Collectivist .. `+1` Market/Profit)
//! - `[1]` `GovernanceAuthority` (`-1` Pluralist/Democratic .. `+1` Centralist/Autocratic)
//! - `[2]` `GeopoliticalOrientation` (`-1` Cosmopolitan/Open .. `+1` Nationalist/Protectionist)
//! - `[3]` `TechFrontier` (`-1` Precautionary/Human-First .. `+1` Accelerationist/Transhumanist)
//! - `[4]` `SecurityForce` (`-1` Diplomatic/Pacifist .. `+1` Hawkish/Militarist)
//! - `[5]` `EcologicalHorizon` (`-1` Short-Term Extraction .. `+1` Long-Term Stewardship)

use sim_core::{
    ActorLedger, Agent, AgentCoords, AgentId, GovernanceSeat, GovernanceStructure,
    HouseholdCashPools, IdeologyVector, OrganisationKind, PriorityWeights, SeatDomain,
    SelectorSource, SurfaceNodeId, Temperament,
};
use smallvec::SmallVec;

use crate::world_seed::{CountrySeedProfile, CountrySeedTable, RegimeArchetype};

const TRADE_HUB_ISOS: &[[u8; 3]] = &[
    *b"SGP", *b"ARE", *b"HKG", *b"NLD", *b"CHE", *b"PAN", *b"MLT", *b"LUX", *b"BEL", *b"CYP", *b"IRL",
];

const AUTOCRACY_ISOS: &[[u8; 3]] = &[
    *b"CHN", *b"RUS", *b"SAU", *b"IRN", *b"PRK", *b"BLR", *b"TUR", *b"EGY", *b"VNM", *b"KAZ",
    *b"QAT", *b"KWT", *b"OMN", *b"BHR", *b"VEN", *b"CUB", *b"MMR", *b"SYR", *b"SDN", *b"ERI",
    *b"TKM", *b"UZB", *b"AZE", *b"NIC", *b"DZA", *b"AGO", *b"COG", *b"CMR",
];

const WEALTH_BUCKET_MULTS: [f64; 5] = [0.25, 0.55, 1.00, 2.10, 5.20];

/// Conversion anchor from real-world USD to `commodities.ron` Global Credits (`1 Cr ~ $10,000 USD`).
pub(crate) const CREDIT_PER_USD: f64 = 1.0e-4;

/// Returns a concise human-readable seat title matched to organisation kind and seat domain.
pub(crate) const fn seat_role_title(kind: OrganisationKind, domain: SeatDomain) -> &'static str {
    match kind {
        OrganisationKind::NationState => match domain {
            SeatDomain::Executive => "Head of State",
            SeatDomain::LegislatureBoard => "Legislature",
            SeatDomain::TreasuryFinance => "Treasury",
            SeatDomain::SecurityMilitary => "Defense",
            SeatDomain::OperationsIndustry => "Industry",
            SeatDomain::ScienceCompute => "Science",
            SeatDomain::CivicMedia => "Civic",
        },
        OrganisationKind::Megacorp | OrganisationKind::JointVenture => match domain {
            SeatDomain::Executive => "CEO",
            SeatDomain::LegislatureBoard => "Board Chair",
            SeatDomain::TreasuryFinance => "CFO",
            SeatDomain::OperationsIndustry => "COO",
            SeatDomain::ScienceCompute => "CTO",
            SeatDomain::SecurityMilitary => "CSO",
            SeatDomain::CivicMedia => "Comms",
        },
        OrganisationKind::SubOrg => match domain {
            SeatDomain::Executive => "Director",
            SeatDomain::OperationsIndustry => "Operations",
            SeatDomain::TreasuryFinance => "Finance",
            SeatDomain::SecurityMilitary => "Security",
            SeatDomain::ScienceCompute => "Research",
            SeatDomain::LegislatureBoard => "Oversight",
            SeatDomain::CivicMedia => "Public Affairs",
        },
    }
}

/// Returns a short display prefix (up to two whitespace-delimited words) for non-state agent names.
pub(crate) fn short_org_brand(name: &str) -> String {
    let mut words = name.split_whitespace();
    match (words.next(), words.next()) {
        (Some(a), Some(b)) => format!("{a} {b}"),
        (Some(a), None) => a.to_owned(),
        _ => name.to_owned(),
    }
}

/// Classifies effective `RegimeArchetype` deterministically without mutating `earth_countries.ron`.
pub(crate) fn effective_regime(iso_a3: [u8; 3], fallback: RegimeArchetype) -> RegimeArchetype {
    if fallback != RegimeArchetype::Democracy {
        return fallback;
    }
    if TRADE_HUB_ISOS.contains(&iso_a3) {
        return RegimeArchetype::TradeHub;
    }
    if AUTOCRACY_ISOS.contains(&iso_a3) {
        return RegimeArchetype::Autocracy;
    }
    RegimeArchetype::Democracy
}

/// Looks up a country's index inside `CountrySeedTable` by 3-byte ISO-A3 code.
pub(crate) fn find_country_by_iso(countries: &CountrySeedTable, iso: [u8; 3]) -> Option<usize> {
    countries.countries.iter().position(|c| c.iso_a3 == iso)
}

/// Scales a sovereign `ActorLedger` from population and PPP GDP per capita in Global Credits.
pub(crate) fn compute_country_ledger(profile: &CountrySeedProfile) -> ActorLedger {
    let gdp_usd = profile.gdp_per_capita_ppp.max(1_000.0) * (profile.target_pop_2030.max(500) as f64);
    let gdp_cr = gdp_usd * CREDIT_PER_USD;
    let cash_balance = (gdp_cr * 0.12).clamp(1.0e4, 2.5e9);
    let debt_balance = (gdp_cr * 0.08).clamp(0.0, 1.5e9);
    let credit_limit = (gdp_cr * 0.35).clamp(5.0e4, 1.0e10);
    ActorLedger { cash_balance, debt_balance, credit_limit }
}

/// Scales a non-state organisation `ActorLedger` from USD book value into Global Credits.
pub(crate) fn compute_corp_ledger(book_value_usd: f64) -> ActorLedger {
    let bv_cr = (book_value_usd * CREDIT_PER_USD).max(1.0e5);
    ActorLedger {
        cash_balance: bv_cr * 0.25,
        debt_balance: bv_cr * 0.12,
        credit_limit: bv_cr * 0.65,
    }
}

/// Builds realistic per-node `HouseholdCashPools` in Global Credits skewed by wealth marginals.
pub(crate) fn compute_node_household_cash(
    population: u64,
    gdp_per_capita_ppp: f64,
    wealth_marginal: &[f64; 5],
) -> HouseholdCashPools {
    if population == 0 {
        return HouseholdCashPools { by_wealth_bucket: [0.0; 5] };
    }
    let total_cash = (population as f64) * gdp_per_capita_ppp.max(1_000.0) * CREDIT_PER_USD * 0.02;
    let mut raw = [0.0_f64; 5];
    let mut denom = 0.0_f64;
    for i in 0..5 {
        let w = wealth_marginal[i].max(0.0);
        raw[i] = w * WEALTH_BUCKET_MULTS[i];
        denom += raw[i];
    }
    if denom <= 0.0 {
        return HouseholdCashPools { by_wealth_bucket: [total_cash * 0.2; 5] };
    }
    let mut by_wealth_bucket = [0.0_f64; 5];
    for i in 0..5 {
        by_wealth_bucket[i] = total_cash * (raw[i] / denom);
    }
    HouseholdCashPools { by_wealth_bucket }
}

/// Returns seat count in `1..=5` by economic rank and population so Earth-32k totals `400..=800`.
pub(crate) fn country_seat_count(rank: usize, pop: u64) -> usize {
    if rank < 12 {
        5
    } else if rank < 40 {
        3
    } else if pop >= 100_000 {
        2
    } else {
        1
    }
}

/// Builds normalized `1..=6` governance seats for a sovereign nation.
pub(crate) fn build_country_governance(regime: RegimeArchetype, count: usize) -> GovernanceStructure {
    let templates: [(SeatDomain, f32, SelectorSource); 5] = match regime {
        RegimeArchetype::Democracy => [
            (SeatDomain::Executive, 0.30, SelectorSource::CohortMandate),
            (SeatDomain::LegislatureBoard, 0.25, SelectorSource::CohortMandate),
            (SeatDomain::TreasuryFinance, 0.20, SelectorSource::HierarchicalAppointment),
            (SeatDomain::SecurityMilitary, 0.15, SelectorSource::PeerCooptation),
            (SeatDomain::CivicMedia, 0.10, SelectorSource::CohortMandate),
        ],
        RegimeArchetype::Autocracy => [
            (SeatDomain::Executive, 0.42, SelectorSource::PeerCooptation),
            (SeatDomain::SecurityMilitary, 0.22, SelectorSource::HierarchicalAppointment),
            (SeatDomain::TreasuryFinance, 0.16, SelectorSource::HierarchicalAppointment),
            (SeatDomain::OperationsIndustry, 0.12, SelectorSource::HierarchicalAppointment),
            (SeatDomain::CivicMedia, 0.08, SelectorSource::PeerCooptation),
        ],
        RegimeArchetype::TradeHub => [
            (SeatDomain::Executive, 0.32, SelectorSource::EquityMandate),
            (SeatDomain::TreasuryFinance, 0.26, SelectorSource::EquityMandate),
            (SeatDomain::OperationsIndustry, 0.18, SelectorSource::CohortMandate),
            (SeatDomain::LegislatureBoard, 0.14, SelectorSource::CohortMandate),
            (SeatDomain::ScienceCompute, 0.10, SelectorSource::EquityMandate),
        ],
    };
    build_normalized_governance(&templates[..count.clamp(1, 5)])
}

/// Builds normalized governance seats for a `Megacorp`, `JointVenture`, or `SubOrg`.
pub(crate) fn build_non_state_governance(kind: OrganisationKind, count: usize) -> GovernanceStructure {
    let templates: [(SeatDomain, f32, SelectorSource); 5] = match kind {
        OrganisationKind::Megacorp => [
            (SeatDomain::Executive, 0.32, SelectorSource::EquityMandate),
            (SeatDomain::TreasuryFinance, 0.24, SelectorSource::EquityMandate),
            (SeatDomain::OperationsIndustry, 0.18, SelectorSource::EquityMandate),
            (SeatDomain::ScienceCompute, 0.14, SelectorSource::HierarchicalAppointment),
            (SeatDomain::LegislatureBoard, 0.12, SelectorSource::EquityMandate),
        ],
        OrganisationKind::JointVenture => [
            (SeatDomain::Executive, 0.40, SelectorSource::EquityMandate),
            (SeatDomain::OperationsIndustry, 0.35, SelectorSource::EquityMandate),
            (SeatDomain::TreasuryFinance, 0.25, SelectorSource::EquityMandate),
            (SeatDomain::ScienceCompute, 0.0, SelectorSource::EquityMandate),
            (SeatDomain::LegislatureBoard, 0.0, SelectorSource::EquityMandate),
        ],
        _ => [
            (SeatDomain::Executive, 0.55, SelectorSource::HierarchicalAppointment),
            (SeatDomain::OperationsIndustry, 0.45, SelectorSource::HierarchicalAppointment),
            (SeatDomain::TreasuryFinance, 0.0, SelectorSource::HierarchicalAppointment),
            (SeatDomain::SecurityMilitary, 0.0, SelectorSource::HierarchicalAppointment),
            (SeatDomain::CivicMedia, 0.0, SelectorSource::HierarchicalAppointment),
        ],
    };
    build_normalized_governance(&templates[..count.clamp(1, 5)])
}

fn build_normalized_governance(slice: &[(SeatDomain, f32, SelectorSource)]) -> GovernanceStructure {
    let total: f32 = slice.iter().map(|t| t.1).sum();
    let denom = if total > 0.0 { total } else { 1.0 };
    let mut seats = SmallVec::with_capacity(slice.len());
    for &(domain, w, selector_source) in slice {
        seats.push(GovernanceSeat { domain, power_weight: w / denom, occupant: None, selector_source });
    }
    GovernanceStructure { seats, proposer_seat_index: 0 }
}

/// Returns normalized `PriorityWeights` matched to sovereign regime archetype.
pub(crate) fn country_priorities(regime: RegimeArchetype) -> PriorityWeights {
    match regime {
        RegimeArchetype::Democracy => PriorityWeights {
            industry_expansion: 0.12, utilities_infra: 0.16, logistics_fleets: 0.08,
            social_welfare_civic: 0.26, science_compute: 0.12, military_security: 0.10,
            financial_reserves_ma: 0.08, diplomacy_subsidies: 0.08,
        },
        RegimeArchetype::Autocracy => PriorityWeights {
            industry_expansion: 0.18, utilities_infra: 0.16, logistics_fleets: 0.10,
            social_welfare_civic: 0.12, science_compute: 0.10, military_security: 0.20,
            financial_reserves_ma: 0.08, diplomacy_subsidies: 0.06,
        },
        RegimeArchetype::TradeHub => PriorityWeights {
            industry_expansion: 0.16, utilities_infra: 0.14, logistics_fleets: 0.18,
            social_welfare_civic: 0.14, science_compute: 0.12, military_security: 0.06,
            financial_reserves_ma: 0.12, diplomacy_subsidies: 0.08,
        },
    }
}

/// Returns normalized `PriorityWeights` matched to non-state organisation kind.
pub(crate) fn non_state_priorities(kind: OrganisationKind) -> PriorityWeights {
    match kind {
        OrganisationKind::Megacorp => PriorityWeights {
            industry_expansion: 0.28, utilities_infra: 0.08, logistics_fleets: 0.14,
            social_welfare_civic: 0.02, science_compute: 0.18, military_security: 0.02,
            financial_reserves_ma: 0.24, diplomacy_subsidies: 0.04,
        },
        OrganisationKind::JointVenture => PriorityWeights {
            industry_expansion: 0.24, utilities_infra: 0.16, logistics_fleets: 0.22,
            social_welfare_civic: 0.04, science_compute: 0.12, military_security: 0.02,
            financial_reserves_ma: 0.16, diplomacy_subsidies: 0.04,
        },
        _ => PriorityWeights {
            industry_expansion: 0.18, utilities_infra: 0.20, logistics_fleets: 0.16,
            social_welfare_civic: 0.14, science_compute: 0.10, military_security: 0.10,
            financial_reserves_ma: 0.06, diplomacy_subsidies: 0.06,
        },
    }
}

/// Spawns a crystallized `Agent` with deterministic differentiated ideology and temperament.
pub(crate) fn build_agent(
    id: AgentId,
    name: String,
    home_node: SurfaceNodeId,
    kind: OrganisationKind,
    regime: RegimeArchetype,
    seat: GovernanceSeat,
    seed: u64,
) -> Agent {
    let ideology = build_agent_ideology(kind, regime, seat.selector_source, seat.domain, seed);
    let temperament = build_agent_temperament(kind, regime, seed);
    let (wealth, cash, credit) = match kind {
        OrganisationKind::Megacorp => (4, 8.0e3, 4.0e3),
        OrganisationKind::JointVenture => (4, 4.0e3, 2.0e3),
        _ => (3, 5.0e2, 2.0e2),
    };
    Agent {
        id,
        name,
        home_node,
        coords: AgentCoords {
            emp_status: 1, sector: 4, qual: 4, edu: 3, wealth,
            attitude: 3, health: 3, age: 2, legal: 4, integration: 2,
        },
        ideology,
        temperament,
        ledger: ActorLedger { cash_balance: cash, debt_balance: 0.0, credit_limit: credit },
    }
}

fn build_agent_ideology(
    kind: OrganisationKind,
    regime: RegimeArchetype,
    selector: SelectorSource,
    domain: SeatDomain,
    seed: u64,
) -> IdeologyVector {
    let j = |salt: u64, amp: f32| -> f32 {
        let u = (splitmix64(seed ^ salt) & 0xFFFF) as f32 / 65_535.0;
        (u * 2.0 - 1.0) * amp
    };
    let econ = match (kind, regime, selector) {
        (OrganisationKind::Megacorp, _, _) => (0.675 + j(1, 0.11)).clamp(0.55, 0.80),
        (OrganisationKind::JointVenture, _, _) => (0.48 + j(1, 0.10)).clamp(0.35, 0.62),
        (OrganisationKind::SubOrg, _, _) => (0.18 + j(1, 0.10)).clamp(0.05, 0.35),
        (_, _, SelectorSource::CohortMandate) => (-0.325 + j(1, 0.20)).clamp(-0.55, -0.10),
        (_, RegimeArchetype::TradeHub, SelectorSource::EquityMandate) => (0.38 + j(1, 0.10)).clamp(0.25, 0.50),
        _ => (-0.15 + j(1, 0.15)).clamp(-0.40, 0.10),
    };
    let auth = match (kind, regime) {
        (OrganisationKind::Megacorp | OrganisationKind::JointVenture, _) => (0.28 + j(2, 0.12)).clamp(0.10, 0.48),
        (_, RegimeArchetype::Autocracy) => (0.62 + j(2, 0.15)).clamp(0.40, 0.85),
        (_, RegimeArchetype::Democracy) => (-0.35 + j(2, 0.15)).clamp(-0.60, -0.10),
        (_, RegimeArchetype::TradeHub) => (0.02 + j(2, 0.15)).clamp(-0.20, 0.25),
    };
    let geo = match (kind, regime) {
        (OrganisationKind::Megacorp | OrganisationKind::JointVenture, _) => (-0.45 + j(3, 0.15)).clamp(-0.70, -0.20),
        (_, RegimeArchetype::TradeHub) => (-0.48 + j(3, 0.14)).clamp(-0.70, -0.25),
        (_, RegimeArchetype::Autocracy) => (0.42 + j(3, 0.15)).clamp(0.20, 0.70),
        _ => (0.02 + j(3, 0.18)).clamp(-0.30, 0.30),
    };
    let tech = if domain == SeatDomain::ScienceCompute {
        (0.65 + j(4, 0.12)).clamp(0.45, 0.85)
    } else if kind == OrganisationKind::Megacorp {
        (0.48 + j(4, 0.12)).clamp(0.30, 0.70)
    } else {
        (0.10 + j(4, 0.15)).clamp(-0.15, 0.35)
    };
    let sec = if domain == SeatDomain::SecurityMilitary {
        (0.62 + j(5, 0.14)).clamp(0.40, 0.85)
    } else if kind == OrganisationKind::NationState && regime == RegimeArchetype::Autocracy {
        (0.45 + j(5, 0.12)).clamp(0.25, 0.70)
    } else if kind == OrganisationKind::Megacorp || regime == RegimeArchetype::TradeHub {
        (-0.20 + j(5, 0.12)).clamp(-0.40, 0.05)
    } else {
        (-0.08 + j(5, 0.15)).clamp(-0.35, 0.20)
    };
    let eco = match (kind, selector) {
        (OrganisationKind::Megacorp, _) => (-0.32 + j(6, 0.12)).clamp(-0.52, -0.12),
        (OrganisationKind::JointVenture, _) => (-0.08 + j(6, 0.12)).clamp(-0.28, 0.12),
        (OrganisationKind::NationState, SelectorSource::CohortMandate) => (0.34 + j(6, 0.14)).clamp(0.15, 0.58),
        _ => (0.10 + j(6, 0.14)).clamp(-0.15, 0.35),
    };
    IdeologyVector([econ, auth, geo, tech, sec, eco])
}

fn build_agent_temperament(kind: OrganisationKind, regime: RegimeArchetype, seed: u64) -> Temperament {
    let tweak = ((splitmix64(seed ^ 0x0063) & 0xFF) as f32 / 255.0 - 0.5) * 0.06;
    let (c, s, p) = match (kind, regime) {
        (OrganisationKind::Megacorp | OrganisationKind::JointVenture, _) => (0.20, 0.50 + tweak, 0.30 - tweak),
        (_, RegimeArchetype::Autocracy) => (0.45 + tweak, 0.30, 0.25 - tweak),
        (_, RegimeArchetype::TradeHub) => (0.20, 0.35 + tweak, 0.45 - tweak),
        _ => (0.35 + tweak, 0.25, 0.40 - tweak),
    };
    let sum = c + s + p;
    Temperament { conviction: c / sum, self_interest: s / sum, pragmatism: p / sum }
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}
