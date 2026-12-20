//! Pass 3 of the daily logistics solver: pro-rata normalization across origin export caps,
//! destination headroom, corridor/feeder capacities, chokepoint daily caps, `ScalarFleetPool`
//! limits, and origin fuel stockpiles, followed by strictly mass-conserved commit.

use crate::logistics::{CargoBatch, SurfaceLogisticsGraph, TransportMode};
use crate::logistics_solver::flow::pipeline_loss_fraction;
use crate::logistics_solver::scratch::{CELL_COUNT, LogisticsSolverScratch, cell_flat_idx};
use crate::logistics_solver::types::{
    CorridorFlowRecord, FeederFlowRecord, LogisticsSolverConfig, LogisticsStepTelemetry,
};
use crate::resources::{CommodityTier, ResourceCategory};
use crate::types::OrganisationId;

const MASS_EPS: f64 = 1.0e-12;

/// Pass 3: pro-rata scales desired flows against all 6 operational constraints and commits.
pub(super) fn run_pass3_normalize_and_commit(
    day: u64,
    config: &LogisticsSolverConfig,
    graph: &mut SurfaceLogisticsGraph,
    scratch: &mut LogisticsSolverScratch,
    telemetry: &mut LogisticsStepTelemetry,
) {
    if scratch.candidates.is_empty() {
        return;
    }
    scratch.prepare_pass3_buffers(graph.corridors.len(), graph.chokepoints.len());
    accumulate_demands(graph, scratch);
    compute_scale_factors(config, graph, scratch);
    commit_normalized_flows(day, config, graph, scratch, telemetry);
}

fn accumulate_demands(graph: &SurfaceLogisticsGraph, scratch: &mut LogisticsSolverScratch) {
    for cand in &scratch.candidates {
        let f = cand.desired_kt;
        let c_bit = cell_flat_idx(cand.commodity.category.index(), cand.commodity.tier.index());
        scratch.export_sum[cand.origin_slot * CELL_COUNT + c_bit] += f;
        scratch.headroom_sum[cand.dest_slot * CELL_COUNT + c_bit] += f;
        if let Some(fc) = cand.fuel_commodity
            && cand.fuel_per_kt > 0.0
        {
            let f_bit = cell_flat_idx(fc.category.index(), fc.tier.index());
            scratch.fuel_sum[cand.origin_slot * CELL_COUNT + f_bit] += f * cand.fuel_per_kt;
        }
        if let Some(c_idx) = cand.corridor_idx {
            scratch.corridor_sum[c_idx] += f;
            for &cp_id in &graph.corridors[c_idx].chokepoints_crossed {
                if let Some(&cp_idx) = scratch.chokepoint_index.get(&cp_id) {
                    scratch.chokepoint_sum[cp_idx] += f;
                }
            }
        }
        if let Some(e_idx) = cand.feeder_edge_idx {
            scratch.feeder_edge_sum[e_idx] += f;
        }
        if let Some(f_slot) = cand.fleet_slot {
            scratch.fleet_sum[f_slot] += f * cand.distance_km;
        }
    }
}

fn compute_scale_factors(
    config: &LogisticsSolverConfig,
    graph: &SurfaceLogisticsGraph,
    scratch: &mut LogisticsSolverScratch,
) {
    let export_frac = config.max_daily_export_fraction.clamp(0.0, 1.0);
    for (slot, node) in scratch.nodes.iter().enumerate() {
        for cat in ResourceCategory::ALL {
            let ci = cat.index();
            for tier in CommodityTier::ALL {
                let ti = tier.index();
                let idx = slot * CELL_COUNT + cell_flat_idx(ci, ti);
                let cell = node.stockpiles.cells[ci][ti];
                let exp_req = scratch.export_sum[idx];
                let fuel_req = scratch.fuel_sum[idx];
                let exp_cap = cell.current_kt * export_frac;
                if exp_req > exp_cap && exp_req > 0.0 {
                    scratch.export_scale[idx] = (exp_cap / exp_req).clamp(0.0, 1.0);
                }
                let scaled_exp = exp_req * scratch.export_scale[idx];
                let total_draw = scaled_exp + fuel_req;
                if total_draw > cell.current_kt && total_draw > 0.0 {
                    scratch.combined_scale[idx] = (cell.current_kt / total_draw).clamp(0.0, 1.0);
                }
                let hr_req = scratch.headroom_sum[idx];
                let hr = (cell.max_cap_kt - cell.current_kt - cell.incoming_in_transit_kt).max(0.0);
                if hr_req > hr && hr_req > 0.0 {
                    scratch.headroom_scale[idx] = (hr / hr_req).clamp(0.0, 1.0);
                }
            }
        }
    }
    scale_caps(&scratch.corridor_sum, &mut scratch.corridor_scale, |i| {
        graph.corridors[i].capacity_kt_day
    });
    scale_caps(&scratch.feeder_edge_sum, &mut scratch.feeder_edge_scale, |i| {
        scratch.feeder_edge_caps[i]
    });
    scale_caps(&scratch.chokepoint_sum, &mut scratch.chokepoint_scale, |i| {
        scratch.chokepoint_caps[i]
    });
    scale_caps(&scratch.fleet_sum, &mut scratch.fleet_scale, |i| {
        scratch.fleets[i].available_kt_km_day
    });
}

fn scale_caps(sums: &[f64], scales: &mut [f64], cap_fn: impl Fn(usize) -> f64) {
    for (i, &req) in sums.iter().enumerate() {
        let cap = cap_fn(i).max(0.0);
        if req > cap && req > 0.0 {
            scales[i] = (cap / req).clamp(0.0, 1.0);
        }
    }
}

fn commit_normalized_flows(
    day: u64,
    config: &LogisticsSolverConfig,
    graph: &mut SurfaceLogisticsGraph,
    scratch: &mut LogisticsSolverScratch,
    telemetry: &mut LogisticsStepTelemetry,
) {
    let cand_len = scratch.candidates.len();
    for i in 0..cand_len {
        let cand = scratch.candidates[i].clone();
        let scale = candidate_scale(&cand, graph, scratch);
        let mass_kt = clamp_live_mass(&cand, cand.desired_kt * scale, scratch);
        if mass_kt <= MASS_EPS {
            continue;
        }
        apply_committed_flow(day, &cand, mass_kt, config, graph, scratch, telemetry);
    }
}

fn candidate_scale(
    cand: &crate::logistics_solver::scratch::FlowCandidate,
    graph: &SurfaceLogisticsGraph,
    scratch: &LogisticsSolverScratch,
) -> f64 {
    let c_bit = cell_flat_idx(cand.commodity.category.index(), cand.commodity.tier.index());
    let o_key = cand.origin_slot * CELL_COUNT + c_bit;
    let d_key = cand.dest_slot * CELL_COUNT + c_bit;
    let mut scale = (scratch.export_scale[o_key] * scratch.combined_scale[o_key])
        .min(scratch.headroom_scale[d_key]);
    if let Some(fc) = cand.fuel_commodity
        && cand.fuel_per_kt > 0.0
    {
        let f_key = cand.origin_slot * CELL_COUNT
            + cell_flat_idx(fc.category.index(), fc.tier.index());
        scale = scale.min(scratch.combined_scale[f_key]);
    }
    if let Some(c_idx) = cand.corridor_idx {
        scale = scale.min(scratch.corridor_scale[c_idx]);
        for &cp_id in &graph.corridors[c_idx].chokepoints_crossed {
            if let Some(&cp_idx) = scratch.chokepoint_index.get(&cp_id) {
                scale = scale.min(scratch.chokepoint_scale[cp_idx]);
            }
        }
    }
    if let Some(e_idx) = cand.feeder_edge_idx {
        scale = scale.min(scratch.feeder_edge_scale[e_idx]);
    }
    if let Some(f_slot) = cand.fleet_slot {
        scale = scale.min(scratch.fleet_scale[f_slot]);
    }
    scale
}

fn clamp_live_mass(
    cand: &crate::logistics_solver::scratch::FlowCandidate,
    mut mass_kt: f64,
    scratch: &LogisticsSolverScratch,
) -> f64 {
    if mass_kt <= MASS_EPS {
        return 0.0;
    }
    let ci = cand.commodity.category.index();
    let ti = cand.commodity.tier.index();
    let d_cell = scratch.nodes[cand.dest_slot].stockpiles.cells[ci][ti];
    let live_headroom = (d_cell.max_cap_kt - d_cell.current_kt - d_cell.incoming_in_transit_kt).max(0.0);
    mass_kt = mass_kt.min(live_headroom);

    let avail_cargo = scratch.nodes[cand.origin_slot].stockpiles.cells[ci][ti].current_kt;
    if let Some(fc) = cand.fuel_commodity {
        if cand.fuel_per_kt > 0.0 {
            let avail_fuel = scratch.nodes[cand.origin_slot].stockpiles.cells[fc.category.index()]
                [fc.tier.index()]
            .current_kt;
            if fc == cand.commodity {
                mass_kt = mass_kt.min(avail_fuel / (1.0 + cand.fuel_per_kt));
            } else {
                mass_kt = mass_kt.min(avail_cargo).min(avail_fuel / cand.fuel_per_kt);
            }
        } else {
            mass_kt = mass_kt.min(avail_cargo);
        }
    } else {
        mass_kt = mass_kt.min(avail_cargo);
    }
    mass_kt.max(0.0)
}

fn apply_committed_flow(
    day: u64,
    cand: &crate::logistics_solver::scratch::FlowCandidate,
    mass_kt: f64,
    config: &LogisticsSolverConfig,
    graph: &mut SurfaceLogisticsGraph,
    scratch: &mut LogisticsSolverScratch,
    telemetry: &mut LogisticsStepTelemetry,
) {
    let ci = cand.commodity.category.index();
    let ti = cand.commodity.tier.index();
    scratch.nodes[cand.origin_slot].stockpiles.cells[ci][ti].current_kt =
        (scratch.nodes[cand.origin_slot].stockpiles.cells[ci][ti].current_kt - mass_kt).max(0.0);
    scratch.nodes[cand.origin_slot].mark_dirty(ci, ti);

    if let Some(fc) = cand.fuel_commodity
        && cand.fuel_per_kt > 0.0
    {
        let fuel_burned = mass_kt * cand.fuel_per_kt;
        let (fci, fti) = (fc.category.index(), fc.tier.index());
        let cell = &mut scratch.nodes[cand.origin_slot].stockpiles.cells[fci][fti];
        let before_f = cell.current_kt;
        let after_f = (before_f - fuel_burned).max(0.0);
        let actual_fuel = before_f - after_f;
        cell.current_kt = after_f;
        scratch.nodes[cand.origin_slot].mark_dirty(fci, fti);
        if actual_fuel > 0.0 {
            scratch.summary_acc.fuel_burned.add(fci, fti, actual_fuel);
        }
    }

    scratch.summary_acc.add_dispatch(cand.mode, mass_kt);
    let origin = scratch.nodes[cand.origin_slot].id;
    let destination = scratch.nodes[cand.dest_slot].id;
    if let Some(c_idx) = cand.corridor_idx {
        telemetry.corridor_daily_flows.push(CorridorFlowRecord {
            corridor_id: graph.corridors[c_idx].id,
            origin,
            destination,
            commodity: cand.commodity,
            mass_kt,
        });
    } else if cand.mode == TransportMode::LocalFeeder {
        telemetry.feeder_flows.push(FeederFlowRecord {
            origin,
            destination,
            commodity: cand.commodity,
            mass_kt,
        });
    }

    if cand.delay_days == 0 {
        let loss_frac = pipeline_loss_fraction(cand.mode, cand.distance_km, config);
        let loss = mass_kt * loss_frac;
        let delivered = mass_kt - loss;
        scratch.nodes[cand.dest_slot].stockpiles.cells[ci][ti].current_kt += delivered;
        scratch.nodes[cand.dest_slot].mark_dirty(ci, ti);
        scratch.summary_acc.arrived_kt.add(delivered);
        if loss > 0.0 {
            scratch.summary_acc.pipeline_loss.add(ci, ti, loss);
        }
    } else if let Some(c_idx) = cand.corridor_idx {
        let fleet_pool_id = cand.fleet_slot.map(|s| scratch.fleets[s].id);
        let locked_fleet_kt_km_day = if fleet_pool_id.is_some() {
            mass_kt * cand.distance_km / f64::from(cand.delay_days.max(1))
        } else {
            0.0
        };
        let owner_org = scratch.nodes[cand.origin_slot]
            .sovereign_org
            .or_else(|| cand.fleet_slot.map(|s| scratch.fleets[s].owner_org_id))
            .unwrap_or(OrganisationId(0));
        let batch = CargoBatch {
            commodity: cand.commodity,
            mass_kt,
            origin_node: scratch.nodes[cand.origin_slot].id,
            owner_org,
            fleet_pool_id,
            locked_fleet_kt_km_day,
        };
        graph.corridors[c_idx]
            .in_transit
            .push_back((day.saturating_add(u64::from(cand.delay_days)), batch));
        scratch.nodes[cand.dest_slot].stockpiles.cells[ci][ti].incoming_in_transit_kt += mass_kt;
        scratch.nodes[cand.dest_slot].mark_dirty(ci, ti);
    }
}
