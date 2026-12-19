//! Slice 3 demographic, macroeconomic, governance, and exact `NationOrgRollups` checks.

use std::collections::BTreeMap;

use bevy_ecs::prelude::World;
use sim_core::{
    ActorLedger, Agent, CohortGrid, InvariantCheckResult, NationOrgRollups, NodeEconomy,
    NodeSociety, Organisation, OrganisationId, OrganisationKind, SliceGate, SoakAcceptanceBounds,
};

pub use crate::slice3_telemetry::Slice3RunTelemetry;

/// Appends all Slice 3 demographic, macroeconomic, governance, and rollup invariant checks.
pub fn append_slice3_equilibrium_checks(
    world: &mut World,
    checks: &mut Vec<InvariantCheckResult>,
    slice_gate: SliceGate,
    bounds: &SoakAcceptanceBounds,
    telemetry: Option<&Slice3RunTelemetry>,
) {
    if slice_gate != SliceGate::Slice3Equilibrium5yr {
        return;
    }

    let Some(t) = telemetry.filter(|t| t.days_simulated > 0) else {
        checks.push(InvariantCheckResult {
            name: "slice3_daily_steps_executed".to_string(),
            passed: false,
            observed: "0 Slice 3 society/macro/governance steps simulated".to_string(),
            bound: ">=1 Slice 3 daily step".to_string(),
        });
        return;
    };

    checks.push(check_cohort_nation_rollups(world, bounds));
    checks.push(check_population_drift(t, bounds));
    checks.push(check_cpi_annual_drift(t, bounds));
    checks.push(check_unemployment_rate(t, bounds));
    checks.push(check_emergent_org_divergence(world, t));
    checks.push(check_monetary_ledgers_finite(world));
}

fn check_cohort_nation_rollups(
    world: &mut World,
    bounds: &SoakAcceptanceBounds,
) -> InvariantCheckResult {
    let mut node_errors = 0usize;
    let mut inhabited_nodes = 0usize;
    let mut expected: BTreeMap<OrganisationId, Box<CohortGrid>> = BTreeMap::new();
    for soc in world.query::<&NodeSociety>().iter(world) {
        if soc.cohort.validate_invariants().is_err() {
            node_errors += 1;
        }
        if soc.cohort.total_headcount() > 0 {
            inhabited_nodes += 1;
            if let Some(oid) = soc.sovereign_org_id {
                expected
                    .entry(oid)
                    .or_insert_with(CohortGrid::boxed_zero)
                    .add_assign_exact(&soc.cohort);
            }
        }
    }
    let (present, count_ok, mismatches) = match world.get_resource::<NationOrgRollups>() {
        None => (false, false, expected.len()),
        Some(rollups) => {
            let mm = expected
                .iter()
                .filter(|&(oid, exp)| {
                    exp.validate_invariants().is_err()
                        || rollups.by_org.get(oid).is_none_or(|act| act.cells != exp.cells)
                })
                .count();
            (true, rollups.by_org.len() == expected.len(), mm)
        }
    };
    let passed = !bounds.require_zero_cohort_drift
        || (node_errors == 0 && present && count_ok && mismatches == 0);
    InvariantCheckResult {
        name: "slice3_cohort_nation_rollups".to_string(),
        passed,
        observed: format!(
            "nodes={inhabited_nodes}, node_err={node_errors}, orgs={}, present={present}, count_ok={count_ok}, drift_orgs={mismatches}",
            expected.len()
        ),
        bound: "0 drift across all 45 pair matrices + exact NationOrgRollups".to_string(),
    }
}

fn check_population_drift(
    t: &Slice3RunTelemetry,
    bounds: &SoakAcceptanceBounds,
) -> InvariantCheckResult {
    let drift = t.pop_drift_frac();
    let passed = t.initial_population > 0
        && t.final_population > 0
        && drift.is_finite()
        && drift <= bounds.max_pop_drift_frac;
    InvariantCheckResult {
        name: "slice3_population_drift".to_string(),
        passed,
        observed: format!(
            "drift={drift:.4} (init={}, final={}, births={}, deaths={})",
            t.initial_population, t.final_population, t.total_births, t.total_deaths
        ),
        bound: format!("<= {:.2}", bounds.max_pop_drift_frac),
    }
}

fn check_cpi_annual_drift(
    t: &Slice3RunTelemetry,
    bounds: &SoakAcceptanceBounds,
) -> InvariantCheckResult {
    let (drift, ref_cpi, final_cpi, annual_win) = t.cpi_annual_drift_frac();
    let passed = !t.any_non_finite
        && drift.is_finite()
        && drift <= bounds.max_cpi_annual_drift_frac
        && t.min_cpi.is_finite()
        && t.min_cpi > 0.0
        && t.last_global_base_rate.is_finite()
        && t.last_global_base_rate > 0.0;
    let mode = if annual_win { "365d_yoy" } else { "short_win" };
    InvariantCheckResult {
        name: "slice3_cpi_annual_drift".to_string(),
        passed,
        observed: format!(
            "drift={drift:.4} ({mode}, ref={ref_cpi:.4}, final={final_cpi:.4}, range=[{:.4}, {:.4}], r_base={:.4})",
            t.min_cpi, t.max_cpi, t.last_global_base_rate
        ),
        bound: format!("<= {:.2}/yr", bounds.max_cpi_annual_drift_frac),
    }
}

fn check_unemployment_rate(
    t: &Slice3RunTelemetry,
    bounds: &SoakAcceptanceBounds,
) -> InvariantCheckResult {
    let peak = t.all_peak_unemployment_rate;
    let settled = if t.settled_days_count > 0 { t.settled_peak_unemployment_rate } else { peak };
    let passed = peak.is_finite()
        && peak >= 0.0
        && peak <= bounds.max_unemployment_rate
        && t.final_unemployment_rate.is_finite();
    InvariantCheckResult {
        name: "slice3_unemployment_rate".to_string(),
        passed,
        observed: format!(
            "peak={peak:.4}, settled_peak={settled:.4}, final={:.4}",
            t.final_unemployment_rate
        ),
        bound: format!("<= {:.2}", bounds.max_unemployment_rate),
    }
}

fn check_emergent_org_divergence(
    world: &mut World,
    t: &Slice3RunTelemetry,
) -> InvariantCheckResult {
    let (mut mn, mut mr, mut mb) = (0u32, 0.0_f64, 0.0_f64);
    let (mut nn, mut nr, mut nb, mut ns_zero_rent) = (0u32, 0.0_f64, 0.0_f64, 0u32);
    for org in world.query::<&Organisation>().iter(world) {
        match org.kind {
            OrganisationKind::Megacorp => {
                mn += 1;
                mr += f64::from(org.rent_seeking);
                mb += f64::from(org.target_buffer_ratio);
            }
            OrganisationKind::NationState => {
                nn += 1;
                nr += f64::from(org.rent_seeking);
                nb += f64::from(org.target_buffer_ratio);
                if org.rent_seeking.abs() <= 1.0e-6 {
                    ns_zero_rent += 1;
                }
            }
            OrganisationKind::JointVenture | OrganisationKind::SubOrg => {}
        }
    }
    let (mc_rent, mc_buf) = if mn > 0 { (mr / f64::from(mn), mb / f64::from(mn)) } else { (0.0, 0.0) };
    let (ns_rent, ns_buf) = if nn > 0 { (nr / f64::from(nn), nb / f64::from(nn)) } else { (0.0, 0.0) };
    let passed = mn > 0
        && nn > 0
        && ns_zero_rent > 0
        && mc_rent > 0.20
        && mc_rent > ns_rent + 0.20
        && mc_buf < ns_buf;
    InvariantCheckResult {
        name: "slice3_emergent_org_divergence".to_string(),
        passed,
        observed: format!(
            "mc_rent={mc_rent:.4}, ns_rent={ns_rent:.4} ({ns_zero_rent}/{nn} zero), mc_buf={mc_buf:.4}, ns_buf={ns_buf:.4}, builds={}, fleets={}",
            t.total_builds_queued, t.total_fleet_upgrades
        ),
        bound: "mc_rent > ns_rent + 0.20, >=1 zero-rent nation, mc_buf < ns_buf".to_string(),
    }
}

fn check_monetary_ledgers_finite(world: &mut World) -> InvariantCheckResult {
    let mut bad_orgs = 0usize;
    let mut worst: Option<(String, ActorLedger)> = None;
    for o in world.query::<&Organisation>().iter(world) {
        if !org_ledger_ok(o.ledger) {
            bad_orgs += 1;
            if worst.as_ref().is_none_or(|(_, l)| o.ledger.cash_balance < l.cash_balance) {
                worst = Some((o.name.clone(), o.ledger));
            }
        }
    }
    let bad_agents = world
        .query::<&Agent>()
        .iter(world)
        .filter(|a| !ledger_ok(a.ledger))
        .count();
    let bad_households = world
        .query::<&NodeEconomy>()
        .iter(world)
        .filter(|e| e.household_cash.by_wealth_bucket.iter().any(|c| !c.is_finite() || *c < 0.0))
        .count();
    let worst_note = worst.map_or_else(String::new, |(name, l)| {
        format!(
            ", worst={name}(cash={:.2e}, debt={:.2e}, cred={:.2e})",
            l.cash_balance, l.debt_balance, l.credit_limit
        )
    });
    InvariantCheckResult {
        name: "slice3_monetary_ledgers_finite".to_string(),
        passed: bad_orgs + bad_agents + bad_households == 0,
        observed: format!(
            "bad_orgs={bad_orgs}, bad_agents={bad_agents}, bad_households={bad_households}{worst_note}"
        ),
        bound: "finite, non-neg debt/hh cash, org cash >= -10x credit_limit".to_string(),
    }
}

fn org_ledger_ok(l: ActorLedger) -> bool {
    let solvency_floor = -(l.credit_limit.max(1.0e6) * 10.0);
    ledger_ok(l) && l.cash_balance >= solvency_floor
}

fn ledger_ok(l: ActorLedger) -> bool {
    l.cash_balance.is_finite()
        && l.debt_balance.is_finite()
        && l.debt_balance >= 0.0
        && l.credit_limit.is_finite()
        && l.credit_limit >= 0.0
}
