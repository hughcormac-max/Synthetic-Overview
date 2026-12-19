//! Pass 1 (Arrivals & headroom re-queue) and Pass 2 (Dual-potential desired flow generation
//! for Tier 1 `LocalFeeder` and Tier 2 `TransportCorridor`s).

use crate::assets::ClassCFleetKind;
use crate::logistics::{CargoBatch, SurfaceLogisticsGraph, TransportCorridor, TransportMode};
use crate::logistics_solver::graph_extract::ordered_pair;
use crate::logistics_solver::scratch::{
    FleetWork, FlowCandidate, LogisticsSolverScratch, refresh_cell_potentials,
};
use crate::logistics_solver::types::{LogisticsSolverConfig, LogisticsStepSummary};
use crate::resources::{
    CommodityId, CommodityTier, ResourceCategory, evaluate_potential_curve,
};
use crate::types::{AstroNodeId, OrganisationId, SurfaceDomain};

const MASS_EPS: f64 = 1.0e-12;

/// Pass 1: delivers arriving `corridor.in_transit` batches (`arrival_day <= day`),
/// applying pipeline loss, enforcing destination headroom, and re-queuing excess at `day + 1`.
pub(super) fn run_pass1_arrivals(
    day: u64,
    config: &LogisticsSolverConfig,
    graph: &mut SurfaceLogisticsGraph,
    scratch: &mut LogisticsSolverScratch,
    summary: &mut LogisticsStepSummary,
) {
    let order_len = scratch.corridor_order.len();
    for oi in 0..order_len {
        let c_idx = scratch.corridor_order[oi];
        let corridor = &mut graph.corridors[c_idx];
        if corridor.in_transit.is_empty() {
            continue;
        }
        let Some(&dest_slot) = scratch.node_index.get(&corridor.destination) else {
            continue;
        };
        let loss_frac = pipeline_loss_fraction(corridor.mode, corridor.distance_km, config);
        let retain_frac = 1.0 - loss_frac;

        scratch.deferred_batches.clear();
        while let Some((arrival_day, batch)) = corridor.in_transit.pop_front() {
            if arrival_day > day {
                scratch.deferred_batches.push((arrival_day, batch));
                continue;
            }
            deliver_arriving_batch(
                day, dest_slot, batch, loss_frac, retain_frac, config, scratch, summary,
            );
        }
        for item in scratch.deferred_batches.drain(..) {
            corridor.in_transit.push_back(item);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn deliver_arriving_batch(
    day: u64,
    dest_slot: usize,
    batch: CargoBatch,
    loss_frac: f64,
    retain_frac: f64,
    config: &LogisticsSolverConfig,
    scratch: &mut LogisticsSolverScratch,
    summary: &mut LogisticsStepSummary,
) {
    let raw_mass = batch.mass_kt.max(0.0);
    if raw_mass == 0.0 {
        return;
    }
    let (ci, ti) = (batch.commodity.category.index(), batch.commodity.tier.index());
    let cell = &mut scratch.nodes[dest_slot].stockpiles.cells[ci][ti];
    let headroom = (cell.max_cap_kt - cell.current_kt).max(0.0);
    let max_deliverable = raw_mass * retain_frac;

    if headroom >= max_deliverable {
        let loss = raw_mass * loss_frac;
        let accepted = raw_mass - loss;
        cell.current_kt += accepted;
        cell.incoming_in_transit_kt = (cell.incoming_in_transit_kt - raw_mass).max(0.0);
        if cell.incoming_in_transit_kt < MASS_EPS {
            cell.incoming_in_transit_kt = 0.0;
        }
        summary.arrived_kt += accepted;
        summary.pipeline_loss_by_commodity_kt[ci][ti] += loss;
        summary.total_pipeline_loss_kt += loss;
        scratch.nodes[dest_slot].mark_dirty(ci, ti);
        refresh_cell_potentials(
            &mut scratch.nodes[dest_slot].stockpiles.cells[ci][ti],
            batch.commodity,
            config,
        );
    } else if headroom > 0.0 {
        let absorbed_raw = (headroom / retain_frac).min(raw_mass);
        let accepted = (absorbed_raw * retain_frac).min(headroom);
        let loss = (absorbed_raw - accepted).max(0.0);
        let residual_raw = (raw_mass - absorbed_raw).max(0.0);
        cell.current_kt += accepted;
        cell.incoming_in_transit_kt = (cell.incoming_in_transit_kt - absorbed_raw).max(0.0);
        if cell.incoming_in_transit_kt < MASS_EPS {
            cell.incoming_in_transit_kt = 0.0;
        }
        summary.arrived_kt += accepted;
        summary.pipeline_loss_by_commodity_kt[ci][ti] += loss;
        summary.total_pipeline_loss_kt += loss;
        scratch.nodes[dest_slot].mark_dirty(ci, ti);
        refresh_cell_potentials(
            &mut scratch.nodes[dest_slot].stockpiles.cells[ci][ti],
            batch.commodity,
            config,
        );
        if residual_raw > 0.0 {
            let frac = residual_raw / raw_mass;
            scratch.deferred_batches.push((
                day.saturating_add(1),
                CargoBatch {
                    mass_kt: residual_raw,
                    locked_fleet_kt_km_day: batch.locked_fleet_kt_km_day * frac,
                    ..batch
                },
            ));
        }
    } else {
        scratch.deferred_batches.push((day.saturating_add(1), batch));
    }
}

/// Ensures any active cell with uninitialized (`<= 0.0`) potentials has valid live curve values.
pub(super) fn ensure_initialized_potentials(
    config: &LogisticsSolverConfig,
    scratch: &mut LogisticsSolverScratch,
) {
    for node in &mut scratch.nodes {
        for cat in ResourceCategory::ALL {
            let ci = cat.index();
            for tier in CommodityTier::ALL {
                if !tier.is_enabled_in(config.stage) {
                    continue;
                }
                let ti = tier.index();
                let cell = &mut node.stockpiles.cells[ci][ti];
                if cell.max_cap_kt <= 0.0 {
                    continue;
                }
                let params = config.potential_params(CommodityId::new(cat, tier));
                if cell.potential_spot <= 0.0
                    && let Ok(p) = evaluate_potential_curve(
                        cell.current_kt.max(0.0), cell.max_cap_kt, cell.target_buffer_kt, params,
                    )
                {
                    cell.potential_spot = p;
                }
                if cell.potential_pipeline <= 0.0 {
                    let pipe = (cell.current_kt + cell.incoming_in_transit_kt).clamp(0.0, cell.max_cap_kt);
                    if let Ok(p) = evaluate_potential_curve(
                        pipe, cell.max_cap_kt, cell.target_buffer_kt, params,
                    ) {
                        cell.potential_pipeline = p;
                    }
                }
            }
        }
    }
}

/// Pass 2: builds positive-gradient flow candidates for Tier 1 `LocalFeeder` and Tier 2 corridors.
pub(super) fn run_pass2_desired_flows(
    config: &LogisticsSolverConfig,
    graph: &SurfaceLogisticsGraph,
    scratch: &mut LogisticsSolverScratch,
    summary: &mut LogisticsStepSummary,
) {
    generate_local_feeder_flows(config, scratch);
    generate_corridor_flows(config, graph, scratch, summary);
}

fn generate_local_feeder_flows(
    config: &LogisticsSolverConfig,
    scratch: &mut LogisticsSolverScratch,
) {
    let spec = config.mode_spec(TransportMode::LocalFeeder);
    if spec.default_capacity_kt_day <= 0.0 {
        return;
    }
    for u_slot in 0..scratch.nodes.len() {
        let u_id = scratch.nodes[u_slot].id;
        let u_sub = scratch.nodes[u_slot].substrate;
        if !matches!(u_sub, SurfaceDomain::Lithic | SurfaceDomain::Cryospheric)
            || !config.has_implicit_local_feeder.get(&u_id.body_id).copied().unwrap_or(false)
        {
            continue;
        }
        let nbr_count = scratch.nodes[u_slot].neighbors.len();
        for ni in 0..nbr_count {
            let (v_id, dist_km_f32) = scratch.nodes[u_slot].neighbors[ni];
            if v_id <= u_id {
                continue;
            }
            let Some(&v_slot) = scratch.node_index.get(&v_id) else {
                continue;
            };
            let v_sub = scratch.nodes[v_slot].substrate;
            if !matches!(v_sub, SurfaceDomain::Lithic | SurfaceDomain::Cryospheric) {
                continue;
            }
            let cryo_mult = if u_sub == SurfaceDomain::Cryospheric || v_sub == SurfaceDomain::Cryospheric {
                config.cryospheric_feeder_penalty
            } else {
                1.0
            };
            let edge_cap = spec.default_capacity_kt_day * cryo_mult;
            if edge_cap <= 0.0 {
                continue;
            }
            push_feeder_edge_candidates(
                u_slot, v_slot, edge_cap, f64::from(dist_km_f32).max(0.0), spec, config, scratch,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn push_feeder_edge_candidates(
    u_slot: usize,
    v_slot: usize,
    edge_cap: f64,
    dist_km: f64,
    spec: &crate::logistics_solver::types::ModeTransportSpec,
    config: &LogisticsSolverConfig,
    scratch: &mut LogisticsSolverScratch,
) {
    let fuel_per_kt = spec.fuel_kt_per_kt_km * dist_km;
    let edge_idx = scratch.feeder_edge_caps.len();
    let mut pushed_any = false;

    for cat in ResourceCategory::ALL {
        let ci = cat.index();
        for tier in CommodityTier::ALL {
            if !tier.is_enabled_in(config.stage) {
                continue;
            }
            let ti = tier.index();
            let p_base = config.p_base[ci][ti].max(1.0e-6);
            let u_pot = scratch.nodes[u_slot].stockpiles.cells[ci][ti].potential_spot;
            let v_pot = scratch.nodes[v_slot].stockpiles.cells[ci][ti].potential_spot;
            let (orig, dest, grad) = if v_pot > u_pot {
                (u_slot, v_slot, (v_pot - u_pot) / p_base)
            } else if u_pot > v_pot {
                (v_slot, u_slot, (u_pot - v_pot) / p_base)
            } else {
                continue;
            };
            if grad < config.min_dispatch_gradient_ratio {
                continue;
            }
            let o_cell = scratch.nodes[orig].stockpiles.cells[ci][ti];
            let d_cell = scratch.nodes[dest].stockpiles.cells[ci][ti];
            let headroom = (d_cell.max_cap_kt - d_cell.current_kt - d_cell.incoming_in_transit_kt).max(0.0);
            if o_cell.current_kt <= 0.0 || headroom <= 0.0 {
                continue;
            }
            let desired_kt = (edge_cap * grad).min(edge_cap);
            if desired_kt > 0.0 {
                pushed_any = true;
                scratch.candidates.push(FlowCandidate {
                    origin_slot: orig,
                    dest_slot: dest,
                    commodity: CommodityId::new(cat, tier),
                    mode: TransportMode::LocalFeeder,
                    corridor_idx: None,
                    feeder_edge_idx: Some(edge_idx),
                    distance_km: dist_km,
                    delay_days: 0,
                    fleet_slot: None,
                    fuel_commodity: spec.fuel_commodity,
                    fuel_per_kt,
                    desired_kt,
                });
            }
        }
    }
    if pushed_any {
        scratch.feeder_edge_caps.push(edge_cap);
    }
}

fn generate_corridor_flows(
    config: &LogisticsSolverConfig,
    graph: &SurfaceLogisticsGraph,
    scratch: &mut LogisticsSolverScratch,
    summary: &mut LogisticsStepSummary,
) {
    let order_len = scratch.corridor_order.len();
    for oi in 0..order_len {
        let c_idx = scratch.corridor_order[oi];
        let corridor = &graph.corridors[c_idx];
        if corridor.capacity_kt_day <= 0.0 || is_corridor_blocked(corridor, scratch) {
            continue;
        }
        let (Some(&orig), Some(&dest)) = (
            scratch.node_index.get(&corridor.origin),
            scratch.node_index.get(&corridor.destination),
        ) else {
            continue;
        };
        summary.active_corridors += 1;

        let spec = config.mode_spec(corridor.mode);
        let fleet_slot = select_fleet_slot(
            corridor.mode,
            corridor.origin.body_id,
            scratch.nodes[orig].sovereign_org,
            &scratch.fleets,
        );
        let fuel_per_kt = spec.fuel_kt_per_kt_km * corridor.distance_km.max(0.0);
        let use_spot = matches!(corridor.mode, TransportMode::AirCargo | TransportMode::LocalFeeder);
        let conductance = corridor.conductance_k.max(0.0);

        for cat in ResourceCategory::ALL {
            let ci = cat.index();
            for tier in CommodityTier::ALL {
                if !tier.is_enabled_in(config.stage) {
                    continue;
                }
                let ti = tier.index();
                if corridor.mode == TransportMode::Pipeline && !config.pipeline_eligible[ci][ti] {
                    continue;
                }
                let o_cell = scratch.nodes[orig].stockpiles.cells[ci][ti];
                let d_cell = scratch.nodes[dest].stockpiles.cells[ci][ti];
                let (o_pot, d_pot) = if use_spot {
                    (o_cell.potential_spot, d_cell.potential_spot)
                } else {
                    (o_cell.potential_pipeline, d_cell.potential_pipeline)
                };
                let grad = (d_pot - o_pot) / config.p_base[ci][ti].max(1.0e-6);
                if grad < config.min_dispatch_gradient_ratio {
                    continue;
                }
                let headroom = (d_cell.max_cap_kt - d_cell.current_kt - d_cell.incoming_in_transit_kt).max(0.0);
                if o_cell.current_kt <= 0.0 || headroom <= 0.0 {
                    continue;
                }
                let desired_kt = (corridor.capacity_kt_day * conductance * grad).min(corridor.capacity_kt_day);
                if desired_kt > 0.0 {
                    scratch.candidates.push(FlowCandidate {
                        origin_slot: orig,
                        dest_slot: dest,
                        commodity: CommodityId::new(cat, tier),
                        mode: corridor.mode,
                        corridor_idx: Some(c_idx),
                        feeder_edge_idx: None,
                        distance_km: corridor.distance_km.max(0.0),
                        delay_days: corridor.delay_days,
                        fleet_slot,
                        fuel_commodity: spec.fuel_commodity,
                        fuel_per_kt,
                        desired_kt,
                    });
                }
            }
        }
    }
}

fn is_corridor_blocked(corridor: &TransportCorridor, scratch: &LogisticsSolverScratch) -> bool {
    if scratch.stalled_corridors.contains(&corridor.id) {
        return true;
    }
    for &cp_id in &corridor.chokepoints_crossed {
        if let Some(&cp_idx) = scratch.chokepoint_index.get(&cp_id)
            && scratch.chokepoint_blocked[cp_idx]
        {
            return true;
        }
    }
    if corridor.mode == TransportMode::Maritime
        && let Some(blocked) = scratch.blocked_edges.get(&corridor.origin.body_id)
        && !blocked.is_empty()
        && corridor
            .path
            .windows(2)
            .any(|w| blocked.contains(&ordered_pair(w[0].node_index, w[1].node_index)))
    {
        return true;
    }
    false
}

fn select_fleet_slot(
    mode: TransportMode,
    body_id: AstroNodeId,
    origin_org: Option<OrganisationId>,
    fleets: &[FleetWork],
) -> Option<usize> {
    let kind = match mode {
        TransportMode::Maritime => ClassCFleetKind::MerchantFleetPool,
        TransportMode::AirCargo => ClassCFleetKind::AirCargoFleetPool,
        TransportMode::LocalFeeder | TransportMode::Rail | TransportMode::Pipeline => return None,
    };
    let mut best_owned: Option<(usize, f64)> = None;
    let mut best_any: Option<(usize, f64)> = None;
    for (idx, f) in fleets.iter().enumerate() {
        if f.kind != kind || f.body_id != body_id {
            continue;
        }
        if origin_org == Some(f.owner_org_id)
            && best_owned.is_none_or(|(_, cap)| f.available_kt_km_day > cap)
        {
            best_owned = Some((idx, f.available_kt_km_day));
        }
        if best_any.is_none_or(|(_, cap)| f.available_kt_km_day > cap) {
            best_any = Some((idx, f.available_kt_km_day));
        }
    }
    best_owned
        .filter(|&(_, cap)| cap > 0.0)
        .or(best_any)
        .map(|(idx, _)| idx)
}

#[inline]
pub(super) fn pipeline_loss_fraction(
    mode: TransportMode,
    distance_km: f64,
    config: &LogisticsSolverConfig,
) -> f64 {
    if mode != TransportMode::Pipeline {
        return 0.0;
    }
    let rate = config.pipeline.loss_per_1000km;
    if rate <= 0.0 || distance_km <= 0.0 {
        return 0.0;
    }
    (rate * (distance_km / 1_000.0)).clamp(0.0, 0.99)
}
