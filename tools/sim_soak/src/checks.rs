//! Tiered Hard-Fail and Balanced Equilibrium invariant checks for `tools/sim_soak`.

use std::collections::HashSet;

use bevy_ecs::prelude::World;
use sim_core::{
    AssetStack, ClassAArchetype, ClassBCorridorKind, ClassCFleetKind, CohortGrid,
    InvariantCheckResult, NodeEconomy, NodeSociety, Organisation, SliceGate, SoakAcceptanceBounds,
    SurfaceLogisticsGraph,
};
use sim_data::BalanceCatalog;

use crate::slice2_checks::{Slice2RunTelemetry, append_slice2_logistics_checks};
use crate::slice3_checks::{Slice3RunTelemetry, append_slice3_equilibrium_checks};
use crate::utility_checks::{UtilityRunTelemetry, append_slice1_utility_checks};

/// Evaluation inputs for end-of-soak world invariant verification.
#[derive(Debug, Clone, Copy)]
pub struct CheckContext<'a> {
    pub catalog: &'a BalanceCatalog,
    pub slice_gate: SliceGate,
    pub bounds: &'a SoakAcceptanceBounds,
    pub replay_hash: Option<u64>,
    pub final_hash: u64,
    pub is_micro_earth: bool,
    pub has_hydrated_nodes: bool,
    pub utility: Option<UtilityRunTelemetry>,
    pub slice2: Option<&'a Slice2RunTelemetry>,
    pub slice3: Option<&'a Slice3RunTelemetry>,
}

/// Runs all Slice 0 contract, stockpile, cohort, chokepoint, and Slice 1+ utility checks.
pub fn evaluate_world_checks(world: &mut World, ctx: &CheckContext<'_>) -> Vec<InvariantCheckResult> {
    let mut checks = Vec::new();

    if let Some(other_hash) = ctx.replay_hash {
        checks.push(check_determinism(ctx.final_hash, other_hash, ctx.bounds));
    }

    checks.push(InvariantCheckResult {
        name: "balance_catalog_valid".to_string(),
        passed: ctx.catalog.validate().is_ok(),
        observed: format!(
            "{:?} ({} presets)",
            ctx.catalog.stage,
            ctx.catalog.presets.len()
        ),
        bound: "28 primitives + closure rules".to_string(),
    });

    if ctx.has_hydrated_nodes {
        checks.push(check_stockpiles(world));
        checks.push(check_cohorts(world));
        checks.push(check_organisations(world));
    }
    if ctx.is_micro_earth {
        checks.push(check_primitive_coverage(world, ctx.catalog));
    }
    checks.push(check_chokepoints(world, ctx.is_micro_earth));

    append_slice1_utility_checks(&mut checks, ctx.slice_gate, ctx.bounds, ctx.utility);
    append_slice2_logistics_checks(&mut checks, ctx.slice_gate, ctx.bounds, ctx.slice2);
    append_slice3_equilibrium_checks(world, &mut checks, ctx.slice_gate, ctx.bounds, ctx.slice3);

    checks
}

fn check_determinism(
    final_hash: u64,
    other_hash: u64,
    bounds: &SoakAcceptanceBounds,
) -> InvariantCheckResult {
    let passed = !bounds.require_exact_determinism || other_hash == final_hash;
    InvariantCheckResult {
        name: "determinism_replay_hash".to_string(),
        passed,
        observed: format!("0x{final_hash:016x} vs 0x{other_hash:016x}"),
        bound: "exact match".to_string(),
    }
}

fn check_stockpiles(world: &mut World) -> InvariantCheckResult {
    let mut errors = 0usize;
    let mut q = world.query::<&NodeEconomy>();
    for econ in q.iter(world) {
        if econ.stockpiles.validate_invariants().is_err() {
            errors += 1;
        }
    }
    InvariantCheckResult {
        name: "stockpile_invariants".to_string(),
        passed: errors == 0,
        observed: format!("{errors} violating nodes"),
        bound: "0 violations".to_string(),
    }
}

fn check_cohorts(world: &mut World) -> InvariantCheckResult {
    let mut errors = 0usize;
    let mut total_pop = 0u64;
    let mut rollup = CohortGrid::boxed_zero();
    let mut q = world.query::<&NodeSociety>();
    for soc in q.iter(world) {
        if soc.cohort.validate_invariants().is_err() {
            errors += 1;
        }
        let headcount = soc.cohort.total_headcount();
        if headcount > 0 {
            total_pop += headcount;
            rollup.add_assign_exact(&soc.cohort);
        }
    }
    let rollup_ok = rollup.validate_invariants().is_ok() && rollup.total_headcount() == total_pop;
    InvariantCheckResult {
        name: "cohort_grid_zero_drift".to_string(),
        passed: errors == 0 && rollup_ok,
        observed: format!("pop={total_pop}, node_errors={errors}, rollup_ok={rollup_ok}"),
        bound: "0 drift across all 45 pair matrices".to_string(),
    }
}

fn check_organisations(world: &mut World) -> InvariantCheckResult {
    let mut count = 0usize;
    let mut invalid = 0usize;
    let mut q = world.query::<&Organisation>();
    for org in q.iter(world) {
        count += 1;
        if org.priorities.validate_normalized().is_err() || org.governance.validate().is_err() {
            invalid += 1;
        }
    }
    InvariantCheckResult {
        name: "organisation_governance_valid".to_string(),
        passed: count >= 5 && invalid == 0,
        observed: format!("orgs={count}, invalid={invalid}"),
        bound: ">=5 orgs, 0 invalid".to_string(),
    }
}

fn check_primitive_coverage(world: &mut World, catalog: &BalanceCatalog) -> InvariantCheckResult {
    let mut seen_a = HashSet::new();
    let mut q = world.query::<&AssetStack>();
    for stack in q.iter(world) {
        seen_a.insert(stack.key.archetype);
    }
    let a_ok = seen_a.len() == ClassAArchetype::COUNT;
    let b_ok = catalog.corridors.len() == ClassBCorridorKind::COUNT;
    let c_ok = catalog.fleet_pools.len() == ClassCFleetKind::COUNT;
    InvariantCheckResult {
        name: "all_28_primitives_covered".to_string(),
        passed: a_ok && b_ok && c_ok,
        observed: format!(
            "A={}/{}, B={}/{}, C={}/{}",
            seen_a.len(),
            ClassAArchetype::COUNT,
            catalog.corridors.len(),
            ClassBCorridorKind::COUNT,
            catalog.fleet_pools.len(),
            ClassCFleetKind::COUNT
        ),
        bound: "A=21/21, B=5/5, C=2/2".to_string(),
    }
}

fn check_chokepoints(world: &mut World, is_micro: bool) -> InvariantCheckResult {
    let Some(graph) = world.get_resource::<SurfaceLogisticsGraph>() else {
        return InvariantCheckResult {
            name: "chokepoints_resolved".to_string(),
            passed: false,
            observed: "missing SurfaceLogisticsGraph".to_string(),
            bound: "all resolved".to_string(),
        };
    };
    let expected = if is_micro { 2 } else { 13 };
    let count = graph.chokepoints.len();
    let valid_edges = graph
        .chokepoints
        .iter()
        .all(|cp| cp.resolved_edge.0 != cp.resolved_edge.1);
    InvariantCheckResult {
        name: "chokepoints_resolved".to_string(),
        passed: count == expected && valid_edges,
        observed: format!("{count}/{expected} resolved, distinct_edges={valid_edges}"),
        bound: format!("{expected}/{expected} distinct Hydrospheric pairs"),
    }
}
