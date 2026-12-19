//! Step 5 of `step_daily_macro`: collateralized `credit_limit`, quadratic risk spread,
//! daily interest accrual, endogenous borrowing on cash deficit, debt repayment above
//! reserve target, and strict ledger finiteness/non-negativity validation.

use crate::governance::{ActorLedger, OrganisationKind};
use crate::types::SimError;

use super::MacroStepSummary;
use super::scratch::{MacroOrgWork, MacroSolverScratch};

const ASSET_COLLATERAL_LTV: f64 = 0.60;
const NATION_TAX_COLLATERAL_MULT: f64 = 1.50;
const MAX_RISK_SPREAD: f64 = 0.35;
const CREDIT_LIMIT_DAILY_DAMP: f64 = 0.05;

/// Executes Step 5 across all organisations and validates every actor ledger.
pub(super) fn run_credit_and_guardrails_step(
    r_base: f64,
    scratch: &mut MacroSolverScratch,
    summary: &mut MacroStepSummary,
) -> Result<(), SimError> {
    summary.org_telemetry.clear();
    summary.org_telemetry.reserve(scratch.orgs.len());

    for org in &mut scratch.orgs {
        update_org_credit(org, r_base)?;
        summary.total_org_cash += org.ledger.cash_balance;
        summary.total_org_debt += org.ledger.debt_balance;
        summary.org_telemetry.push(org.telemetry.clone());
    }
    for agent in &scratch.agents {
        validate_ledger(agent.ledger, "agent")?;
    }
    Ok(())
}

/// Computes the bounded quadratic endogenous credit risk spread from debt and credit limit.
#[inline]
pub(super) fn compute_risk_spread(debt: f64, credit_limit: f64) -> f64 {
    let ratio = (debt.max(0.0) / credit_limit.max(1.0)).min(2.0);
    (0.01 + 0.12 * ratio * ratio).min(MAX_RISK_SPREAD)
}

fn update_org_credit(org: &mut MacroOrgWork, r_base: f64) -> Result<(), SimError> {
    let asset_collateral = ASSET_COLLATERAL_LTV * org.telemetry.book_value.max(0.0);
    let tax_collateral = if org.kind == OrganisationKind::NationState {
        NATION_TAX_COLLATERAL_MULT * org.taxes_collected.max(0.0) * 365.0
    } else {
        0.0
    };
    let computed_limit = asset_collateral + tax_collateral;
    org.ledger.credit_limit = if computed_limit > 0.0 {
        if org.ledger.credit_limit <= 0.0 {
            computed_limit
        } else {
            let cur = org.ledger.credit_limit;
            (cur + CREDIT_LIMIT_DAILY_DAMP * (computed_limit - cur)).max(0.0)
        }
    } else {
        org.ledger.credit_limit.max(0.0)
    };
    validate_ledger(org.ledger, "org")?;

    let risk_spread = compute_risk_spread(org.ledger.debt_balance, org.ledger.credit_limit);
    let daily_interest = org.ledger.debt_balance * (r_base + risk_spread) / 365.0;
    let distress_floor = -org.ledger.credit_limit.max(1.0e6);
    let payable_interest = if org.ledger.cash_balance > distress_floor {
        daily_interest.min(org.ledger.cash_balance - distress_floor)
    } else {
        0.0
    };
    org.ledger.cash_balance -= payable_interest;
    org.telemetry.costs += payable_interest;

    if org.ledger.cash_balance < 0.0 {
        let deficit = -org.ledger.cash_balance;
        let headroom = (org.ledger.credit_limit - org.ledger.debt_balance).max(0.0);
        let borrow = deficit.min(headroom);
        if borrow > 0.0 {
            org.ledger.debt_balance += borrow;
            org.ledger.cash_balance += borrow;
        }
    } else if org.ledger.debt_balance > 0.0 {
        let reserve_target = compute_reserve_target(org);
        let excess = (org.ledger.cash_balance - reserve_target).max(0.0);
        let repay = excess.min(org.ledger.debt_balance);
        if repay > 0.0 {
            org.ledger.debt_balance = (org.ledger.debt_balance - repay).max(0.0);
            org.ledger.cash_balance -= repay;
        }
    }
    validate_ledger(org.ledger, "org")
}

fn compute_reserve_target(org: &MacroOrgWork) -> f64 {
    let reserve_prio = f64::from(org.financial_reserves_priority).clamp(0.0, 1.0);
    let reserve_days = 15.0 + 45.0 * reserve_prio;
    let opex_reserve = org.telemetry.costs.max(0.0) * reserve_days;
    let credit_floor = 0.05 * org.ledger.credit_limit * reserve_prio;
    opex_reserve.max(credit_floor)
}

fn validate_ledger(ledger: ActorLedger, prefix: &'static str) -> Result<(), SimError> {
    if !ledger.cash_balance.is_finite() {
        return Err(SimError::NegativeOrNonFiniteValue(prefix));
    }
    if !ledger.debt_balance.is_finite() || ledger.debt_balance < 0.0 {
        return Err(SimError::NegativeOrNonFiniteValue(prefix));
    }
    if !ledger.credit_limit.is_finite() || ledger.credit_limit < 0.0 {
        return Err(SimError::NegativeOrNonFiniteValue(prefix));
    }
    Ok(())
}
