//! Pass 1: Deterministic conserved regional power grid demand evaluation,
//! renewable output, surplus/deficit dispatch, and conservation verification.

use crate::assets::ClassAArchetype;
use crate::types::{AstroNodeId, SimError};
use crate::utility::{
    ConnectedPowerGridTelemetry, PowerCorridorEdge, PowerPriority, PowerSourceKind,
    UtilitySolverConfig, evaluate_diurnal_multiplier,
};
use crate::utility_solver::power_dispatch::{
    PowerPassOutcome, charge_storage, discharge_storage, dispatch_source_tier, shed_priority_tiers,
};
use crate::utility_solver::power_grid::{GridBuild, build_body_grids};
use crate::utility_solver::types::{NodeWork, StackWork, UtilitySolverScratch};

const POWER_CONSERVATION_TOL_GW: f64 = 1.0e-9;

pub(super) fn solve_power_pass(
    body_ids: &[AstroNodeId],
    config: &UtilitySolverConfig,
    power_corridors: &[PowerCorridorEdge],
    scratch: &mut UtilitySolverScratch,
    grids_out: &mut Vec<ConnectedPowerGridTelemetry>,
) -> Result<PowerPassOutcome, SimError> {
    grids_out.clear();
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
        let grids = build_body_grids(body_id, power_corridors, scratch, &mut next_grid_id);
        let has_o2 = config.has_ambient_oxidizer.get(&body_id).copied().unwrap_or(true);
        for grid in &grids {
            let telem = solve_single_grid(body_id, has_o2, config, grid, scratch, &mut outcome)?;
            grids_out.push(telem);
        }
    }
    Ok(outcome)
}

fn solve_single_grid(
    body_id: AstroNodeId,
    has_o2: bool,
    config: &UtilitySolverConfig,
    grid: &GridBuild,
    scratch: &mut UtilitySolverScratch,
    outcome: &mut PowerPassOutcome,
) -> Result<ConnectedPowerGridTelemetry, SimError> {
    let nodes = scratch.body_nodes.get_mut(&body_id).expect("body exists");
    let tier_demand = compute_grid_demands(config, &grid.stack_indices, nodes, &mut scratch.stacks);
    let d_total: f64 = tier_demand.iter().sum();
    let loss_rate = grid_loss_rate(grid, config.power_line_loss_per_1000km);
    let ren_gen_gw = compute_renewable_gen(&grid.stack_indices, nodes, &scratch.stacks);

    let (gen_gw, discharge_gw, load_gw, charge_gw, line_loss_gw, curtailed_gw, tier_f) =
        if ren_gen_gw >= d_total / (1.0 - loss_rate) {
            resolve_surplus_grid(grid, d_total, loss_rate, ren_gen_gw, &mut scratch.stacks)
        } else {
            resolve_deficit_grid(
                body_id, has_o2, config, grid, &tier_demand, d_total, loss_rate, ren_gen_gw,
                scratch, outcome,
            )
        };

    let nodes = scratch.body_nodes.get_mut(&body_id).expect("body exists");
    apply_grid_stack_results(&grid.stack_indices, tier_f, nodes, &mut scratch.stacks);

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

fn grid_loss_rate(grid: &GridBuild, loss_per_1000km: f64) -> f64 {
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

fn compute_grid_demands(
    config: &UtilitySolverConfig,
    stack_indices: &[usize],
    nodes: &[NodeWork],
    stacks: &mut [StackWork],
) -> [f64; 4] {
    let idle = config.compute_idle_power_fraction.clamp(0.0, 1.0);
    let mut tier_demand = [0.0_f64; 4];
    for &s_idx in stack_indices {
        let sw = &mut stacks[s_idx];
        let p_max = sw.power_draw_gw.max(0.0) * f64::from(sw.count) * sw.health;
        let demand = match sw.archetype {
            ClassAArchetype::EnergyStorage => 0.0,
            ClassAArchetype::ComputeNode => p_max * (idle + (1.0 - idle) * sw.prev_util),
            _ => {
                let mut d = p_max;
                if sw.applies_diurnal_curve {
                    d *= evaluate_diurnal_multiplier(
                        nodes[sw.node_idx].local_solar_hour,
                        config.diurnal_urban_curve,
                    );
                }
                if sw.power_priority != PowerPriority::P0LifeSupportBootstrap
                    && sw.local_compute_load > sw.local_compute_gen
                {
                    d *= sw.prev_compute_fulfillment;
                }
                d
            }
        };
        sw.demand_gw = demand.max(0.0);
        tier_demand[sw.power_priority as usize] += sw.demand_gw;
    }
    tier_demand
}

fn compute_renewable_gen(
    stack_indices: &[usize],
    nodes: &mut [NodeWork],
    stacks: &[StackWork],
) -> f64 {
    let mut total = 0.0_f64;
    for &s_idx in stack_indices {
        let sw = &stacks[s_idx];
        if sw.archetype != ClassAArchetype::PowerPlant {
            continue;
        }
        let cap = sw.output_rate.max(0.0) * f64::from(sw.count) * sw.health;
        let node = &mut nodes[sw.node_idx];
        let plant_gw = match sw.power_source {
            Some(PowerSourceKind::SolarPv) => cap * (node.solar_irradiance / 1_000.0).clamp(0.0, 1.0),
            Some(PowerSourceKind::Wind) => {
                let base = f64::from(node.wind_cf).clamp(0.0, 1.0);
                let cf = if node.is_coastal() {
                    (base * (1.0 + sw.ocean_adjacency_bonus.max(0.0))).clamp(0.0, 1.0)
                } else {
                    base
                };
                cap * cf
            }
            Some(PowerSourceKind::Geothermal) => cap * f64::from(node.geo_pot).clamp(0.0, 1.0),
            _ => 0.0,
        };
        node.power_gen_gw += plant_gw;
        total += plant_gw;
    }
    total
}

fn resolve_surplus_grid(
    grid: &GridBuild,
    d_total: f64,
    loss_rate: f64,
    ren_gen_gw: f64,
    stacks: &mut [StackWork],
) -> (f64, f64, f64, f64, f64, f64, [f64; 4]) {
    let req_busbar = d_total / (1.0 - loss_rate);
    let surplus_deliverable = ((ren_gen_gw - req_busbar) * (1.0 - loss_rate)).max(0.0);
    let charge_gw = charge_storage(&grid.stack_indices, surplus_deliverable, stacks);
    let busbar_delivered = d_total + charge_gw;
    let busbar_used = (busbar_delivered / (1.0 - loss_rate)).min(ren_gen_gw);
    let line_loss_gw = (busbar_used - busbar_delivered).max(0.0);
    let curtailed_gw = (ren_gen_gw - busbar_used).max(0.0);
    (ren_gen_gw, 0.0, d_total, charge_gw, line_loss_gw, curtailed_gw, [1.0; 4])
}

#[allow(clippy::too_many_arguments)]
fn resolve_deficit_grid(
    body_id: AstroNodeId,
    has_o2: bool,
    config: &UtilitySolverConfig,
    grid: &GridBuild,
    tier_demand: &[f64; 4],
    d_total: f64,
    loss_rate: f64,
    ren_gen_gw: f64,
    scratch: &mut UtilitySolverScratch,
    outcome: &mut PowerPassOutcome,
) -> (f64, f64, f64, f64, f64, f64, [f64; 4]) {
    let req_busbar = d_total / (1.0 - loss_rate);
    let mut gen_gw = ren_gen_gw;
    let mut deficit = (req_busbar - ren_gen_gw).max(0.0);

    for source in [
        PowerSourceKind::NuclearFission,
        PowerSourceKind::Hydro,
        PowerSourceKind::Coal,
        PowerSourceKind::GasCcgt,
        PowerSourceKind::OilPeaker,
    ] {
        if deficit <= 1.0e-12 {
            break;
        }
        let disp = dispatch_source_tier(
            body_id, has_o2, source, deficit, config, &grid.stack_indices, scratch, outcome,
        );
        gen_gw += disp;
        deficit = (deficit - disp).max(0.0);
    }

    let nodes = scratch.body_nodes.get_mut(&body_id).expect("body exists");
    let discharge_gw = if deficit > 1.0e-12 {
        discharge_storage(&grid.stack_indices, deficit, nodes, &mut scratch.stacks)
    } else {
        0.0
    };

    let total_busbar = gen_gw + discharge_gw;
    let load_gw = (total_busbar * (1.0 - loss_rate)).min(d_total);
    let line_loss_gw = (total_busbar - load_gw).max(0.0);
    let tier_f = shed_priority_tiers(tier_demand, load_gw);
    (gen_gw, discharge_gw, load_gw, 0.0, line_loss_gw, 0.0, tier_f)
}

fn apply_grid_stack_results(
    stack_indices: &[usize],
    tier_f: [f64; 4],
    nodes: &mut [NodeWork],
    stacks: &mut [StackWork],
) {
    for &s_idx in stack_indices {
        let sw = &mut stacks[s_idx];
        let pf = if sw.archetype == ClassAArchetype::EnergyStorage {
            let cap = sw.output_rate.max(0.0) * f64::from(sw.count) * sw.health;
            nodes[sw.node_idx].storage_gwh += sw.stored_energy_gwh;
            nodes[sw.node_idx].storage_cap_gwh += cap;
            tier_f[0]
        } else {
            let tier = sw.power_priority as usize;
            nodes[sw.node_idx].power_demand_gw += sw.demand_gw;
            nodes[sw.node_idx].power_served_gw += sw.demand_gw * tier_f[tier];
            tier_f[tier]
        };
        sw.power_fulfillment = pf;
    }
}
