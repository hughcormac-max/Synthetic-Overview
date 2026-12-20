//! Pass 1: Deterministic conserved regional power grid demand evaluation,
//! renewable output, surplus/deficit dispatch, and conservation verification.

use crate::neumaier::NeumaierSum;
use crate::types::{AstroNodeId, SimError};
use crate::utility::{
    ConnectedPowerGridTelemetry, PowerCorridorEdge, PowerCorridorFlow, UtilitySolverConfig,
};
use crate::utility_solver::power_dispatch::{
    PowerPassOutcome, charge_storage, discharge_storage, dispatch_source_tier, shed_priority_tiers,
};
use crate::utility_solver::power_eval::{apply_grid_stack_results, evaluate_grid_stacks};
use crate::utility_solver::power_flow::solve_grid_edge_flows;
use crate::utility_solver::power_grid::build_body_grids;
use crate::utility_solver::scratch::UtilitySolverScratch;
use crate::utility_solver::types::{DISPATCH_SOURCES, GridBuild, PrecomputedDiurnal};

const POWER_CONSERVATION_TOL_GW: f64 = 1.0e-9;

pub(super) fn solve_power_pass(
    body_ids: &[AstroNodeId],
    config: &UtilitySolverConfig,
    power_corridors: &[PowerCorridorEdge],
    scratch: &mut UtilitySolverScratch,
    grids_out: &mut Vec<ConnectedPowerGridTelemetry>,
    flows_out: &mut Vec<PowerCorridorFlow>,
) -> Result<PowerPassOutcome, SimError> {
    grids_out.clear();
    flows_out.clear();
    flows_out.extend(power_corridors.iter().map(|e| PowerCorridorFlow {
        corridor_id: e.id,
        node_a: e.node_a,
        node_b: e.node_b,
        flow_gw: 0.0,
        capacity_gw: e.capacity_gw as f32,
        operational: e.operational,
    }));
    scratch.fuel_burned_acc = [NeumaierSum::new(); 4];
    let diurnal = PrecomputedDiurnal::from_spec(config.diurnal_urban_curve);
    let idle = config.compute_idle_power_fraction.clamp(0.0, 1.0);
    let mut outcome = PowerPassOutcome {
        max_residual_gw: 0.0,
        total_demand_gw: 0.0,
        total_served_gw: 0.0,
        total_p0_demand_gw: 0.0,
        total_p0_served_gw: 0.0,
        fuel_burned_kt: [0.0; 4],
    };
    let mut next_grid_id = 0u32;

    for &body_id in body_ids {
        build_body_grids(body_id, power_corridors, scratch, &mut next_grid_id);
        let has_o2 = config.has_ambient_oxidizer.get(&body_id).copied().unwrap_or(true);
        let grid_count = scratch.grid_builds.len();
        for g_idx in 0..grid_count {
            let grid = scratch.grid_builds[g_idx];
            let telem = solve_single_grid(
                body_id, has_o2, idle, diurnal, config.power_line_loss_per_1000km,
                grid, power_corridors, scratch, &mut outcome, flows_out,
            )?;
            grids_out.push(telem);
        }
    }
    for slot in 0..4 {
        outcome.fuel_burned_kt[slot] = scratch.fuel_burned_acc[slot].total();
    }
    Ok(outcome)
}

#[allow(clippy::too_many_arguments)]
fn solve_single_grid(
    body_id: AstroNodeId,
    has_o2: bool,
    idle: f64,
    diurnal: PrecomputedDiurnal,
    loss_per_1000km: f64,
    grid: GridBuild,
    power_corridors: &[PowerCorridorEdge],
    scratch: &mut UtilitySolverScratch,
    outcome: &mut PowerPassOutcome,
    flows_out: &mut [PowerCorridorFlow],
) -> Result<ConnectedPowerGridTelemetry, SimError> {
    let range = grid.stack_start..(grid.stack_start + grid.stack_len);
    for bucket in &mut scratch.grid_dispatch_stacks {
        bucket.clear();
    }
    scratch.grid_storage_stacks.clear();

    let (tier_demand, ren_gen_gw) =
        evaluate_grid_stacks(body_id, idle, diurnal, range.clone(), scratch);
    let d_total: f64 = tier_demand.iter().sum();
    let loss_rate = grid_loss_rate(grid, loss_per_1000km);

    let (gen_gw, discharge_gw, load_gw, charge_gw, line_loss_gw, curtailed_gw, tier_f) =
        if ren_gen_gw >= d_total / (1.0 - loss_rate) {
            resolve_surplus_grid(body_id, d_total, loss_rate, ren_gen_gw, scratch)
        } else {
            resolve_deficit_grid(
                body_id, has_o2, &tier_demand, d_total, loss_rate, ren_gen_gw, scratch,
            )
        };

    {
        let nodes = scratch.body_nodes.get_mut(&body_id).expect("body exists");
        apply_grid_stack_results(
            &scratch.grid_stack_indices[range],
            tier_f,
            nodes,
            &mut scratch.stacks,
            &scratch.preset_specs,
        );
    }

    solve_grid_edge_flows(body_id, grid, power_corridors, scratch, flows_out);

    let p0_f = if tier_demand[0] > 0.0 { tier_f[0] } else { 1.0 };
    let weighted_f = if d_total > 0.0 { (load_gw / d_total).clamp(0.0, 1.0) } else { 1.0 };
    let telem = ConnectedPowerGridTelemetry {
        grid_id: grid.grid_id,
        gen_gw,
        discharge_gw,
        load_gw,
        charge_gw,
        line_loss_gw,
        curtailed_gw,
        p0_fulfillment: p0_f,
        weighted_fulfillment: weighted_f,
    };
    verify_and_record_grid(telem, d_total, tier_demand[0], p0_f, outcome)?;
    Ok(telem)
}

fn grid_loss_rate(grid: GridBuild, loss_per_1000km: f64) -> f64 {
    if grid.active_nodes <= 1 || grid.edge_cap_sum <= 0.0 {
        return 0.0;
    }
    let mean_km = grid.edge_dist_cap_sum / grid.edge_cap_sum;
    (loss_per_1000km * mean_km / 1_000.0).clamp(0.0, 0.50)
}

fn verify_and_record_grid(
    telem: ConnectedPowerGridTelemetry,
    d_total: f64,
    p0_dem: f64,
    p0_f: f64,
    outcome: &mut PowerPassOutcome,
) -> Result<(), SimError> {
    let residual = telem.conservation_residual_gw();
    if !residual.is_finite() || residual > POWER_CONSERVATION_TOL_GW {
        return Err(SimError::ConservationViolation {
            domain: "power_grid",
            residual,
            tolerance: POWER_CONSERVATION_TOL_GW,
        });
    }
    outcome.max_residual_gw = outcome.max_residual_gw.max(residual);
    outcome.total_demand_gw += d_total;
    outcome.total_served_gw += telem.load_gw;
    outcome.total_p0_demand_gw += p0_dem;
    outcome.total_p0_served_gw += p0_dem * p0_f;
    Ok(())
}

fn resolve_surplus_grid(
    body_id: AstroNodeId,
    d_total: f64,
    loss_rate: f64,
    ren_gen_gw: f64,
    scratch: &mut UtilitySolverScratch,
) -> (f64, f64, f64, f64, f64, f64, [f64; 4]) {
    let req_busbar = d_total / (1.0 - loss_rate);
    let surplus_deliverable = ((ren_gen_gw - req_busbar) * (1.0 - loss_rate)).max(0.0);
    let charge_gw = if scratch.grid_storage_stacks.is_empty() {
        0.0
    } else {
        let nodes = scratch.body_nodes.get_mut(&body_id).expect("body exists");
        charge_storage(
            &scratch.grid_storage_stacks,
            surplus_deliverable,
            nodes,
            &mut scratch.stacks,
            &scratch.preset_specs,
            &mut scratch.charge_caps,
        )
    };
    let busbar_delivered = d_total + charge_gw;
    let busbar_used = (busbar_delivered / (1.0 - loss_rate)).min(ren_gen_gw);
    let line_loss_gw = (busbar_used - busbar_delivered).max(0.0);
    let curtailed_gw = (ren_gen_gw - busbar_used).max(0.0);
    (ren_gen_gw, 0.0, d_total, charge_gw, line_loss_gw, curtailed_gw, [1.0; 4])
}

fn resolve_deficit_grid(
    body_id: AstroNodeId,
    has_o2: bool,
    tier_demand: &[f64; 4],
    d_total: f64,
    loss_rate: f64,
    ren_gen_gw: f64,
    scratch: &mut UtilitySolverScratch,
) -> (f64, f64, f64, f64, f64, f64, [f64; 4]) {
    let req_busbar = d_total / (1.0 - loss_rate);
    let mut gen_gw = ren_gen_gw;
    let mut deficit = (req_busbar - ren_gen_gw).max(0.0);

    for (tier_idx, source) in DISPATCH_SOURCES.into_iter().enumerate() {
        if deficit <= 1.0e-12 {
            break;
        }
        if scratch.grid_dispatch_stacks[tier_idx].is_empty() {
            continue;
        }
        let disp = dispatch_source_tier(body_id, has_o2, source, tier_idx, deficit, scratch);
        gen_gw += disp;
        deficit = (deficit - disp).max(0.0);
    }

    let discharge_gw = if deficit > 1.0e-12 && !scratch.grid_storage_stacks.is_empty() {
        let nodes = scratch.body_nodes.get_mut(&body_id).expect("body exists");
        discharge_storage(
            &scratch.grid_storage_stacks,
            deficit,
            nodes,
            &mut scratch.stacks,
            &scratch.preset_specs,
            &mut scratch.dispatch_caps,
        )
    } else {
        0.0
    };

    let total_busbar = gen_gw + discharge_gw;
    let load_gw = (total_busbar * (1.0 - loss_rate)).min(d_total);
    let line_loss_gw = (total_busbar - load_gw).max(0.0);
    let tier_f = shed_priority_tiers(tier_demand, load_gw);
    (gen_gw, discharge_gw, load_gw, 0.0, line_loss_gw, 0.0, tier_f)
}
