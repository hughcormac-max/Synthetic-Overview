//! Slice 2 daily economy, surface logistics, and 52-commodity global mass conservation checks.

use sim_core::{InvariantCheckResult, SliceGate, SoakAcceptanceBounds};

pub use crate::slice2_telemetry::{Slice2RunTelemetry, compute_total_world_mass_kt};

/// Appends Slice 2+ global mass conservation, life-support fulfillment, and price-ratio checks.
pub fn append_slice2_logistics_checks(
    checks: &mut Vec<InvariantCheckResult>,
    slice_gate: SliceGate,
    bounds: &SoakAcceptanceBounds,
    telemetry: Option<Slice2RunTelemetry>,
) {
    if !matches!(
        slice_gate,
        SliceGate::Slice2Logistics365d | SliceGate::Slice3Equilibrium5yr
    ) {
        return;
    }

    let Some(t) = telemetry.filter(|t| t.days_simulated > 0) else {
        checks.push(InvariantCheckResult {
            name: "slice2_daily_steps_executed".to_string(),
            passed: false,
            observed: "0 daily economy/logistics steps simulated".to_string(),
            bound: ">=1 daily economy + logistics step".to_string(),
        });
        return;
    };

    checks.push(check_global_mass_conservation(&t, bounds));
    checks.push(check_life_support_fulfillment(&t, bounds));
    checks.push(check_median_price_ratio(&t, bounds));

    if slice_gate == SliceGate::Slice3Equilibrium5yr {
        checks.push(InvariantCheckResult {
            name: "slice_gate_deferred_bounds_Slice3Equilibrium5yr".to_string(),
            passed: true,
            observed: "Slice 1-2 invariants enforced; Slice 3 demographic/macro solvers pending"
                .to_string(),
            bound: format!(
                "pop_drift<={:.2}, cpi_drift<={:.2}, unemp<={:.2}",
                bounds.max_pop_drift_frac,
                bounds.max_cpi_annual_drift_frac,
                bounds.max_unemployment_rate
            ),
        });
    }
}

fn check_global_mass_conservation(
    t: &Slice2RunTelemetry,
    bounds: &SoakAcceptanceBounds,
) -> InvariantCheckResult {
    let final_res = t.final_mass_residual_kt();
    let max_res = t.max_daily_mass_residual_kt;
    let scalars_ok = [
        t.initial_total_mass_kt,
        t.final_total_mass_kt,
        t.total_produced_kt,
        t.total_consumed_kt,
        t.total_utility_fuel_burned_kt,
        t.total_logistics_fuel_burned_kt,
        t.total_pipeline_loss_kt,
        t.final_in_transit_kt,
        t.final_stalled_kt,
    ]
    .into_iter()
    .all(f64::is_finite);
    let passed = scalars_ok
        && final_res.is_finite()
        && max_res.is_finite()
        && final_res <= bounds.max_mass_residual_kt
        && max_res <= bounds.max_mass_residual_kt;
    let hour_note = if t.utility_hours_per_day < 24 {
        format!(", u_h/d={}", t.utility_hours_per_day)
    } else {
        String::new()
    };
    let stalled_disp = if t.final_stalled_kt == 0.0 { 0.0 } else { t.final_stalled_kt };
    InvariantCheckResult {
        name: "slice2_global_mass_conservation".to_string(),
        passed,
        observed: format!(
            "res={final_res:.3e} kt, max_day={max_res:.3e} kt, prod={:.2}, cons={:.2}, u_fuel={:.2}, l_fuel={:.2}, loss={:.2}, transit={:.2}, stalled={stalled_disp:.2}{hour_note}",
            t.total_produced_kt,
            t.total_consumed_kt,
            t.total_utility_fuel_burned_kt,
            t.total_logistics_fuel_burned_kt,
            t.total_pipeline_loss_kt,
            t.final_in_transit_kt,
        ),
        bound: format!("<= {:.1e} kt (52 commodities)", bounds.max_mass_residual_kt),
    }
}

fn check_life_support_fulfillment(
    t: &Slice2RunTelemetry,
    bounds: &SoakAcceptanceBounds,
) -> InvariantCheckResult {
    let (mean_avg, mean_min, node_min, used_settled) = t.effective_life_support();
    let passed = mean_avg.is_finite()
        && mean_min.is_finite()
        && node_min.is_finite()
        && mean_avg >= bounds.min_life_support_fulfillment
        && mean_min >= bounds.min_life_support_fulfillment;
    let window = if used_settled {
        format!("day>{}", t.settling_days)
    } else {
        "pre-settling".to_string()
    };
    InvariantCheckResult {
        name: "slice2_life_support_fulfillment".to_string(),
        passed,
        observed: format!(
            "mean={mean_avg:.4}, min_day_mean={mean_min:.4}, min_node={node_min:.4} ({window})"
        ),
        bound: format!(">= {:.2} (post-settling mean)", bounds.min_life_support_fulfillment),
    }
}

fn check_median_price_ratio(
    t: &Slice2RunTelemetry,
    bounds: &SoakAcceptanceBounds,
) -> InvariantCheckResult {
    let (min_ratio, max_ratio, used_settled) = t.effective_price_ratio_range();
    let passed = min_ratio.is_finite()
        && max_ratio.is_finite()
        && min_ratio >= bounds.price_ratio_min
        && max_ratio <= bounds.price_ratio_max;
    let window = if used_settled {
        format!("day>{}", t.settling_days)
    } else {
        "pre-settling".to_string()
    };
    InvariantCheckResult {
        name: "slice2_median_price_ratio".to_string(),
        passed,
        observed: format!("[{min_ratio:.4}, {max_ratio:.4}] ({window})"),
        bound: format!(
            "[{:.2}, {:.2}] after day {}",
            bounds.price_ratio_min, bounds.price_ratio_max, bounds.settling_days
        ),
    }
}
