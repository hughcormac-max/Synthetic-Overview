//! Read-only ECS trace extractors and daily hard-fail tripwire checks for `tools/sim_soak`.

use std::collections::HashSet;

use bevy_ecs::prelude::World;
use sim_core::{
    CohortAxis, NationOrgRollups, NodeEconomy, NodeInfrastructure, NodeSociety, NodeSpatial,
    Organisation, ResourceCategory, SoakAcceptanceBounds, compute_world_state_hash,
};

use crate::diagnostics::{
    BisectFailure, NodeTraceSample, OrgTraceSample, SolverStage, TracedStockpile,
};

/// Appends per-day telemetry samples for all requested `node_indices`.
pub fn extract_node_traces(
    world: &mut World,
    day: u32,
    node_indices: &[u32],
    out: &mut Vec<NodeTraceSample>,
) {
    if node_indices.is_empty() {
        return;
    }
    let want: HashSet<u32> = node_indices.iter().copied().collect();
    let mut q = world.query::<(
        &NodeSpatial,
        Option<&NodeSociety>,
        Option<&NodeEconomy>,
        Option<&NodeInfrastructure>,
    )>();
    let mut matches = Vec::new();
    for (sp, soc, econ, infra) in q.iter(world) {
        if !want.contains(&sp.id.node_index) {
            continue;
        }
        let top_stockpiles = econ.map_or_else(Vec::new, extract_top_stockpiles);
        matches.push(NodeTraceSample {
            day,
            node_index: sp.id.node_index,
            sovereign_org_id: soc.and_then(|s| s.sovereign_org_id.map(|id| id.0)),
            population: soc.map_or(0, |s| {
                s.cohort.marginal(CohortAxis::EmploymentStatus).iter().sum()
            }),
            unrest: soc.map_or(0.0, |s| s.local_unrest),
            cohesion: soc.map_or(0.0, |s| s.local_cohesion),
            life_support_fulfillment: econ.map_or(0.0, |e| e.life_support_fulfillment),
            consumer_fulfillment: econ.map_or(0.0, |e| e.consumer_fulfillment),
            local_grp: econ.map_or(0.0, |e| e.local_grp),
            local_logistics_throughput: econ.map_or(0.0, |e| e.local_logistics_throughput),
            power_gen_gw: infra.map_or(0.0, |i| i.power_gen_gw),
            power_load_gw: infra.map_or(0.0, |i| i.power_load_gw),
            compute_cap: infra.map_or(0.0, |i| i.compute_cap),
            compute_load: infra.map_or(0.0, |i| i.compute_load),
            top_stockpiles,
        });
    }
    matches.sort_by_key(|s| s.node_index);
    out.extend(matches);
}

/// Appends per-day telemetry samples for all requested `org_ids`.
pub fn extract_org_traces(
    world: &mut World,
    day: u32,
    org_ids: &[u32],
    out: &mut Vec<OrgTraceSample>,
) {
    if org_ids.is_empty() {
        return;
    }
    let want: HashSet<u32> = org_ids.iter().copied().collect();
    let rollups: Vec<(u32, u64)> = world
        .get_resource::<NationOrgRollups>()
        .map_or_else(Vec::new, |r| {
            r.by_org
                .iter()
                .filter(|(id, _)| want.contains(&id.0))
                .map(|(id, grid)| {
                    let pop: u64 = grid.marginal(CohortAxis::EmploymentStatus).iter().sum();
                    (id.0, pop)
                })
                .collect()
        });
    let mut q = world.query::<&Organisation>();
    let mut matches = Vec::new();
    for org in q.iter(world) {
        if !want.contains(&org.id.0) {
            continue;
        }
        let rollup_population = rollups
            .iter()
            .find(|(id, _)| *id == org.id.0)
            .map(|(_, pop)| *pop);
        matches.push(OrgTraceSample {
            day,
            org_id: org.id.0,
            name: org.name.clone(),
            cash_balance: org.ledger.cash_balance,
            debt_balance: org.ledger.debt_balance,
            credit_limit: org.ledger.credit_limit,
            rent_seeking: org.rent_seeking,
            utilization_floor: org.utilization_floor,
            target_buffer_ratio: org.target_buffer_ratio,
            priority_sum: org.priorities.sum(),
            seat_occupants: org
                .governance
                .seats
                .iter()
                .map(|s| s.occupant.map(|a| a.0))
                .collect(),
            rollup_population,
        });
    }
    matches.sort_by_key(|s| s.org_id);
    out.extend(matches);
}

/// Evaluates hard-fail conservation and ECS entity integrity tripwires on `day`.
pub fn check_daily_tripwire(
    world: &mut World,
    day: u32,
    stage: SolverStage,
    mass_residual_kt: f64,
    power_residual_gw: f64,
    compute_overuse: f64,
    bounds: &SoakAcceptanceBounds,
) -> Option<BisectFailure> {
    if !power_residual_gw.is_finite() || power_residual_gw > bounds.max_power_residual_gw {
        return Some(build_failure(
            world,
            day,
            SolverStage::Utilities,
            "power_residual_gw",
            format!("{power_residual_gw:.3e}"),
            format!("<= {:.3e}", bounds.max_power_residual_gw),
            Vec::new(),
        ));
    }
    if !compute_overuse.is_finite() || compute_overuse > bounds.max_compute_overuse {
        return Some(build_failure(
            world,
            day,
            SolverStage::Utilities,
            "compute_overuse",
            format!("{compute_overuse:.3e}"),
            format!("<= {:.3e}", bounds.max_compute_overuse),
            Vec::new(),
        ));
    }
    if !mass_residual_kt.is_finite() || mass_residual_kt > bounds.max_mass_residual_kt {
        return Some(build_failure(
            world,
            day,
            stage,
            "mass_residual_kt",
            format!("{mass_residual_kt:.3e}"),
            format!("<= {:.3e}", bounds.max_mass_residual_kt),
            Vec::new(),
        ));
    }

    let bad_stockpiles = find_bad_stockpile_nodes(world);
    if !bad_stockpiles.is_empty() {
        return Some(build_failure(
            world,
            day,
            stage,
            "stockpile_invariants",
            format!("{} invalid nodes", bad_stockpiles.len()),
            "0 violations".into(),
            bad_stockpiles,
        ));
    }

    let bad_cohorts = find_bad_cohort_nodes(world);
    if !bad_cohorts.is_empty() {
        return Some(build_failure(
            world,
            day,
            SolverStage::Society,
            "cohort_invariants",
            format!("{} invalid nodes", bad_cohorts.len()),
            "0 violations".into(),
            bad_cohorts,
        ));
    }

    let bad_orgs = find_bad_ledger_orgs(world);
    if !bad_orgs.is_empty() {
        return Some(build_failure(
            world,
            day,
            SolverStage::Macro,
            "monetary_ledgers_finite",
            format!("{} invalid orgs", bad_orgs.len()),
            "all finite".into(),
            bad_orgs,
        ));
    }
    None
}

fn build_failure(
    world: &mut World,
    day: u32,
    stage: SolverStage,
    check_name: &str,
    observed: String,
    bound: String,
    offending_entities: Vec<String>,
) -> BisectFailure {
    let hash = compute_world_state_hash(world);
    BisectFailure {
        failing_day: day,
        stage,
        check_name: check_name.to_string(),
        observed,
        bound,
        offending_entities,
        state_hash: format!("0x{hash:016x}"),
    }
}

fn find_bad_stockpile_nodes(world: &mut World) -> Vec<String> {
    let mut bad = Vec::new();
    let mut q = world.query::<(&NodeSpatial, &NodeEconomy)>();
    for (sp, econ) in q.iter(world) {
        if econ.stockpiles.validate_invariants().is_err() && bad.len() < 16 {
            bad.push(format!("node:{}", sp.id.node_index));
        }
    }
    bad.sort();
    bad
}

fn find_bad_cohort_nodes(world: &mut World) -> Vec<String> {
    let mut bad = Vec::new();
    let mut q = world.query::<(&NodeSpatial, &NodeSociety)>();
    for (sp, soc) in q.iter(world) {
        if soc.cohort.validate_invariants().is_err() && bad.len() < 16 {
            bad.push(format!("node:{}", sp.id.node_index));
        }
    }
    bad.sort();
    bad
}

fn find_bad_ledger_orgs(world: &mut World) -> Vec<String> {
    let mut bad = Vec::new();
    let mut q = world.query::<&Organisation>();
    for org in q.iter(world) {
        let l = org.ledger;
        if (!l.cash_balance.is_finite()
            || !l.debt_balance.is_finite()
            || !l.credit_limit.is_finite()
            || l.debt_balance < 0.0
            || l.credit_limit < 0.0)
            && bad.len() < 16
        {
            bad.push(format!("org:{}({})", org.id.0, org.name));
        }
    }
    bad.sort();
    bad
}

fn extract_top_stockpiles(econ: &NodeEconomy) -> Vec<TracedStockpile> {
    let mut cells = Vec::new();
    for (cat_idx, cat) in ResourceCategory::ALL.iter().enumerate() {
        for tier_idx in 0..4 {
            let cell = econ.stockpiles.cells[cat_idx][tier_idx];
            if cell.current_kt > 0.0 {
                cells.push(TracedStockpile {
                    category: format!("{cat:?}"),
                    tier: (tier_idx + 1) as u8,
                    mass_kt: cell.current_kt,
                    spot_price: cell.potential_spot,
                });
            }
        }
    }
    cells.sort_by(|a, b| b.mass_kt.total_cmp(&a.mass_kt));
    cells.truncate(3);
    cells
}
