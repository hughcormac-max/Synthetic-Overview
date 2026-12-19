//! Coalition majority voting (`> 0.50` strict majority) and `SubOrg`
//! Schmitt-trigger hysteresis divergence tracking.

use std::collections::BTreeMap;

use crate::governance::{
    CoalitionVoteOutcome, DivergenceStatus, GovernanceProposal, Organisation,
    SubOrgDivergenceRecord, SubOrgDivergenceState,
};
use crate::types::OrganisationId;

use super::GovernanceSolverConfig;
use super::stance::{dot_stance, normalize_stance};

/// Evaluates a `GovernanceProposal` against an `Organisation`'s weighted `GovernanceSeats`.
///
/// Sums `seat.power_weight` for every seat with strictly positive alignment
/// (`dot(stance, proposal.stance_vector) > 0.0`). Requires a strict majority
/// (`approval_weight > 0.50`); exact `0.50` ties fail.
pub fn evaluate_coalition_vote(
    org: &Organisation,
    seat_stances: &[[f32; 6]],
    proposal: &GovernanceProposal,
) -> CoalitionVoteOutcome {
    let mut approval_sum = 0.0_f64;
    for (seat, &stance) in org.governance.seats.iter().zip(seat_stances.iter()) {
        let alignment = dot_stance(stance, proposal.stance_vector);
        if alignment > 0.0 {
            approval_sum += f64::from(seat.power_weight.max(0.0));
        }
    }
    let approval_weight = approval_sum as f32;
    CoalitionVoteOutcome {
        approval_weight,
        passed: approval_weight > 0.50_f32,
    }
}

/// Advances a `SubOrgDivergenceRecord` using exact Schmitt-trigger hysteresis:
/// - `Autonomous` is permanently sticky.
/// - `Loyal` transitions to `Frictional` at `score >= suborg_frictional_threshold`
///   with `locked_until_day = current_day + suborg_lock_days`.
/// - `Frictional` returns to `Loyal` ONLY when
///   `current_day >= locked_until_day && score <= suborg_loyal_threshold`.
pub fn update_suborg_divergence(
    record: &mut SubOrgDivergenceRecord,
    score: f32,
    current_day: u64,
    cfg: &GovernanceSolverConfig,
) {
    let clamped = if score.is_finite() {
        score.clamp(0.0, 1.0)
    } else {
        0.0
    };
    record.divergence_score = clamped;

    match record.status {
        DivergenceStatus::Autonomous => {}
        DivergenceStatus::Loyal => {
            if clamped >= cfg.suborg_frictional_threshold {
                record.status = DivergenceStatus::Frictional;
                record.locked_until_day = current_day.saturating_add(cfg.suborg_lock_days);
            }
        }
        DivergenceStatus::Frictional => {
            if current_day >= record.locked_until_day && clamped <= cfg.suborg_loyal_threshold {
                record.status = DivergenceStatus::Loyal;
                record.locked_until_day = 0;
            }
        }
    }
}

/// Computes normalized ideological divergence in `[0.0, 1.0]` between a child and parent stance.
pub(crate) fn compute_stance_divergence_score(
    child_stance: [f32; 6],
    parent_stance: [f32; 6],
) -> f32 {
    let u = normalize_stance(child_stance);
    let v = normalize_stance(parent_stance);
    let u_zero = u.iter().all(|&x| x == 0.0);
    let v_zero = v.iter().all(|&x| x == 0.0);
    if u_zero || v_zero {
        return 0.0;
    }
    let cos_sim = dot_stance(u, v).clamp(-1.0, 1.0);
    ((1.0 - cos_sim) * 0.5).clamp(0.0, 1.0)
}

/// Updates Schmitt-trigger divergence records for every `Organisation` with a `parent_org_id`.
/// Returns `(frictional_count, autonomous_count)`.
pub(crate) fn update_all_suborg_divergences(
    orgs: &BTreeMap<OrganisationId, Organisation>,
    org_stances: &BTreeMap<OrganisationId, [f32; 6]>,
    current_day: u64,
    cfg: &GovernanceSolverConfig,
    state: &mut SubOrgDivergenceState,
) -> (u32, u32) {
    for (&org_id, org) in orgs {
        let Some(parent_id) = org.parent_org_id else {
            continue;
        };
        let child_stance = org_stances.get(&org_id).copied().unwrap_or([0.0; 6]);
        let parent_stance = org_stances.get(&parent_id).copied().unwrap_or([0.0; 6]);
        let score = compute_stance_divergence_score(child_stance, parent_stance);
        let record = state.by_org.entry(org_id).or_default();
        update_suborg_divergence(record, score, current_day, cfg);
    }

    let mut frictional = 0u32;
    let mut autonomous = 0u32;
    for record in state.by_org.values() {
        match record.status {
            DivergenceStatus::Loyal => {}
            DivergenceStatus::Frictional => frictional = frictional.saturating_add(1),
            DivergenceStatus::Autonomous => autonomous = autonomous.saturating_add(1),
        }
    }
    (frictional, autonomous)
}
