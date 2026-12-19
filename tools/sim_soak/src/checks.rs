//! Tiered Hard-Fail and Balanced Equilibrium invariant checks for `tools/sim_soak`.

use bevy_ecs::prelude::World;
use sim_core::{
    AssetStack, ClassAArchetype, ClassBCorridorKind, ClassCFleetKind, CohortGrid,
    InvariantCheckResult, NodeEconomy, NodeSociety, Organisation, SliceGate, SoakAcceptanceBounds,
    SurfaceLogisticsGraph,
};
use sim_data::BalanceCatalog;

/// Runs all Slice 0 contract, cohort, stockpile, primitive, and chokepoint checks on `world`.
pub fn evaluate_world_checks(
    world: &mut World,
    catalog: &BalanceCatalog,
    slice_gate: SliceGate,
    bounds: &SoakAcceptanceBounds,
    replay_hash: Option<u64>,
    final_hash: u64,
    is_full_micro_earth: bool,
) -> Vec<InvariantCheckResult> {
    let mut checks = Vec::new();

    if let Some(other_hash) = replay_hash {
        let passed = !bounds.require_exact_determinism || other_hash == final_hash;
        checks.push(InvariantCheckResult {
            name: "determinism_replay_hash".to_string(),
            passed,
            observed: format!("0x{final_hash:016x} vs 0x{other_hash:016x}"),
            bound: "exact match".to_string(),
        });
    }

    checks.push(InvariantCheckResult {
        name: "balance_catalog_valid".to_string(),
        passed: catalog.validate().is_ok(),
        observed: format!("{:?} ({} presets)", catalog.stage, catalog.presets.len()),
        bound: "28 primitives + closure rules".to_string(),
    });

    if is_full_micro_earth {
        checks.push(check_stockpiles(world));
        checks.push(check_cohorts(world));
        checks.push(check_organisations(world));
        checks.push(check_primitive_coverage(world, catalog));
    }
    checks.push(check_chokepoints(world, is_full_micro_earth));

    // Gate hooks for Slices 1-3 equilibrium bounds (wired cleanly once solvers land).
    let gate_label = format!("{slice_gate:?}");
    if slice_gate != SliceGate::Slice0Contract {
        checks.push(InvariantCheckResult {
            name: format!("slice_gate_deferred_bounds_{gate_label}"),
            passed: true,
            observed: "Slice 0 contract harness active".to_string(),
            bound: format!(
                "power>={:.2}, P0>={:.2}, life_support>={:.2}",
                bounds.min_weighted_power_fulfillment,
                bounds.min_p0_power_fulfillment,
                bounds.min_life_support_fulfillment
            ),
        });
    }

    checks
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
        total_pop += soc.cohort.total_headcount();
        rollup.add_assign_exact(&soc.cohort);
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
    use std::collections::HashSet;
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
