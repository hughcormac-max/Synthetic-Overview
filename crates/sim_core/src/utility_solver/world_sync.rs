//! ECS extraction of bodies, surface nodes, asset stacks, and fuel pools
//! for `step_hourly_utilities`.

use std::collections::HashMap;

use bevy_ecs::prelude::{Entity, World};
use glam::DVec3;

use crate::assets::{AssetStack, ClassAArchetype};
use crate::types::{AstroNodeId, SurfaceDomain};
use crate::utility::{PowerSourceKind, UtilitySolverConfig};
use crate::utility_solver::solar::{BodySolarFrame, BodySolarInput, resolve_body_solar_frames};
use crate::utility_solver::types::{NodeWork, StackWork, UtilitySolverScratch};
use crate::world::{
    AstroNode, AstroPosition, NodeEconomy, NodeEnvironment, NodeSociety, NodeSpatial,
};

pub(super) fn extract_bodies_and_solar(
    world: &mut World,
    scratch: &mut UtilitySolverScratch,
) -> (Vec<AstroNodeId>, HashMap<AstroNodeId, BodySolarFrame>) {
    let mut inputs = Vec::new();
    let mut q = world.query::<(&AstroNode, &AstroPosition)>();
    for (node, pos) in q.iter(world) {
        inputs.push(BodySolarInput {
            id: node.id,
            kind: node.kind,
            parent_id: node.parent_id,
            radius_km: node.radius_km,
            axial_tilt_rad: node.axial_tilt_rad,
            node_count: node.node_count,
            heliocentric_km: pos.heliocentric_km,
            spin_angle_rad: pos.spin_angle_rad,
        });
    }
    inputs.sort_by_key(|b| b.id);
    for b in &inputs {
        let vec = scratch.body_nodes.entry(b.id).or_default();
        if vec.capacity() < b.node_count as usize {
            vec.reserve(b.node_count as usize - vec.len());
        }
    }
    let ids: Vec<AstroNodeId> = inputs.iter().map(|b| b.id).collect();
    let frames = resolve_body_solar_frames(&inputs);
    (ids, frames)
}

pub(super) fn extract_surface_nodes(
    world: &mut World,
    config: &UtilitySolverConfig,
    solar_frames: &HashMap<AstroNodeId, BodySolarFrame>,
    scratch: &mut UtilitySolverScratch,
) {
    let default_frame = BodySolarFrame {
        sun_local_dir: DVec3::X,
        sun_lon_deg: 0.0,
        inv_r_au_sq_ecl: 1.0,
    };
    let solar_const = if config.solar_constant_w_m2.is_finite() {
        config.solar_constant_w_m2.max(0.0)
    } else {
        0.0
    };
    let mut cached_id: Option<AstroNodeId> = None;
    let mut cached_frame = default_frame;
    let mut cached_flux = solar_const;
    let mut cached_vec: Option<&mut Vec<NodeWork>> = None;

    let mut q = world.query::<(Entity, &NodeSpatial, &NodeEnvironment, &NodeSociety)>();
    for (entity, spatial, env, soc) in q.iter(world) {
        let body_id = spatial.id.body_id;
        if cached_id != Some(body_id) {
            cached_id = Some(body_id);
            cached_frame = solar_frames.get(&body_id).copied().unwrap_or(default_frame);
            cached_flux = solar_const * cached_frame.inv_r_au_sq_ecl;
            cached_vec = Some(scratch.body_nodes.entry(body_id).or_default());
        }
        let vec = cached_vec.as_deref_mut().expect("cached body vec");
        let idx = spatial.id.node_index as usize;
        if vec.len() <= idx {
            vec.resize(idx + 1, NodeWork::default());
        }

        let cos_z = spatial.unit_pos.as_dvec3().dot(cached_frame.sun_local_dir).clamp(0.0, 1.0);
        let irrad = cached_flux * cos_z * f64::from(env.local_insolation_factor).max(0.0);
        let solar_hour = (12.0 + (f64::from(spatial.lon_deg) - cached_frame.sun_lon_deg) / 15.0)
            .rem_euclid(24.0);
        let is_ocean = env.substrate == SurfaceDomain::Hydrospheric;
        let mut nw = NodeWork {
            entity: Some(entity),
            solar_irradiance: irrad,
            cos_zenith: cos_z,
            local_solar_hour: solar_hour,
            wind_cf: env.wind_capacity_factor,
            geo_pot: env.geothermal_kinetic_potential,
            hydro_pot: env.hydro_potential,
            sovereign: soc.sovereign_org_id,
            grid_id: u32::MAX,
            ..NodeWork::default()
        };
        nw.set_ocean(is_ocean);
        nw.set_coastal(is_ocean || env.land_fraction < 0.999);
        vec[idx] = nw;
    }
}

pub(super) fn extract_stacks_and_fuel(
    world: &mut World,
    config: &UtilitySolverConfig,
    scratch: &mut UtilitySolverScratch,
) {
    let mut q = world.query::<(Entity, &AssetStack)>();
    for (entity, stack) in q.iter(world) {
        let Some(preset) = config.presets.get(&stack.key.preset_id) else {
            continue;
        };
        scratch.stacks.push(StackWork {
            entity,
            id: stack.id,
            body_id: stack.key.node_id.body_id,
            node_idx: stack.key.node_id.node_index as usize,
            archetype: preset.archetype,
            owner_org_id: stack.key.owner_org_id,
            comms_layer: stack.key.comms_layer,
            count: stack.count,
            health: f64::from(stack.avg_condition_health).clamp(0.0, 1.0),
            prev_util: f64::from(stack.utilization).clamp(0.0, 1.0),
            prev_compute_fulfillment: f64::from(stack.compute_fulfillment).clamp(0.0, 1.0),
            stored_energy_gwh: stack.stored_energy_gwh.max(0.0),
            is_network_gateway: stack.is_network_gateway,
            output_rate: preset.output_rate,
            power_draw_gw: preset.power_draw_gw,
            power_priority: preset.power_priority,
            applies_diurnal_curve: preset.applies_diurnal_curve,
            local_compute_gen: preset.local_compute_gen,
            local_compute_load: preset.local_compute_load,
            exportable_compute: preset.exportable_compute,
            power_source: preset.power_source,
            ocean_adjacency_bonus: preset.ocean_adjacency_bonus,
            storage_round_trip_eta: preset.storage_round_trip_eta,
            demand_gw: 0.0,
            power_fulfillment: 1.0,
            avail_compute_gen: 0.0,
            compute_demand: 0.0,
            compute_deficit: 0.0,
            export_surplus: 0.0,
            compute_used: 0.0,
            compute_fulfillment: 1.0,
            next_util: f64::from(stack.utilization).clamp(0.0, 1.0),
        });
    }
    scratch.stacks.sort_unstable_by_key(|s| (s.body_id, s.node_idx, s.id));
    populate_wind_coastal_and_fuel(world, config, scratch);
}

fn populate_wind_coastal_and_fuel(
    world: &World,
    config: &UtilitySolverConfig,
    scratch: &mut UtilitySolverScratch,
) {
    for sw in &scratch.stacks {
        if sw.archetype != ClassAArchetype::PowerPlant {
            continue;
        }
        let Some(nodes) = scratch.body_nodes.get(&sw.body_id) else {
            continue;
        };
        let Some(node_entity) = nodes.get(sw.node_idx).and_then(|n| n.entity) else {
            continue;
        };
        if sw.power_source == Some(PowerSourceKind::Wind) && !nodes[sw.node_idx].is_coastal() {
            let has_ocean = world.get::<NodeSpatial>(node_entity).is_some_and(|sp| {
                sp.neighbors.iter().any(|(nid, _)| {
                    nid.body_id == sw.body_id
                        && nodes.get(nid.node_index as usize).is_some_and(NodeWork::is_ocean)
                })
            });
            if has_ocean {
                scratch.body_nodes.get_mut(&sw.body_id).expect("body")[sw.node_idx].set_coastal(true);
            }
        }
        if let Some(src) = sw.power_source
            && let Some(spec) = config.fuel_specs.iter().find(|f| f.source == src)
            && let Some(cid) = spec.fuel_commodity
        {
            scratch.fuel_pool.entry((sw.body_id, sw.node_idx, cid)).or_insert_with(|| {
                world
                    .get::<NodeEconomy>(node_entity)
                    .map_or(0.0, |econ| econ.stockpiles.get(cid).current_kt.max(0.0))
            });
        }
    }
}
