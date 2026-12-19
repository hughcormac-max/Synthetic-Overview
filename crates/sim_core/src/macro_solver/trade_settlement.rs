//! Step 3 of `step_daily_macro`: read-only financial settlement of active
//! `SurfaceLogisticsGraph` corridor dispatches (`Q * P_B` buyer, `Q * P_A` seller,
//! `Q * P_A * tau_ij` border sovereign tariff, and `Q * freight` to matching
//! `ScalarFleetPool.equity_shares` owners).

use crate::assets::ClassCFleetKind;
use crate::logistics::{CargoBatch, SurfaceLogisticsGraph, TransportCorridor, TransportMode};
use crate::logistics_solver::LogisticsSolverConfig;
use crate::resources::CommodityId;
use crate::types::{ActorId, OrganisationId, SurfaceNodeId};

use super::scratch::{MacroSolverScratch, cell_flat_idx};
use super::{MacroSolverConfig, MacroStepSummary};

/// Settles all corridor dispatches originating on `day` without mutating physical cargo.
pub(super) fn run_trade_settlement_step(
    day: u64,
    config: &MacroSolverConfig,
    logistics_cfg: Option<&LogisticsSolverConfig>,
    graph: Option<&SurfaceLogisticsGraph>,
    scratch: &mut MacroSolverScratch,
    summary: &mut MacroStepSummary,
) {
    let Some(graph) = graph else {
        return;
    };
    let order_len = scratch.corridor_order.len();
    for oi in 0..order_len {
        let c_idx = scratch.corridor_order[oi];
        let corridor = &graph.corridors[c_idx];
        if corridor.in_transit.is_empty() {
            continue;
        }
        let target_arrival = day.saturating_add(u64::from(corridor.delay_days));
        for &(arrival_day, batch) in &corridor.in_transit {
            if arrival_day == target_arrival && batch.mass_kt.is_finite() && batch.mass_kt > 0.0 {
                settle_dispatched_batch(corridor, batch, config, logistics_cfg, scratch, summary);
            }
        }
    }
}

fn settle_dispatched_batch(
    corridor: &TransportCorridor,
    batch: CargoBatch,
    config: &MacroSolverConfig,
    logistics_cfg: Option<&LogisticsSolverConfig>,
    scratch: &mut MacroSolverScratch,
    summary: &mut MacroStepSummary,
) {
    let q = batch.mass_kt;
    let p_a = node_spot_price(corridor.origin, batch.commodity, config, scratch);
    let p_b = node_spot_price(corridor.destination, batch.commodity, config, scratch);
    let origin_sov = node_sovereign(corridor.origin, scratch);
    let dest_sov = node_sovereign(corridor.destination, scratch);
    let seller_id = resolve_seller_org(batch.owner_org, origin_sov, scratch);
    let buyer_id = dest_sov.or(seller_id);

    apply_buyer_seller_legs(buyer_id, seller_id, q * p_b, q * p_a, scratch);
    summary.total_trade_value += q * p_b;

    let tau_ij = config.base_tariff_rate.clamp(0.0, 1.0);
    summary.total_tariffs_collected +=
        settle_border_tariff(corridor, q, p_a, origin_sov, dest_sov, tau_ij, scratch);

    let freight = q * freight_rate_per_kt_km(corridor.mode, logistics_cfg) * corridor.distance_km.max(0.0);
    settle_freight(corridor, batch, freight, seller_id, origin_sov, scratch);
    summary.total_freight_paid += freight;
}

fn apply_buyer_seller_legs(
    buyer_id: Option<OrganisationId>,
    seller_id: Option<OrganisationId>,
    buyer_pay: f64,
    seller_rev: f64,
    scratch: &mut MacroSolverScratch,
) {
    if let Some(bid) = buyer_id
        && let Some(&slot) = scratch.org_index.get(&bid)
    {
        scratch.orgs[slot].ledger.cash_balance -= buyer_pay;
        scratch.orgs[slot].telemetry.costs += buyer_pay;
    }
    if let Some(sid) = seller_id
        && let Some(&slot) = scratch.org_index.get(&sid)
    {
        scratch.orgs[slot].ledger.cash_balance += seller_rev;
        scratch.orgs[slot].telemetry.revenue += seller_rev;
    }
}

fn settle_border_tariff(
    corridor: &TransportCorridor,
    q: f64,
    p_a: f64,
    origin_sov: Option<OrganisationId>,
    dest_sov: Option<OrganisationId>,
    tau_ij: f64,
    scratch: &mut MacroSolverScratch,
) -> f64 {
    if tau_ij <= 0.0 {
        return 0.0;
    }
    let border_org = if origin_sov == dest_sov {
        find_foreign_transit_org(corridor, origin_sov)
    } else {
        dest_sov.or_else(|| find_foreign_transit_org(corridor, origin_sov))
    };
    let Some(border_id) = border_org else {
        return 0.0;
    };
    let Some(&slot) = scratch.org_index.get(&border_id) else {
        return 0.0;
    };
    let tariff = q * p_a * tau_ij;
    scratch.orgs[slot].ledger.cash_balance += tariff;
    scratch.orgs[slot].taxes_collected += tariff;
    tariff
}

fn find_foreign_transit_org(
    corridor: &TransportCorridor,
    origin_sov: Option<OrganisationId>,
) -> Option<OrganisationId> {
    corridor
        .transit_orgs
        .iter()
        .copied()
        .find(|&oid| Some(oid) != origin_sov)
}

fn settle_freight(
    corridor: &TransportCorridor,
    batch: CargoBatch,
    freight: f64,
    seller_id: Option<OrganisationId>,
    origin_sov: Option<OrganisationId>,
    scratch: &mut MacroSolverScratch,
) {
    if freight <= 0.0 {
        return;
    }
    if let Some(fleet_slot) = resolve_fleet_slot(corridor, batch, seller_id, scratch) {
        let shares = scratch.fleets[fleet_slot].equity_shares.clone();
        let owner_id = scratch.fleets[fleet_slot].owner_org_id;
        credit_pro_rata_freight(&shares, owner_id, freight, scratch);
        return;
    }
    if let Some(fallback_id) = seller_id.or(origin_sov)
        && let Some(&slot) = scratch.org_index.get(&fallback_id)
    {
        scratch.orgs[slot].ledger.cash_balance += freight;
        scratch.orgs[slot].telemetry.revenue += freight;
    }
}

fn resolve_fleet_slot(
    corridor: &TransportCorridor,
    batch: CargoBatch,
    seller_id: Option<OrganisationId>,
    scratch: &MacroSolverScratch,
) -> Option<usize> {
    if let Some(fp_id) = batch.fleet_pool_id
        && let Some(&slot) = scratch.fleet_index.get(&fp_id)
    {
        return Some(slot);
    }
    let kind = match corridor.mode {
        TransportMode::Maritime => ClassCFleetKind::MerchantFleetPool,
        TransportMode::AirCargo => ClassCFleetKind::AirCargoFleetPool,
        TransportMode::LocalFeeder | TransportMode::Rail | TransportMode::Pipeline => return None,
    };
    let body_id = corridor.origin.body_id;
    let owned = scratch
        .fleets
        .iter()
        .position(|f| f.kind == kind && f.body_id == body_id && Some(f.owner_org_id) == seller_id);
    owned.or_else(|| {
        scratch
            .fleets
            .iter()
            .position(|f| f.kind == kind && f.body_id == body_id)
    })
}

fn credit_pro_rata_freight(
    shares: &[(ActorId, f64)],
    fallback_org: OrganisationId,
    freight: f64,
    scratch: &mut MacroSolverScratch,
) {
    let share_sum: f64 = shares
        .iter()
        .filter(|(_, w)| w.is_finite() && *w > 0.0)
        .map(|(_, w)| *w)
        .sum();
    if share_sum <= 0.0 {
        if let Some(&slot) = scratch.org_index.get(&fallback_org) {
            scratch.orgs[slot].ledger.cash_balance += freight;
            scratch.orgs[slot].telemetry.revenue += freight;
        }
        return;
    }
    for &(actor, weight) in shares {
        if !weight.is_finite() || weight <= 0.0 {
            continue;
        }
        let share_pay = freight * (weight / share_sum);
        match actor {
            ActorId::Organisation(oid) => {
                if let Some(&slot) = scratch.org_index.get(&oid) {
                    scratch.orgs[slot].ledger.cash_balance += share_pay;
                    scratch.orgs[slot].telemetry.revenue += share_pay;
                }
            }
            ActorId::Agent(aid) => {
                if let Some(&slot) = scratch.agent_index.get(&aid) {
                    scratch.agents[slot].ledger.cash_balance += share_pay;
                    scratch.agents[slot].dirty = true;
                }
            }
        }
    }
}

fn resolve_seller_org(
    batch_owner: OrganisationId,
    origin_sov: Option<OrganisationId>,
    scratch: &MacroSolverScratch,
) -> Option<OrganisationId> {
    if scratch.org_index.contains_key(&batch_owner) {
        Some(batch_owner)
    } else {
        origin_sov
    }
}

fn node_sovereign(node_id: SurfaceNodeId, scratch: &MacroSolverScratch) -> Option<OrganisationId> {
    scratch
        .node_index
        .get(&node_id)
        .and_then(|&slot| scratch.nodes[slot].sovereign_org_id)
}

fn node_spot_price(
    node_id: SurfaceNodeId,
    cid: CommodityId,
    config: &MacroSolverConfig,
    scratch: &MacroSolverScratch,
) -> f64 {
    if let Some(&slot) = scratch.node_index.get(&node_id) {
        return scratch.nodes[slot].spot_prices[cell_flat_idx(cid)];
    }
    config.p_base[cid.category.index()][cid.tier.index()].max(1.0e-6)
}

fn freight_rate_per_kt_km(mode: TransportMode, logistics_cfg: Option<&LogisticsSolverConfig>) -> f64 {
    if let Some(cfg) = logistics_cfg {
        return cfg.mode_spec(mode).freight_credits_per_kt_km.max(0.0);
    }
    match mode {
        TransportMode::LocalFeeder => 0.06,
        TransportMode::Rail => 0.04,
        TransportMode::Pipeline => 0.015,
        TransportMode::Maritime => 0.025,
        TransportMode::AirCargo => 0.45,
    }
}
