//! Fast deterministic `320`-node synthetic Micro-Earth fixture for millisecond soak testing.

mod hydrate;
mod hydrate_entities;
mod hydrate_logistics;
mod hydrate_utilities;
mod topology;

use bevy_ecs::prelude::World;
use glam::DVec3;
use sim_core::{ChokepointInstance, OrganisationId, TrialStage};

use crate::balance::BalanceCatalog;
use crate::chokepoints::resolve_chokepoints;
use crate::earth_seed::{DataError, EarthSeed};
use crate::world_seed::{CountrySeedTable, EarthWorldSeed};

pub use self::hydrate::hydrate_micro_earth_world;
pub use self::topology::{
    MICRO_EARTH_BODY_ID, MICRO_EARTH_NODE_COUNT, MICRO_EARTH_TOTAL_POP,
};

/// Complete synthetic Micro-Earth fixture ready for ECS hydration.
#[derive(Debug, Clone)]
pub struct MicroEarthFixture {
    pub stage: TrialStage,
    pub lattice: Vec<DVec3>,
    pub neighbors: Vec<Vec<u32>>,
    pub earth_seed: EarthSeed,
    pub world_seed: EarthWorldSeed,
    pub countries: CountrySeedTable,
    pub chokepoints: Vec<ChokepointInstance>,
}

/// Builds a deterministic `320`-node Micro-Earth fixture covering all 28 primitives,
/// 3 comms layers, 2 chokepoints (`micro_suez`, `micro_hormuz`), and 5 organisations.
pub fn build_micro_earth_fixture(stage: TrialStage) -> Result<MicroEarthFixture, DataError> {
    let countries = topology::build_micro_countries();
    let (lattice, earth_seed, world_seed) = topology::build_micro_seeds(&countries);
    let neighbors = topology::build_neighbors(&lattice);
    let specs = topology::micro_chokepoint_specs();
    let chokepoints = resolve_chokepoints(
        MICRO_EARTH_BODY_ID,
        &earth_seed,
        Some(&neighbors),
        &specs,
        3_500.0,
        |iso| match iso {
            "IND" => Some(OrganisationId(0)),
            "RFD" => Some(OrganisationId(1)),
            "MCH" => Some(OrganisationId(2)),
            _ => None,
        },
    )?;

    Ok(MicroEarthFixture {
        stage,
        lattice,
        neighbors,
        earth_seed,
        world_seed,
        countries,
        chokepoints,
    })
}

/// Convenience helper loading the embedded balance catalog, building Micro-Earth, and hydrating ECS.
pub fn build_and_hydrate_micro_earth(stage: TrialStage) -> Result<(MicroEarthFixture, World), DataError> {
    let catalog = BalanceCatalog::load_embedded(stage)?;
    let fixture = build_micro_earth_fixture(stage)?;
    let world = hydrate_micro_earth_world(&fixture, &catalog)?;
    Ok((fixture, world))
}
