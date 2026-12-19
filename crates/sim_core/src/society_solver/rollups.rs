//! Exact additive `Nation-Org` `CohortGrid` roll-ups and summary aggregation.

use bevy_ecs::prelude::{Entity, World};

use crate::society::{CohortAxis, CohortGrid, EmploymentStatus};
use crate::types::{OrganisationId, SimError, SurfaceNodeId};
use crate::world::{NodeSociety, NodeSpatial};

use super::scratch::SocietySolverScratch;
use super::{NationOrgRollups, SocietyStepSummary};

/// Rebuilds `NationOrgRollups` deterministically as the exact element-wise additive sum
/// of all inhabited sovereign `SurfaceNode` `CohortGrid`s (zero drift).
pub fn rebuild_nation_org_rollups(world: &mut World) -> Result<u32, SimError> {
    let mut rollups = world
        .remove_resource::<NationOrgRollups>()
        .unwrap_or_default();
    let mut scratch = world
        .remove_resource::<SocietySolverScratch>()
        .unwrap_or_default();

    let count = rebuild_rollups_in_place(world, &mut rollups, &mut scratch.rollup_order)?;

    world.insert_resource(rollups);
    world.insert_resource(scratch);
    Ok(count)
}

/// Rebuilds `rollups` in place reusing existing `Box<CohortGrid>` buffers to avoid per-tick churn.
pub(super) fn rebuild_rollups_in_place(
    world: &mut World,
    rollups: &mut NationOrgRollups,
    order_buf: &mut Vec<(SurfaceNodeId, Entity, OrganisationId)>,
) -> Result<u32, SimError> {
    for grid in rollups.by_org.values_mut() {
        grid.cells.fill(0);
    }

    order_buf.clear();
    {
        let mut query = world.query::<(Entity, &NodeSpatial, &NodeSociety)>();
        for (entity, spatial, soc) in query.iter(world) {
            if soc.cohort.total_headcount() == 0 {
                continue;
            }
            if let Some(org_id) = soc.sovereign_org_id {
                order_buf.push((spatial.id, entity, org_id));
            }
        }
    }
    order_buf.sort_unstable_by_key(|entry| entry.0);

    for &(_, entity, org_id) in order_buf.iter() {
        if let Some(soc) = world.get::<NodeSociety>(entity) {
            let entry = rollups
                .by_org
                .entry(org_id)
                .or_insert_with(CohortGrid::boxed_zero);
            entry.add_assign_exact(&soc.cohort);
        }
    }

    rollups.by_org.retain(|_, grid| grid.total_headcount() > 0);
    for grid in rollups.by_org.values() {
        grid.validate_invariants()?;
    }

    Ok(rollups.by_org.len() as u32)
}

/// Computes deterministic aggregate population, labor, unrest, and cohesion telemetry.
pub(super) fn summarize_society_world(
    world: &World,
    scratch: &SocietySolverScratch,
    day: u64,
    births_this_step: u64,
    deaths_this_step: u64,
    nation_rollup_count: u32,
    mean_staffing_ratio: f64,
) -> SocietyStepSummary {
    let mut total_population = 0u64;
    let mut total_employed = 0u64;
    let mut total_unemployed = 0u64;
    let mut weighted_unrest = 0.0_f64;
    let mut weighted_cohesion = 0.0_f64;

    for nw in &scratch.nodes {
        let Some(soc) = world.get::<NodeSociety>(nw.entity) else {
            continue;
        };
        let pop = soc.cohort.total_headcount();
        if pop == 0 {
            continue;
        }
        let emp = soc.cohort.marginal(CohortAxis::EmploymentStatus);
        total_population += pop;
        total_unemployed += emp[EmploymentStatus::Unemployed as usize];
        total_employed += emp[EmploymentStatus::Employed as usize];
        weighted_unrest += (pop as f64) * f64::from(soc.local_unrest);
        weighted_cohesion += (pop as f64) * f64::from(soc.local_cohesion);
    }

    let labor_force = total_employed + total_unemployed;
    let unemployment_rate = if labor_force > 0 {
        (total_unemployed as f64) / (labor_force as f64)
    } else {
        0.0
    };
    let (mean_unrest, mean_cohesion) = if total_population > 0 {
        let pop_f = total_population as f64;
        (weighted_unrest / pop_f, weighted_cohesion / pop_f)
    } else {
        (0.0, 0.0)
    };

    SocietyStepSummary {
        day,
        total_population,
        total_employed,
        total_unemployed,
        unemployment_rate,
        births_this_step,
        deaths_this_step,
        active_nodes: scratch.nodes.len() as u32,
        nation_rollup_count,
        mean_staffing_ratio,
        mean_unrest,
        mean_cohesion,
    }
}
