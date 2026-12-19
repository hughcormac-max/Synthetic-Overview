use std::collections::HashMap;
use std::f64::consts::TAU;

use bevy_ecs::prelude::{Component, Entity, World};
use glam::{DVec3, Vec3};
use smallvec::SmallVec;

use crate::clock::SimClock;
use crate::ephemeris::{KeplerianElements, OrbitalState, evaluate_keplerian_state};
use crate::governance::HouseholdCashPools;
use crate::resources::StockpileGrid;
use crate::society::CohortGrid;
use crate::types::{
    AdminStatus, AssetStackId, AstroNodeId, BodyKind, BodyTier, CultureId, OrganisationId,
    SimError, SurfaceDomain, SurfaceNodeId,
};

/// Planetary-scale baseline constants for a Solar System astronomical body (`AstroNode`).
#[derive(Component, Debug, Clone)]
pub struct AstroNode {
    pub id: AstroNodeId,
    pub name: &'static str,
    pub kind: BodyKind,
    pub tier: BodyTier,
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
    pub subsurface_shelter: f32,
    pub local_insolation_factor: f32,
    pub local_thermal_offset_k: f32,
    pub local_radiation_shielding: f32,
    pub geothermal_kinetic_potential: f32,
    pub wind_capacity_factor: f32,
    pub hydro_potential: f32,
    pub biosphere_fertility: f32,
}

/// Extractable crustal deposit reserve state for one deposit slot.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DepositState {
    pub proven_reserve_kt: f64,
    pub undiscovered_reserve_kt: f64,
    pub richness_grade: f32,
}

/// Set 3: Resources & Crustal Deposits (`NodeDeposits`) with locked 9-slot schema incl. `coal`.
#[derive(Component, Debug, Clone, Copy, PartialEq, Default)]
pub struct NodeDeposits {
    pub volatiles: [DepositState; 4],
    pub ores: [DepositState; 4],
    pub coal: DepositState,
}

/// Set 4: Strictly derived infrastructure readout aggregated from live Class A `AssetStack`s.
#[derive(Component, Debug, Clone, Copy, PartialEq, Default)]
pub struct NodeInfrastructure {
    pub habitation_capacity: u64,
    pub enclosure_tier: u8,
    pub urbanization_density: f32,
    pub power_gen_gw: f32,
    pub power_load_gw: f32,
    pub power_storage_gwh: f32,
    pub compute_cap: f32,
    pub compute_load: f32,
    pub automation_penetration: f32,
    pub ground_defense_rating: f32,
    pub orbital_defense_rating: f32,
    pub sensor_iot_coverage: f32,
}

/// Set 5: Economy, Logistics & Partitioned Stockpiles (`NodeEconomy`).
#[derive(Component, Debug, Clone, PartialEq)]
pub struct NodeEconomy {
    pub stockpiles: Box<StockpileGrid>,
    pub assets: Vec<AssetStackId>,
    pub local_logistics_throughput: f32,
    pub local_grp: f64,
    pub life_support_fulfillment: f32,
    pub consumer_fulfillment: f32,
    pub household_cash: HouseholdCashPools,
}

/// Set 6: Culture, Node-Primary `CohortGrid` & Political Jurisdiction (`NodeSociety`).
#[derive(Component, Debug, Clone, PartialEq)]
pub struct NodeSociety {
    pub sovereign_org_id: Option<OrganisationId>,
    pub admin_status: AdminStatus,
    pub primary_culture: Option<CultureId>,
    pub culture_origins: SmallVec<[(CultureId, u64); 8]>,
    pub cohort: Box<CohortGrid>,
    pub local_inequality: f32,
    pub local_cohesion: f32,
    pub local_unrest: f32,
    pub political_clout: f32,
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

struct BodyStepRecord {
    entity: Entity,
    parent_id: Option<AstroNodeId>,
    local: OrbitalState,
    spin_angle_rad: f64,
}

fn compute_spin_angle_rad(sim_time_sec: f64, rotation_period_sec: f64) -> f64 {
    if !rotation_period_sec.is_finite() || rotation_period_sec == 0.0 {
        return 0.0;
    }
    (TAU * (sim_time_sec / rotation_period_sec)).rem_euclid(TAU)
}

fn resolve_heliocentric_states(
    records: &[BodyStepRecord],
    id_to_idx: &HashMap<AstroNodeId, usize>,
) -> Result<Vec<OrbitalState>, SimError> {
    let mut resolved: Vec<Option<OrbitalState>> = vec![None; records.len()];
    let mut in_stack = vec![false; records.len()];
    let mut chain = Vec::new();

    for start in 0..records.len() {
        if resolved[start].is_some() {
            continue;
        }

        let mut cur = start;
        while resolved[cur].is_none() {
            if in_stack[cur] {
                return Err(SimError::InvalidOrbit("cyclic parent hierarchy"));
            }
            in_stack[cur] = true;
            chain.push(cur);

            match records[cur].parent_id {
                None => break,
                Some(pid) => {
                    cur = *id_to_idx.get(&pid).ok_or(SimError::InvalidBodyId(pid.0))?;
                }
            }
        }

        while let Some(idx) = chain.pop() {
            in_stack[idx] = false;
            let parent_state = match records[idx].parent_id {
                None => OrbitalState::default(),
                Some(pid) => resolved[id_to_idx[&pid]].unwrap_or_default(),
            };
            resolved[idx] = Some(OrbitalState {
                position_km: parent_state.position_km + records[idx].local.position_km,
                velocity_km_s: parent_state.velocity_km_s + records[idx].local.velocity_km_s,
            });
        }
    }

    Ok(resolved
        .into_iter()
        .map(Option::unwrap_or_default)
        .collect())
}

/// Advances `SimClock` and updates all `AstroPosition` components hierarchically
/// (stars -> planets -> moons) regardless of ECS spawn order, and updates `spin_angle_rad`.
pub fn step_ephemeris(world: &mut World, real_dt_sec: f64) -> Result<(), SimError> {
    let mut next_clock = *world.resource::<SimClock>();
    next_clock.advance(real_dt_sec);
    let dt_j2000 = next_clock.seconds_since_j2000();
    let sim_time_sec = next_clock.sim_time_sec;

    let mut records = Vec::new();
    let mut id_to_idx = HashMap::new();

    {
        let mut query = world.query::<(Entity, &AstroNode)>();
        for (entity, node) in query.iter(world) {
            let local = match &node.orbit {
                Some(orbit) => evaluate_keplerian_state(orbit, dt_j2000)?,
                None => OrbitalState::default(),
            };
            let spin_angle_rad = compute_spin_angle_rad(sim_time_sec, node.rotation_period_sec);
            let idx = records.len();
            id_to_idx.insert(node.id, idx);
            records.push(BodyStepRecord {
                entity,
                parent_id: node.parent_id,
                local,
                spin_angle_rad,
            });
        }
    }

    let heliocentric = resolve_heliocentric_states(&records, &id_to_idx)?;
    *world.resource_mut::<SimClock>() = next_clock;

    for (record, state) in records.iter().zip(heliocentric) {
        if let Some(mut pos) = world.get_mut::<AstroPosition>(record.entity) {
            pos.heliocentric_km = state.position_km;
            pos.velocity_km_s = state.velocity_km_s;
            pos.spin_angle_rad = record.spin_angle_rad;
        }
    }

    Ok(())
}
