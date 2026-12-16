use bevy_ecs::prelude::{Component, World};
use glam::{DVec3, Vec3};
use smallvec::SmallVec;

use crate::clock::SimClock;
use crate::ephemeris::{KeplerianElements, evaluate_keplerian_state};
use crate::types::{AstroNodeId, BodyKind, SimError, SurfaceDomain, SurfaceNodeId};

/// Planetary-scale baseline constants for a Solar System astronomical body (`AstroNode`).
#[derive(Component, Debug, Clone)]
pub struct AstroNode {
    pub id: AstroNodeId,
    pub name: &'static str,
    pub kind: BodyKind,
    pub parent_id: Option<AstroNodeId>,
    pub radius_km: f64,
    pub mass_kg: f64,
    pub axial_tilt_rad: f64,
    pub rotation_period_sec: f64,
    pub node_count: u32,
    pub default_rgb: [u8; 3],
    pub orbit: Option<KeplerianElements>,
}

/// Live heliocentric spatial state for an `AstroNode` in J2000 Ecliptic km (`+Z` North).
#[derive(Component, Debug, Clone, Copy, Default, PartialEq)]
pub struct AstroPosition {
    pub heliocentric_km: DVec3,
    pub velocity_km_s: DVec3,
    pub spin_angle_rad: f64,
}

/// Set 1: Spatial Identity & Topology (`NodeSpatial`) for a materialized `SurfaceNode`.
#[derive(Component, Debug, Clone)]
pub struct NodeSpatial {
    pub id: SurfaceNodeId,
    pub unit_pos: Vec3,
    pub lat_deg: f32,
    pub lon_deg: f32,
    pub area_km2: f32,
    pub neighbors: SmallVec<[(SurfaceNodeId, f32); 8]>,
}

/// Set 2: Local Physical & Environmental properties (`NodeEnvironment`) for a `SurfaceNode`.
#[derive(Component, Debug, Clone, Copy)]
pub struct NodeEnvironment {
    pub substrate: SurfaceDomain,
    pub elevation_m: f32,
    pub ruggedness: f32,
    pub geo_rgb: [u8; 3],
    pub land_fraction: f32,
}

/// Builds a fresh deterministic `bevy_ecs::World` populated with `SimClock` and all `AstroNode`s.
pub fn build_simulation_world(bodies: Vec<AstroNode>) -> World {
    let mut world = World::new();
    world.insert_resource(SimClock::default());
    for body in bodies {
        world.spawn((body, AstroPosition::default()));
    }
    world
}

/// Advances `SimClock` and updates all `AstroPosition` components hierarchically
/// (stars -> planets -> moons).
///
/// Contract stub: hierarchical parent-before-child evaluation & axial spin owned by `@sim-core`.
pub fn step_ephemeris(world: &mut World, real_dt_sec: f64) -> Result<(), SimError> {
    let dt_j2000 = {
        let mut clock = world.resource_mut::<SimClock>();
        clock.advance(real_dt_sec);
        clock.seconds_since_j2000()
    };

    let mut query = world.query::<(&AstroNode, &mut AstroPosition)>();
    for (node, mut pos) in query.iter_mut(world) {
        if let Some(orbit) = &node.orbit {
            let state = evaluate_keplerian_state(orbit, dt_j2000)?;
            pos.heliocentric_km = state.position_km;
            pos.velocity_km_s = state.velocity_km_s;
        } else {
            pos.heliocentric_km = DVec3::ZERO;
            pos.velocity_km_s = DVec3::ZERO;
        }
    }

    Ok(())
}
