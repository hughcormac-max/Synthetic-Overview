//! Continuous `100%` `PriorityWeights`, `rent_seeking`, `utilization_floor`,
//! and `target_buffer_ratio` derivation strictly from weighted seat stances.
//!
//! Zero hardcoded faction scripts: policy parameters depend solely on seat stances,
//! seat domains, debt ratio, and physical power-headroom signals (never `org.kind`).

use crate::governance::{Organisation, PriorityWeights, SeatDomain};
use crate::types::SimError;

use super::stance::{
    AXIS_ECOLOGICAL_HORIZON, AXIS_ECONOMIC_ORDER, AXIS_GEOPOLITICAL, AXIS_GOVERNANCE_AUTHORITY,
    AXIS_SECURITY_FORCE, AXIS_TECH_FRONTIER, OrgSocietySignal, org_debt_ratio,
};

const MIN_CHANNEL_RAW: f64 = 0.02;

/// Derived continuous institutional policy update produced from weighted seat stances.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DerivedOrgPolicy {
    pub priorities: PriorityWeights,
    pub rent_seeking: f32,
    pub utilization_floor: f32,
    pub target_buffer_ratio: f32,
}

/// Computes the `power_weight`-weighted aggregate stance across an `Organisation`'s seats.
pub(crate) fn weighted_org_stance(org: &Organisation, seat_stances: &[[f32; 6]]) -> [f32; 6] {
    let mut sum = [0.0_f64; 6];
    for (seat, stance) in org.governance.seats.iter().zip(seat_stances.iter()) {
        let w = f64::from(seat.power_weight.max(0.0));
        for i in 0..6 {
            sum[i] += w * f64::from(stance[i]);
        }
    }
    let mut out = [0.0_f32; 6];
    for i in 0..6 {
        out[i] = sum[i].clamp(-1.0, 1.0) as f32;
    }
    out
}

/// Derives normalized `100%` `PriorityWeights`, `rent_seeking`, `utilization_floor`,
/// and `target_buffer_ratio` purely from seat stances and org state.
pub(crate) fn derive_org_policy(
    org: &Organisation,
    seat_stances: &[[f32; 6]],
    signal: OrgSocietySignal,
) -> Result<DerivedOrgPolicy, SimError> {
    let s = weighted_org_stance(org, seat_stances);
    let domains = domain_weight_profile(org);
    let debt_ratio = org_debt_ratio(org);

    let priorities = derive_priority_weights(s, domains, debt_ratio, signal.has_tight_power)?;

    let econ = s[AXIS_ECONOMIC_ORDER];
    let geo = s[AXIS_GEOPOLITICAL];
    let eco = s[AXIS_ECOLOGICAL_HORIZON];

    let market_drive = 0.70 * econ - 0.30 * eco;
    let rent_seeking = ((market_drive - 0.15) / 0.65).clamp(0.0, 1.0);

    let buffer_drive = 0.45 * eco - 0.40 * econ + 0.15 * geo;
    let target_buffer_ratio = (0.45 + 0.42 * buffer_drive).clamp(0.15, 0.80);

    let floor_drive = 0.45 * eco - 0.55 * econ;
    let utilization_floor = (0.48 + 0.45 * floor_drive).clamp(0.15, 0.85);

    Ok(DerivedOrgPolicy {
        priorities,
        rent_seeking,
        utilization_floor,
        target_buffer_ratio,
    })
}

fn derive_priority_weights(
    s: [f32; 6],
    domains: [f32; 7],
    debt_ratio: f32,
    has_tight_power: bool,
) -> Result<PriorityWeights, SimError> {
    let econ = f64::from(s[AXIS_ECONOMIC_ORDER]);
    let auth = f64::from(s[AXIS_GOVERNANCE_AUTHORITY]);
    let geo = f64::from(s[AXIS_GEOPOLITICAL]);
    let tech = f64::from(s[AXIS_TECH_FRONTIER]);
    let sec = f64::from(s[AXIS_SECURITY_FORCE]);
    let eco = f64::from(s[AXIS_ECOLOGICAL_HORIZON]);

    let power_boost = if has_tight_power { 0.16 } else { 0.0 };
    let raw = [
        (0.15 + 0.12 * econ + 0.05 * tech + 0.08 * f64::from(domains[4])).max(MIN_CHANNEL_RAW),
        (0.16 + 0.08 * eco + 0.05 * tech + power_boost).max(MIN_CHANNEL_RAW),
        (0.10 - 0.09 * geo + 0.05 * econ + 0.04 * f64::from(domains[4])).max(MIN_CHANNEL_RAW),
        (0.14 - 0.12 * econ + 0.10 * eco - 0.04 * auth
            + 0.08 * f64::from(domains[6])
            + 0.05 * f64::from(domains[1]))
        .max(MIN_CHANNEL_RAW),
        (0.10 + 0.12 * tech + 0.04 * eco + 0.09 * f64::from(domains[5])).max(MIN_CHANNEL_RAW),
        (0.09 + 0.12 * sec + 0.06 * auth + 0.04 * geo + 0.09 * f64::from(domains[3]))
            .max(MIN_CHANNEL_RAW),
        (0.11 + 0.10 * econ - 0.05 * eco
            + 0.08 * f64::from(domains[2])
            + 0.08 * f64::from(debt_ratio))
        .max(MIN_CHANNEL_RAW),
        (0.08 - 0.08 * geo - 0.07 * sec + 0.04 * eco).max(MIN_CHANNEL_RAW),
    ];

    normalize_priority_weights(raw)
}

/// Normalizes 8 positive channel weights into a validated `100%` `PriorityWeights` distribution.
pub(crate) fn normalize_priority_weights(raw: [f64; 8]) -> Result<PriorityWeights, SimError> {
    let total: f64 = raw.iter().sum();
    if !total.is_finite() || total <= 0.0 {
        return Err(SimError::NegativeOrNonFiniteValue("priority_weights"));
    }

    let mut norm = [0.0_f32; 8];
    let mut max_idx = 0usize;
    for i in 0..8 {
        norm[i] = (raw[i] / total) as f32;
        if norm[i] > norm[max_idx] {
            max_idx = i;
        }
    }

    let sum_f32: f32 = norm.iter().sum();
    let drift = 1.0_f32 - sum_f32;
    norm[max_idx] = (norm[max_idx] + drift).max(0.0);

    let weights = PriorityWeights {
        industry_expansion: norm[0],
        utilities_infra: norm[1],
        logistics_fleets: norm[2],
        social_welfare_civic: norm[3],
        science_compute: norm[4],
        military_security: norm[5],
        financial_reserves_ma: norm[6],
        diplomacy_subsidies: norm[7],
    };
    weights.validate_normalized()?;
    Ok(weights)
}

fn domain_weight_profile(org: &Organisation) -> [f32; 7] {
    let mut weights = [0.0_f32; 7];
    for seat in &org.governance.seats {
        let idx = match seat.domain {
            SeatDomain::Executive => 0,
            SeatDomain::LegislatureBoard => 1,
            SeatDomain::TreasuryFinance => 2,
            SeatDomain::SecurityMilitary => 3,
            SeatDomain::OperationsIndustry => 4,
            SeatDomain::ScienceCompute => 5,
            SeatDomain::CivicMedia => 6,
        };
        weights[idx] += seat.power_weight.max(0.0);
    }
    weights
}
