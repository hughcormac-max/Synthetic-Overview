//! 4-driver `Agent` preference blender, equity-derived `portfolio_bias`,
//! seat-specific `selectorate_pressure`, and external/parent leverage.
//!
//! Canonical `IdeologyVector([f32; 6])` axes:
//! - `[0]` `EconomicOrder` (`-1` State/Collectivist .. `+1` Market/Profit)
//! - `[1]` `GovernanceAuthority` (`-1` Pluralist/Democratic .. `+1` Centralist/Autocratic)
//! - `[2]` `GeopoliticalOrientation` (`-1` Cosmopolitan/Open .. `+1` Nationalist/Protectionist)
//! - `[3]` `TechFrontier` (`-1` Precautionary/Human-First .. `+1` Accelerationist/Transhumanist)
//! - `[4]` `SecurityForce` (`-1` Diplomatic/Pacifist .. `+1` Hawkish/Militarist)
//! - `[5]` `EcologicalHorizon` (`-1` Short-Term Extraction .. `+1` Long-Term Stewardship)

use std::collections::BTreeMap;

use crate::governance::{
    DivergenceStatus, GovernanceSeat, Organisation, SeatDomain, SelectorSource,
    SubOrgDivergenceState,
};
use crate::society::Agent;
use crate::types::{ActorId, AgentId, OrganisationId};

/// Canonical ideology axis indices matching the unified governance model.
pub const AXIS_ECONOMIC_ORDER: usize = 0;
pub const AXIS_GOVERNANCE_AUTHORITY: usize = 1;
pub const AXIS_GEOPOLITICAL: usize = 2;
pub const AXIS_TECH_FRONTIER: usize = 3;
pub const AXIS_SECURITY_FORCE: usize = 4;
pub const AXIS_ECOLOGICAL_HORIZON: usize = 5;

/// Aggregated sovereign-node society and power-headroom signal for one `Organisation`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct OrgSocietySignal {
    pub mean_unrest: f32,
    pub unemployment_rate: f32,
    pub has_tight_power: bool,
}

/// Computes the exact 4-driver effective stance vector for an `Agent` sitting in a
/// `GovernanceSeat`:
/// `normalize(conviction * ideology + self_interest * portfolio_bias + pragmatism * selectorate_pressure + external_leverage)`.
///
/// Zero-norm or non-finite inputs safely yield `[0.0; 6]`.
pub fn compute_effective_stance(
    agent: &Agent,
    _seat: &GovernanceSeat,
    portfolio_bias: [f32; 6],
    selectorate_pressure: [f32; 6],
    external_leverage: [f32; 6],
) -> [f32; 6] {
    let conv = sanitize_nonneg(agent.temperament.conviction);
    let self_int = sanitize_nonneg(agent.temperament.self_interest);
    let prag = sanitize_nonneg(agent.temperament.pragmatism);

    let mut combined = [0.0_f32; 6];
    for i in 0..6 {
        let term = conv * sanitize_finite(agent.ideology.0[i])
            + self_int * sanitize_finite(portfolio_bias[i])
            + prag * sanitize_finite(selectorate_pressure[i])
            + sanitize_finite(external_leverage[i]);
        combined[i] = sanitize_finite(term);
    }
    normalize_stance(combined)
}

/// Normalizes a 6-axis stance vector to unit L2 norm; returns `[0.0; 6]` for zero-norm inputs.
pub fn normalize_stance(v: [f32; 6]) -> [f32; 6] {
    let norm_sq: f64 = v
        .iter()
        .map(|&x| {
            let f = f64::from(sanitize_finite(x));
            f * f
        })
        .sum();
    if !norm_sq.is_finite() || norm_sq <= 1.0e-12 {
        return [0.0; 6];
    }
    let inv_norm = 1.0 / norm_sq.sqrt();
    let mut out = [0.0_f32; 6];
    for i in 0..6 {
        out[i] = (f64::from(sanitize_finite(v[i])) * inv_norm) as f32;
    }
    out
}

/// Computes the dot product of two 6-axis stance vectors in `f64` precision.
pub fn dot_stance(a: [f32; 6], b: [f32; 6]) -> f32 {
    let mut sum = 0.0_f64;
    for i in 0..6 {
        sum += f64::from(sanitize_finite(a[i])) * f64::from(sanitize_finite(b[i]));
    }
    if sum.is_finite() { sum as f32 } else { 0.0 }
}

/// Computes personal `portfolio_bias` for every crystallized `Agent` from equity shares and ledger.
pub(crate) fn compute_agent_portfolio_biases(
    agents: &BTreeMap<AgentId, Agent>,
    orgs: &BTreeMap<OrganisationId, Organisation>,
    asset_equity_by_agent: &BTreeMap<AgentId, f64>,
    fleet_equity_by_agent: &BTreeMap<AgentId, f64>,
) -> BTreeMap<AgentId, [f32; 6]> {
    let mut org_equity_by_agent: BTreeMap<AgentId, f64> = BTreeMap::new();
    for org in orgs.values() {
        for &(actor, share) in &org.equity_shares {
            if let ActorId::Agent(aid) = actor
                && share.is_finite()
                && share > 0.0
            {
                *org_equity_by_agent.entry(aid).or_insert(0.0) += share;
            }
        }
    }

    let mut biases = BTreeMap::new();
    for (&aid, agent) in agents {
        let org_eq = org_equity_by_agent.get(&aid).copied().unwrap_or(0.0);
        let asset_eq = asset_equity_by_agent.get(&aid).copied().unwrap_or(0.0);
        let fleet_eq = fleet_equity_by_agent.get(&aid).copied().unwrap_or(0.0);
        biases.insert(aid, single_agent_portfolio_bias(agent, org_eq, asset_eq, fleet_eq));
    }
    biases
}

fn single_agent_portfolio_bias(
    agent: &Agent,
    org_eq: f64,
    asset_eq: f64,
    fleet_eq: f64,
) -> [f32; 6] {
    let total_eq = (org_eq + asset_eq + fleet_eq).clamp(0.0, 4.0);
    let eq_drive = (total_eq / (1.0 + total_eq)) as f32;
    let fleet_drive = (fleet_eq / (0.5 + fleet_eq)).clamp(0.0, 1.0) as f32;

    let net_worth = (agent.ledger.cash_balance - agent.ledger.debt_balance).max(0.0);
    let wealth_drive = ((net_worth / 1.0e8).clamp(0.0, 1.0)) as f32;
    let debt_ratio = if agent.ledger.credit_limit > 1.0 {
        (agent.ledger.debt_balance / agent.ledger.credit_limit).clamp(0.0, 1.5) as f32
    } else {
        0.0
    };

    let econ = (0.75 * eq_drive + 0.30 * wealth_drive - 0.25 * debt_ratio).clamp(-1.0, 1.0);
    let auth = (0.15 * eq_drive - 0.10 * debt_ratio).clamp(-1.0, 1.0);
    let geo = (-0.35 * eq_drive - 0.45 * fleet_drive).clamp(-1.0, 1.0);
    let tech = (0.35 * eq_drive + 0.15 * wealth_drive).clamp(-1.0, 1.0);
    let sec = (-0.20 * eq_drive - 0.15 * fleet_drive).clamp(-1.0, 1.0);
    let eco = (-0.50 * eq_drive - 0.20 * wealth_drive + 0.20 * debt_ratio).clamp(-1.0, 1.0);
    [econ, auth, geo, tech, sec, eco]
}

/// Computes seat-specific `selectorate_pressure` from `selector_source`, `domain`, and ledger/society state.
pub(crate) fn compute_seat_selectorate_pressure(
    seat: &GovernanceSeat,
    org: &Organisation,
    signal: OrgSocietySignal,
) -> [f32; 6] {
    let mut base = selector_source_base(seat.selector_source);
    let domain = seat_domain_nudge(seat.domain);
    let debt_ratio = org_debt_ratio(org);

    for i in 0..6 {
        base[i] += 0.22 * domain[i];
    }

    match seat.selector_source {
        SelectorSource::EquityMandate => {
            base[AXIS_ECONOMIC_ORDER] += 0.18 * debt_ratio;
            base[AXIS_ECOLOGICAL_HORIZON] -= 0.15 * debt_ratio;
        }
        SelectorSource::CohortMandate => {
            let civic_stress = (0.6 * signal.mean_unrest + 0.4 * signal.unemployment_rate)
                .clamp(0.0, 1.0);
            base[AXIS_ECONOMIC_ORDER] -= 0.20 * civic_stress;
            base[AXIS_ECOLOGICAL_HORIZON] += 0.20 * civic_stress;
        }
        SelectorSource::HierarchicalAppointment | SelectorSource::PeerCooptation => {
            base[AXIS_GOVERNANCE_AUTHORITY] += 0.15 * signal.mean_unrest.clamp(0.0, 1.0);
            base[AXIS_SECURITY_FORCE] += 0.15 * signal.mean_unrest.clamp(0.0, 1.0);
        }
    }

    for axis in &mut base {
        *axis = axis.clamp(-1.0, 1.0);
    }
    base
}

/// Computes `external_leverage` on a seat from parent-org hierarchy and external equity holders.
pub(crate) fn compute_seat_external_leverage(
    seat: &GovernanceSeat,
    org: &Organisation,
    org_stances: &BTreeMap<OrganisationId, [f32; 6]>,
    divergence: &SubOrgDivergenceState,
) -> [f32; 6] {
    let mut leverage = [0.0_f32; 6];

    if let Some(parent_id) = org.parent_org_id
        && let Some(&parent_stance) = org_stances.get(&parent_id)
    {
        let status = divergence
            .by_org
            .get(&org.id)
            .map_or(DivergenceStatus::Loyal, |r| r.status);
        let gain = match status {
            DivergenceStatus::Loyal => 0.18_f32,
            DivergenceStatus::Frictional => 0.06_f32,
            DivergenceStatus::Autonomous => 0.0_f32,
        };
        for i in 0..6 {
            leverage[i] += gain * parent_stance[i];
        }
    }

    let eq_gain = if seat.selector_source == SelectorSource::EquityMandate {
        0.12_f32
    } else {
        0.05_f32
    };
    for &(actor, share) in &org.equity_shares {
        if let ActorId::Organisation(owner_id) = actor
            && owner_id != org.id
            && share.is_finite()
            && share > 0.0
            && let Some(&owner_stance) = org_stances.get(&owner_id)
        {
            let w = eq_gain * (share.clamp(0.0, 1.0) as f32);
            for i in 0..6 {
                leverage[i] += w * owner_stance[i];
            }
        }
    }
    leverage
}

/// Evaluates effective stances for every seat in `org.governance.seats`.
pub(crate) fn compute_org_seat_stances(
    org: &Organisation,
    agents: &BTreeMap<AgentId, Agent>,
    portfolio_biases: &BTreeMap<AgentId, [f32; 6]>,
    signal: OrgSocietySignal,
    prior_org_stances: &BTreeMap<OrganisationId, [f32; 6]>,
    divergence: &SubOrgDivergenceState,
) -> Vec<[f32; 6]> {
    let mut out = Vec::with_capacity(org.governance.seats.len());
    for seat in &org.governance.seats {
        let sel_press = compute_seat_selectorate_pressure(seat, org, signal);
        let ext_lev = compute_seat_external_leverage(seat, org, prior_org_stances, divergence);
        let stance = if let Some(aid) = seat.occupant
            && let Some(agent) = agents.get(&aid)
        {
            let p_bias = portfolio_biases.get(&aid).copied().unwrap_or([0.0; 6]);
            compute_effective_stance(agent, seat, p_bias, sel_press, ext_lev)
        } else {
            let mut raw = [0.0_f32; 6];
            for i in 0..6 {
                raw[i] = sel_press[i] + ext_lev[i];
            }
            normalize_stance(raw)
        };
        out.push(stance);
    }
    out
}

pub(crate) fn org_debt_ratio(org: &Organisation) -> f32 {
    if org.ledger.credit_limit > 1.0 && org.ledger.debt_balance.is_finite() {
        (org.ledger.debt_balance / org.ledger.credit_limit).clamp(0.0, 1.5) as f32
    } else {
        0.0
    }
}

const fn selector_source_base(source: SelectorSource) -> [f32; 6] {
    match source {
        SelectorSource::EquityMandate => [0.85, -0.05, -0.45, 0.30, -0.20, -0.55],
        SelectorSource::CohortMandate => [-0.75, -0.55, 0.15, -0.10, -0.15, 0.70],
        SelectorSource::HierarchicalAppointment => [-0.25, 0.55, 0.30, 0.15, 0.25, 0.30],
        SelectorSource::PeerCooptation => [-0.30, 0.70, 0.45, 0.10, 0.55, 0.25],
    }
}

const fn seat_domain_nudge(domain: SeatDomain) -> [f32; 6] {
    match domain {
        SeatDomain::Executive => [0.0, 0.25, 0.10, 0.10, 0.15, 0.10],
        SeatDomain::LegislatureBoard => [-0.15, -0.35, 0.05, -0.05, -0.10, 0.25],
        SeatDomain::TreasuryFinance => [0.30, 0.05, -0.20, 0.05, -0.15, -0.20],
        SeatDomain::SecurityMilitary => [-0.10, 0.30, 0.30, 0.10, 0.60, 0.05],
        SeatDomain::OperationsIndustry => [0.25, 0.05, -0.15, 0.20, -0.05, -0.15],
        SeatDomain::ScienceCompute => [0.05, -0.05, -0.20, 0.65, 0.0, 0.15],
        SeatDomain::CivicMedia => [-0.25, -0.20, 0.0, -0.10, -0.15, 0.45],
    }
}

fn sanitize_finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

fn sanitize_nonneg(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}
