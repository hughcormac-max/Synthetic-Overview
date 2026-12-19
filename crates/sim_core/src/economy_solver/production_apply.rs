//! Per-stack Leontief and independent-service execution on a single node's local buffers.

use crate::assets::{AssetOutput, ClassAArchetype};
use crate::types::SurfaceNodeId;

use super::EconomyStepSummary;
use super::fulfillment::{FulfillmentTracker, record_fulfillment_input};
use super::production::{
    NodeLocalBuffers, stack_base_scale, stack_env_multiplier,
};
use super::scratch::{
    DurableDelivery, EconNodeWork, EconStackWork, PresetEntry, commodity_flat_idx,
};

#[inline]
pub(super) fn is_independent_input_archetype(archetype: ClassAArchetype) -> bool {
    matches!(
        archetype,
        ClassAArchetype::EnergyStorage
            | ClassAArchetype::ComputeNode
            | ClassAArchetype::CommsHub
            | ClassAArchetype::TransportHub
            | ClassAArchetype::Warehouse
            | ClassAArchetype::Housing
            | ClassAArchetype::Hospital
            | ClassAArchetype::School
            | ClassAArchetype::CivicAdmin
            | ClassAArchetype::FinancialHub
            | ClassAArchetype::RetailHub
            | ClassAArchetype::MediaHub
            | ClassAArchetype::ResearchLab
            | ClassAArchetype::MilitaryBase
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_stacks_pass(
    stacks: &mut [EconStackWork],
    stack_start: usize,
    presets: &[PresetEntry],
    nw: &EconNodeWork,
    node_id: SurfaceNodeId,
    buf: &mut NodeLocalBuffers,
    ft: &mut FulfillmentTracker,
    emitted_build_cap: &mut f64,
    refinery_desired_res: &mut f64,
    durable_deliveries: &mut Vec<DurableDelivery>,
    summary: &mut EconomyStepSummary,
) {
    for (local_i, s) in stacks.iter_mut().enumerate() {
        let preset = &presets[usize::from(s.preset_idx)];
        if s.count == 0 {
            continue;
        }
        if !preset.enabled {
            s.next_utilization = 0.0;
            s.dirty_util = true;
            continue;
        }
        summary.active_stacks += 1;

        // PowerPlant fuel burn is strictly owned by `utility_solver`.
        if preset.archetype == ClassAArchetype::PowerPlant {
            continue;
        }

        let base = stack_base_scale(s);
        let util_scale = f64::from(s.power_fulfillment) * f64::from(s.compute_fulfillment);
        if is_independent_input_archetype(preset.archetype) {
            apply_independent_stack(s, preset, base, util_scale, buf, ft);
            continue;
        }

        apply_production_stack(
            s,
            stack_start + local_i,
            preset,
            nw,
            node_id,
            base,
            util_scale,
            buf,
            emitted_build_cap,
            refinery_desired_res,
            durable_deliveries,
            summary,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_production_stack(
    s: &mut EconStackWork,
    stack_work_idx: usize,
    preset: &PresetEntry,
    nw: &EconNodeWork,
    node_id: SurfaceNodeId,
    base: f64,
    util_scale: f64,
    buf: &mut NodeLocalBuffers,
    emitted_build_cap: &mut f64,
    refinery_desired_res: &mut f64,
    durable_deliveries: &mut Vec<DurableDelivery>,
    summary: &mut EconomyStepSummary,
) {
    let env_mult = stack_env_multiplier(preset, nw, buf);
    let run_frac = compute_leontief_run_frac(preset, env_mult, buf);

    for inp in &preset.inputs {
        let cidx = commodity_flat_idx(inp.commodity);
        let want = base * inp.rate_kt_day.max(0.0) * run_frac;
        let take = want.min(buf.avail_stock[cidx]);
        buf.avail_stock[cidx] -= take;
        buf.node_consumed[cidx] += take;
    }

    let eff_out = base * env_mult * preset.output_rate * run_frac;
    match preset.output {
        AssetOutput::Stockpile(cid) => {
            let cidx = commodity_flat_idx(cid);
            let mut add = eff_out.min(buf.rem_headroom[cidx]);
            if let Some(slot) = preset.deposit_slot {
                let s_idx = usize::from(slot);
                add = add.min(buf.rem_dep[s_idx]);
                buf.rem_dep[s_idx] -= add;
            }
            buf.rem_headroom[cidx] -= add;
            buf.node_produced[cidx] += add;
            if preset.is_refinery_707 && eff_out > 0.0 {
                *refinery_desired_res += 0.15 * eff_out;
            }
        }
        AssetOutput::BuildCapacity => {
            *emitted_build_cap += eff_out;
        }
        AssetOutput::DurableCapacity(kind) if eff_out > 0.0 => {
            summary.total_durable_cap_emitted += eff_out;
            durable_deliveries.push(DurableDelivery {
                kind,
                owner_org_id: s.owner_org_id,
                node_id,
                source_stack_work_idx: stack_work_idx,
                amount: eff_out,
            });
        }
        _ => {}
    }

    s.next_utilization = (util_scale * run_frac).clamp(0.0, 1.0) as f32;
    s.dirty_util = true;
}

fn compute_leontief_run_frac(
    preset: &PresetEntry,
    env_mult: f64,
    buf: &NodeLocalBuffers,
) -> f64 {
    if env_mult <= 0.0 {
        return 0.0;
    }
    let mut f = 1.0_f64;
    for inp in &preset.inputs {
        if inp.rate_kt_day > 0.0 {
            f = f.min(buf.in_ratio[commodity_flat_idx(inp.commodity)]);
        }
    }
    if let AssetOutput::Stockpile(cid) = preset.output {
        f = f.min(buf.out_ratio[commodity_flat_idx(cid)]);
        if let Some(slot) = preset.deposit_slot {
            f = f.min(buf.dep_ratio[usize::from(slot)]);
        }
    }
    f.clamp(0.0, 1.0)
}

fn apply_independent_stack(
    s: &mut EconStackWork,
    preset: &PresetEntry,
    base: f64,
    util_scale: f64,
    buf: &mut NodeLocalBuffers,
    ft: &mut FulfillmentTracker,
) {
    let nom_units = f64::from(s.count);
    let mut ratio_sum = 0.0_f64;
    let mut ratio_cnt = 0u32;

    match preset.archetype {
        ClassAArchetype::Housing => {
            ft.has_housing = true;
            ft.housing_power_sum += nom_units * f64::from(s.power_fulfillment);
            ft.housing_power_w += nom_units;
        }
        ClassAArchetype::Hospital => {
            ft.has_hospital = true;
            ft.hospital_power_sum += nom_units * f64::from(s.power_fulfillment);
            ft.hospital_power_w += nom_units;
        }
        ClassAArchetype::RetailHub => ft.has_retail = true,
        ClassAArchetype::School => ft.has_school = true,
        _ => {}
    }

    for inp in &preset.inputs {
        let rate = inp.rate_kt_day.max(0.0);
        if rate <= 0.0 {
            continue;
        }
        let cidx = commodity_flat_idx(inp.commodity);
        let want = base * rate * buf.in_ratio[cidx];
        let take = want.min(buf.avail_stock[cidx]);
        buf.avail_stock[cidx] -= take;
        buf.node_consumed[cidx] += take;

        let nom = nom_units * rate;
        ratio_sum += (take / nom).clamp(0.0, 1.0);
        ratio_cnt += 1;

        record_fulfillment_input(preset.archetype, cidx, inp.commodity.category, nom, take, ft);
    }

    if !matches!(
        preset.archetype,
        ClassAArchetype::ComputeNode | ClassAArchetype::EnergyStorage
    ) {
        let input_f = if ratio_cnt > 0 {
            ratio_sum / f64::from(ratio_cnt)
        } else {
            util_scale
        };
        s.next_utilization = input_f.clamp(0.0, 1.0) as f32;
        s.dirty_util = true;
    }
}
