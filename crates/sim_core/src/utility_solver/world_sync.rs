//! Single-pass sequential ECS extraction of bodies, surface nodes, selective fuel
//! stockpiles, and cached coastal masks for `step_hourly_utilities`.

use std::collections::HashMap;

use bevy_ecs::prelude::World;
use glam::DVec3;

use crate::resources::CommodityId;
use crate::types::{AstroNodeId, OrganisationId, SurfaceDomain};
use crate::utility::UtilitySolverConfig;
use crate::utility_solver::scratch::UtilitySolverScratch;
use crate::utility_solver::solar::{BodySolarFrame, BodySolarInput, resolve_body_solar_frames};
use crate::utility_solver::types::{NodeFuel, NodeWork};
use crate::utility_solver::world_sync_stacks::OVERFLOW_FUEL_BIT;
use crate::world::{
    AstroNode, AstroPosition, NodeEconomy, NodeEnvironment, NodeSociety, NodeSpatial,
};

const DEFAULT_SOLAR_FRAME: BodySolarFrame = BodySolarFrame {
    sun_local_dir: DVec3::X,
    sun_lon_deg: 0.0,
    inv_r_au_sq_ecl: 1.0,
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
        let cap = b.node_count as usize;
        let vec = scratch.body_nodes.entry(b.id).or_default();
        if vec.capacity() < cap {
            vec.reserve(cap - vec.len());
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
    let solar_const = if config.solar_constant_w_m2.is_finite() {
        config.solar_constant_w_m2.max(0.0)
    } else {
        0.0
    };
    if config.public_web_firewalls.is_empty() {
        extract_nodes_no_society(world, config, solar_const, solar_frames, scratch);
    } else {
        extract_nodes_with_society(world, config, solar_const, solar_frames, scratch);
    }
    sync_coastal_cache(world, scratch);
}

fn extract_nodes_no_society(
    world: &mut World,
    config: &UtilitySolverConfig,
    solar_const: f64,
    solar_frames: &HashMap<AstroNodeId, BodySolarFrame>,
    scratch: &mut UtilitySolverScratch,
) {
    let fuel_count = scratch.fuel_map.count;
    let fuel_cids = scratch.fuel_map.commodities;
    let mut cached_id: Option<AstroNodeId> = None;
    let mut cached_frame = DEFAULT_SOLAR_FRAME;
    let mut cached_flux = solar_const;
    let mut cached_vec: Option<&mut Vec<NodeWork>> = None;
    let mut cached_fuel: Option<&mut Vec<NodeFuel>> = None;
    let mut cached_mask: Option<&[u8]> = None;
    let mut cached_coastal: Option<&[u8]> = None;

    let mut q = world.query::<(&NodeSpatial, &NodeEnvironment, Option<&NodeEconomy>)>();
    for (spatial, env, econ) in q.iter(world) {
        let body_id = spatial.id.body_id;
        if cached_id != Some(body_id) {
            cached_id = Some(body_id);
            cached_frame = solar_frames.get(&body_id).copied().unwrap_or(DEFAULT_SOLAR_FRAME);
            cached_flux = solar_const * cached_frame.inv_r_au_sq_ecl;
            cached_vec = Some(scratch.body_nodes.entry(body_id).or_default());
            cached_fuel = Some(scratch.body_fuel.entry(body_id).or_default());
            cached_mask = scratch.node_fuel_mask.get(&body_id).map(Vec::as_slice);
            cached_coastal = scratch.coastal_cache.get(&body_id).map(Vec::as_slice);
        }
        let vec = cached_vec.as_deref_mut().expect("cached body vec");
        let idx = spatial.id.node_index as usize;
        if vec.len() <= idx {
            vec.resize(idx + 1, NodeWork::default());
        }
        let mask = cached_mask.and_then(|m| m.get(idx).copied()).unwrap_or(0);
        if mask != 0 {
            let fuel_vec = cached_fuel.as_deref_mut().expect("cached body fuel");
            load_node_fuel(
                body_id, idx, mask, fuel_count, fuel_cids, config, econ, fuel_vec,
                &mut scratch.fuel_pool_overflow,
            );
        }
        let cached_c = cached_coastal.and_then(|m| m.get(idx).copied()).unwrap_or(0) != 0;
        vec[idx] = build_node_work(spatial, env, None, cached_frame, cached_flux, cached_c);
    }
}

fn extract_nodes_with_society(
    world: &mut World,
    config: &UtilitySolverConfig,
    solar_const: f64,
    solar_frames: &HashMap<AstroNodeId, BodySolarFrame>,
    scratch: &mut UtilitySolverScratch,
) {
    let fuel_count = scratch.fuel_map.count;
    let fuel_cids = scratch.fuel_map.commodities;
    let mut cached_id: Option<AstroNodeId> = None;
    let mut cached_frame = DEFAULT_SOLAR_FRAME;
    let mut cached_flux = solar_const;
    let mut cached_vec: Option<&mut Vec<NodeWork>> = None;
    let mut cached_fuel: Option<&mut Vec<NodeFuel>> = None;
    let mut cached_mask: Option<&[u8]> = None;
    let mut cached_coastal: Option<&[u8]> = None;

    let mut q =
        world.query::<(&NodeSpatial, &NodeEnvironment, &NodeSociety, Option<&NodeEconomy>)>();
    for (spatial, env, soc, econ) in q.iter(world) {
        let body_id = spatial.id.body_id;
        if cached_id != Some(body_id) {
            cached_id = Some(body_id);
            cached_frame = solar_frames.get(&body_id).copied().unwrap_or(DEFAULT_SOLAR_FRAME);
            cached_flux = solar_const * cached_frame.inv_r_au_sq_ecl;
            cached_vec = Some(scratch.body_nodes.entry(body_id).or_default());
            cached_fuel = Some(scratch.body_fuel.entry(body_id).or_default());
            cached_mask = scratch.node_fuel_mask.get(&body_id).map(Vec::as_slice);
            cached_coastal = scratch.coastal_cache.get(&body_id).map(Vec::as_slice);
        }
        let vec = cached_vec.as_deref_mut().expect("cached body vec");
        let idx = spatial.id.node_index as usize;
        if vec.len() <= idx {
            vec.resize(idx + 1, NodeWork::default());
        }
        let mask = cached_mask.and_then(|m| m.get(idx).copied()).unwrap_or(0);
        if mask != 0 {
            let fuel_vec = cached_fuel.as_deref_mut().expect("cached body fuel");
            load_node_fuel(
                body_id, idx, mask, fuel_count, fuel_cids, config, econ, fuel_vec,
                &mut scratch.fuel_pool_overflow,
            );
        }
        let cached_c = cached_coastal.and_then(|m| m.get(idx).copied()).unwrap_or(0) != 0;
        vec[idx] =
            build_node_work(spatial, env, soc.sovereign_org_id, cached_frame, cached_flux, cached_c);
    }
}

#[inline]
fn build_node_work(
    spatial: &NodeSpatial,
    env: &NodeEnvironment,
    sovereign: Option<OrganisationId>,
    frame: BodySolarFrame,
    flux: f64,
    cached_coastal: bool,
) -> NodeWork {
    let cos_z = spatial.unit_pos.as_dvec3().dot(frame.sun_local_dir).clamp(0.0, 1.0);
    let irrad = flux * cos_z * f64::from(env.local_insolation_factor).max(0.0);
    let solar_hour = fast_local_solar_hour(spatial.lon_deg, frame.sun_lon_deg);
    let is_ocean = env.substrate == SurfaceDomain::Hydrospheric;
    let mut nw = NodeWork {
        solar_irradiance: irrad,
        cos_zenith: cos_z,
        local_solar_hour: solar_hour,
        wind_cf: env.wind_capacity_factor,
        geo_pot: env.geothermal_kinetic_potential,
        hydro_pot: env.hydro_potential,
        sovereign,
        grid_id: u32::MAX,
        ..NodeWork::default()
    };
    nw.set_ocean(is_ocean);
    nw.set_coastal(is_ocean || env.land_fraction < 0.999 || cached_coastal);
    nw
}

#[inline]
fn fast_local_solar_hour(lon_deg: f32, sun_lon_deg: f64) -> f64 {
    let raw = 12.0 + (f64::from(lon_deg) - sun_lon_deg) / 15.0;
    if raw > 0.0 && raw < 24.0 {
        raw
    } else if (24.0..48.0).contains(&raw) {
        raw - 24.0
    } else if raw > -24.0 && raw < 0.0 {
        raw + 24.0
    } else {
        raw.rem_euclid(24.0)
    }
}

#[allow(clippy::too_many_arguments)]
fn load_node_fuel(
    body_id: AstroNodeId,
    idx: usize,
    mask: u8,
    fuel_count: usize,
    fuel_cids: [Option<CommodityId>; 4],
    config: &UtilitySolverConfig,
    econ: Option<&NodeEconomy>,
    fuel_vec: &mut Vec<NodeFuel>,
    overflow: &mut HashMap<(AstroNodeId, usize, CommodityId), f64>,
) {
    if fuel_vec.len() <= idx {
        fuel_vec.resize(idx + 1, NodeFuel::default());
    }
    let mut nf = NodeFuel::default();
    if let Some(econ) = econ {
        for (slot, cid_opt) in fuel_cids.iter().enumerate().take(fuel_count) {
            if (mask & (1u8 << slot)) != 0
                && let Some(cid) = *cid_opt
            {
                nf.fuel_kt[slot] = econ.stockpiles.get(cid).current_kt.max(0.0);
            }
        }
        if (mask & OVERFLOW_FUEL_BIT) != 0 {
            for spec in &config.fuel_specs {
                if let Some(cid) = spec.fuel_commodity
                    && !fuel_cids[..fuel_count].contains(&Some(cid))
                {
                    overflow
                        .entry((body_id, idx, cid))
                        .or_insert_with(|| econ.stockpiles.get(cid).current_kt.max(0.0));
                }
            }
        }
    }
    fuel_vec[idx] = nf;
}

fn sync_coastal_cache(world: &mut World, scratch: &mut UtilitySolverScratch) {
    let mut any_stale = false;
    for (&body_id, nodes) in &scratch.body_nodes {
        let len_matches = scratch.coastal_cache.get(&body_id).is_some_and(|m| m.len() == nodes.len());
        if !len_matches {
            any_stale = true;
            let mask = scratch.coastal_cache.entry(body_id).or_default();
            mask.clear();
            mask.extend(nodes.iter().map(|n| u8::from(n.is_coastal())));
        }
    }
    if !any_stale {
        return;
    }
    let mut q = world.query::<&NodeSpatial>();
    for spatial in q.iter(world) {
        let body_id = spatial.id.body_id;
        let idx = spatial.id.node_index as usize;
        let Some(nodes) = scratch.body_nodes.get(&body_id) else { continue };
        let Some(mask) = scratch.coastal_cache.get_mut(&body_id) else { continue };
        if idx >= mask.len() || mask[idx] != 0 {
            continue;
        }
        let has_ocean = spatial.neighbors.iter().any(|(nid, _)| {
            nid.body_id == body_id
                && nodes.get(nid.node_index as usize).is_some_and(NodeWork::is_ocean)
        });
        if has_ocean {
            mask[idx] = 1;
            scratch.body_nodes.get_mut(&body_id).expect("body")[idx].set_coastal(true);
        }
    }
}
