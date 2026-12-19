//! Zero double-truth derivation of `NodeInfrastructure` strictly from live Class A `AssetStack`s,
//! preserving live `utility_solver` power/compute telemetry when present.

use std::collections::HashMap;

use bevy_ecs::prelude::World;

use crate::assets::{AssetStack, ClassAArchetype};
use crate::types::AstroNodeId;
use crate::utility::{NodeUtilitySnapshot, UtilitySolverConfig, UtilityStepTelemetry};
use crate::world::{NodeInfrastructure, NodeSpatial};

use super::EconomySolverConfig;
use super::scratch::preset_is_enabled_in_stage;

#[derive(Debug, Default, Clone, Copy)]
pub(super) struct NodeInfraAccum {
    housing_count: u32,
    habitation_cap: f64,
    total_eff: f64,
    has_civic_admin: bool,
    has_hospital: bool,
    has_comms_or_compute: bool,
    comms_rate_sum: f64,
    compute_eff: f64,
    media_eff: f64,
    research_eff: f64,
    comms_eff: f64,
    military_eff: f64,
    ground_defense: f64,
    stored_energy_sum: f64,
    storage_cap_fallback: f64,
    power_gen_fallback: f64,
    power_load_fallback: f64,
    compute_cap_fallback: f64,
    compute_load_fallback: f64,
}

/// Strictly derives `NodeInfrastructure` on every node from live Class A `AssetStack`s.
///
/// Preserves live `power_gen_gw`, `power_load_gw`, `compute_cap`, and `compute_load` from
/// `UtilityStepTelemetry` when present; otherwise derives deterministic fallbacks from stacks.
pub(super) fn recompute_all_node_infrastructure(
    world: &mut World,
    config: &EconomySolverConfig,
) {
    let mut scratch_accum = HashMap::new();
    recompute_node_infrastructure_with_scratch(world, config, &mut scratch_accum);
}

/// Zero-clone, zero-churn variant reusing `by_body` scratch storage inside `step_daily_economy`.
pub(super) fn recompute_node_infrastructure_with_scratch(
    world: &mut World,
    config: &EconomySolverConfig,
    by_body: &mut HashMap<AstroNodeId, Vec<NodeInfraAccum>>,
) {
    let util_cfg = world.remove_resource::<UtilitySolverConfig>();
    let util_telem = world.remove_resource::<UtilityStepTelemetry>();
    let has_util_telem = util_telem.is_some();

    for vec in by_body.values_mut() {
        vec.fill(NodeInfraAccum::default());
    }
    accumulate_live_stacks(world, config, util_cfg.as_ref(), by_body);

    let mut q = world.query::<(&NodeSpatial, &mut NodeInfrastructure)>();
    for (spatial, mut infra) in q.iter_mut(world) {
        let bid = spatial.id.body_id;
        let idx = spatial.id.node_index as usize;
        let acc = by_body
            .get(&bid)
            .and_then(|v| v.get(idx))
            .copied()
            .unwrap_or_default();
        let snap = util_telem
            .as_ref()
            .and_then(|t| t.body_nodes.get(&bid))
            .and_then(|v| v.get(idx))
            .copied();

        *infra = finalize_node_infrastructure(acc, spatial.area_km2, snap, has_util_telem);
    }

    if let Some(cfg) = util_cfg {
        world.insert_resource(cfg);
    }
    if let Some(telem) = util_telem {
        world.insert_resource(telem);
    }
}

fn accumulate_live_stacks(
    world: &mut World,
    config: &EconomySolverConfig,
    util_cfg: Option<&UtilitySolverConfig>,
    by_body: &mut HashMap<AstroNodeId, Vec<NodeInfraAccum>>,
) {
    let mut q = world.query::<&AssetStack>();
    for stack in q.iter(world) {
        if stack.count == 0 {
            continue;
        }
        let econ_spec = config.presets.get(&stack.key.preset_id);
        if let Some(spec) = econ_spec
            && !preset_is_enabled_in_stage(spec, config.stage)
        {
            continue;
        }
        let bid = stack.key.node_id.body_id;
        let idx = stack.key.node_id.node_index as usize;
        let vec = by_body.entry(bid).or_default();
        if vec.len() <= idx {
            vec.resize(idx + 1, NodeInfraAccum::default());
        }
        let acc = &mut vec[idx];
        let eff = f64::from(stack.count) * f64::from(stack.avg_condition_health).clamp(0.0, 1.0);
        let rate = econ_spec.map_or(1.0, |s| s.output_rate.max(0.0));
        acc.total_eff += eff;
        accumulate_archetype_fields(acc, stack, eff, rate, econ_spec.is_some());
        accumulate_utility_fallbacks(acc, stack, eff, rate, util_cfg);
    }
}

fn accumulate_archetype_fields(
    acc: &mut NodeInfraAccum,
    stack: &AssetStack,
    eff: f64,
    rate: f64,
    has_spec: bool,
) {
    match stack.key.archetype {
        ClassAArchetype::Housing => {
            let cap_per_unit = if has_spec && rate > 0.0 { rate } else { 250_000.0 };
            acc.housing_count = acc.housing_count.saturating_add(stack.count);
            acc.habitation_cap += eff * cap_per_unit;
        }
        ClassAArchetype::CivicAdmin => {
            acc.has_civic_admin = true;
        }
        ClassAArchetype::Hospital => {
            acc.has_hospital = true;
        }
        ClassAArchetype::CommsHub => {
            acc.has_comms_or_compute = true;
            acc.comms_eff += eff;
            acc.comms_rate_sum += eff * rate.max(1.0);
        }
        ClassAArchetype::ComputeNode => {
            acc.has_comms_or_compute = true;
            acc.compute_eff += eff;
        }
        ClassAArchetype::MediaHub => {
            acc.media_eff += eff;
        }
        ClassAArchetype::ResearchLab => {
            acc.research_eff += eff;
        }
        ClassAArchetype::MilitaryBase => {
            acc.military_eff += eff;
            acc.ground_defense += eff * rate.max(1.0) + 0.05 * stack.equipment_stock.max(0.0);
        }
        ClassAArchetype::EnergyStorage => {
            acc.stored_energy_sum += stack.stored_energy_gwh.max(0.0);
            acc.storage_cap_fallback += eff * rate;
        }
        _ => {}
    }
}

fn accumulate_utility_fallbacks(
    acc: &mut NodeInfraAccum,
    stack: &AssetStack,
    eff: f64,
    rate: f64,
    util_cfg: Option<&UtilitySolverConfig>,
) {
    if let Some(u_spec) = util_cfg.and_then(|c| c.presets.get(&stack.key.preset_id)) {
        acc.power_load_fallback += eff * u_spec.power_draw_gw.max(0.0);
        acc.compute_cap_fallback += eff * u_spec.local_compute_gen.max(0.0);
        acc.compute_load_fallback += eff * u_spec.local_compute_load.max(0.0);
        if u_spec.archetype == ClassAArchetype::PowerPlant {
            acc.power_gen_fallback += eff * u_spec.output_rate.max(0.0);
        }
        return;
    }
    match stack.key.archetype {
        ClassAArchetype::PowerPlant => acc.power_gen_fallback += eff * rate,
        ClassAArchetype::ComputeNode => acc.compute_cap_fallback += eff * rate,
        _ => {}
    }
}

fn finalize_node_infrastructure(
    acc: NodeInfraAccum,
    area_km2: f32,
    snap: Option<NodeUtilitySnapshot>,
    has_util_telem: bool,
) -> NodeInfrastructure {
    let habitation_capacity = acc.habitation_cap.max(0.0).round() as u64;
    let enclosure_tier = compute_enclosure_tier(&acc);
    let urbanization_density = if habitation_capacity > 0 {
        let pop_per_km2 = (habitation_capacity as f64) / f64::from(area_km2.max(1.0));
        (1.0 - (-pop_per_km2 / 500.0).exp()).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let ground_defense_rating = acc.ground_defense.max(0.0) as f32;
    let orbital_defense_rating = if acc.military_eff > 0.0 && acc.has_comms_or_compute {
        (0.15 * acc.ground_defense).max(0.0) as f32
    } else {
        0.0
    };
    let iot_raw = acc.comms_rate_sum * 0.25 + acc.compute_eff * 0.10 + acc.media_eff * 0.10;
    let sensor_iot_coverage = if iot_raw > 0.0 {
        (1.0 - (-iot_raw).exp()).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let automation_penetration = if acc.total_eff > 0.0 {
        let sig = acc.compute_eff * 0.5 + acc.research_eff * 0.25 + acc.comms_eff * 0.1;
        (sig / (sig + acc.total_eff * 0.5 + 1.0)).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let power_storage_gwh = if has_util_telem || acc.stored_energy_sum > 0.0 {
        acc.stored_energy_sum as f32
    } else {
        acc.storage_cap_fallback as f32
    };
    let (power_gen_gw, power_load_gw, compute_cap, compute_load) = if let Some(s) = snap {
        (s.power_gen_gw, s.power_load_gw, s.compute_gen, s.compute_load)
    } else {
        (
            acc.power_gen_fallback as f32,
            acc.power_load_fallback as f32,
            acc.compute_cap_fallback as f32,
            acc.compute_load_fallback as f32,
        )
    };

    NodeInfrastructure {
        habitation_capacity,
        enclosure_tier,
        urbanization_density,
        power_gen_gw,
        power_load_gw,
        power_storage_gwh,
        compute_cap,
        compute_load,
        automation_penetration,
        ground_defense_rating,
        orbital_defense_rating,
        sensor_iot_coverage,
    }
}

fn compute_enclosure_tier(acc: &NodeInfraAccum) -> u8 {
    if acc.housing_count == 0 {
        0
    } else if acc.housing_count >= 20 && acc.has_civic_admin && acc.compute_eff > 0.0 {
        3
    } else if acc.housing_count >= 5 && (acc.has_civic_admin || acc.has_hospital) {
        2
    } else {
        1
    }
}
