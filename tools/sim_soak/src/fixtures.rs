//! Fixture loading and ECS world hydration helpers for `tools/sim_soak`.

use std::path::Path;

use bevy_ecs::prelude::World;
use sim_core::{SliceGate, SurfaceLogisticsGraph, TrialStage};
use sim_data::{
    BalanceCatalog, EARTH_ID, Earth32kSeedBundle, EarthSeed, MicroEarthFixture,
    build_micro_earth_fixture, first_pass_solar_system, hydrate_earth_32k_world,
    hydrate_micro_earth_world, load_earth_32k_bundle, resolve_chokepoints,
};

use crate::runner::{FixtureKind, SoakConfig};

pub const EARTH_SEED_PATH: &str = "assets/seeds/earth_32000.soseed";
pub const EARTH_WORLD_SEED_PATH: &str = "assets/seeds/earth_32000_trial1.soworld";
pub const EARTH_COUNTRIES_PATH: &str = "assets/seeds/earth_countries.ron";

/// Pre-loaded immutable fixture input shared across primary and determinism-replay passes.
#[derive(Debug)]
pub enum LoadedFixture {
    MicroEarth(MicroEarthFixture),
    Earth32kContract(EarthSeed),
    Earth32kFull(Box<Earth32kSeedBundle>),
}

/// Loads embedded or overridden balance catalog for `stage`.
pub fn load_catalog(
    override_dir: Option<&Path>,
    stage: TrialStage,
) -> Result<BalanceCatalog, String> {
    match override_dir {
        Some(dir) => BalanceCatalog::load_from_dir(dir, stage),
        None => BalanceCatalog::load_embedded(stage),
    }
    .map_err(|e| format!("failed to load balance catalog: {e}"))
}

/// Validates presence of all three Earth 32k seed artifacts before Slice 1+ hydration.
pub fn verify_earth_32k_bundle_paths(
    earth_seed: &Path,
    world_seed: &Path,
    countries: &Path,
) -> Result<(), String> {
    let missing: Vec<String> = [earth_seed, world_seed, countries]
        .into_iter()
        .filter(|p| !p.exists())
        .map(|p| p.display().to_string())
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(format!(
        "missing Earth 32k Slice 1 seed artifact(s): {}. Stage or bake them before running earth-32k at --slice-gate >= 1",
        missing.join(", ")
    ))
}

/// Loads static fixture seed data once before hydrating primary and replay worlds.
pub fn load_fixture(config: &SoakConfig<'_>) -> Result<LoadedFixture, String> {
    match config.fixture {
        FixtureKind::MicroEarth => {
            let fixture = build_micro_earth_fixture(config.stage)
                .map_err(|e| format!("failed to build Micro-Earth fixture: {e}"))?;
            Ok(LoadedFixture::MicroEarth(fixture))
        }
        FixtureKind::Earth32k => load_earth_32k_fixture(config.slice_gate),
    }
}

fn load_earth_32k_fixture(slice_gate: SliceGate) -> Result<LoadedFixture, String> {
    let earth_seed_path = Path::new(EARTH_SEED_PATH);
    if slice_gate == SliceGate::Slice0Contract {
        let seed = EarthSeed::read_from_path(earth_seed_path)
            .map_err(|e| format!("failed to read {}: {e}", earth_seed_path.display()))?;
        return Ok(LoadedFixture::Earth32kContract(seed));
    }

    let world_seed_path = Path::new(EARTH_WORLD_SEED_PATH);
    let countries_path = Path::new(EARTH_COUNTRIES_PATH);
    verify_earth_32k_bundle_paths(earth_seed_path, world_seed_path, countries_path)?;
    let bundle = load_earth_32k_bundle(earth_seed_path, world_seed_path, countries_path)
        .map_err(|e| format!("failed to load Earth 32k seed bundle: {e}"))?;
    Ok(LoadedFixture::Earth32kFull(Box::new(bundle)))
}

/// Hydrates a fresh deterministic ECS world from `loaded`.
///
/// Returns `(world, has_hydrated_nodes)`.
pub fn hydrate_fixture(
    loaded: &LoadedFixture,
    catalog: &BalanceCatalog,
) -> Result<(World, bool), String> {
    match loaded {
        LoadedFixture::MicroEarth(fixture) => {
            let world = hydrate_micro_earth_world(fixture, catalog)
                .map_err(|e| format!("failed to hydrate Micro-Earth world: {e}"))?;
            Ok((world, true))
        }
        LoadedFixture::Earth32kContract(seed) => {
            Ok((build_earth_32k_contract_world(seed, catalog)?, false))
        }
        LoadedFixture::Earth32kFull(bundle) => {
            let world = hydrate_earth_32k_world(bundle, catalog)
                .map_err(|e| format!("failed to hydrate Earth 32k world: {e}"))?;
            Ok((world, true))
        }
    }
}

fn build_earth_32k_contract_world(
    seed: &EarthSeed,
    catalog: &BalanceCatalog,
) -> Result<World, String> {
    let chokepoints = resolve_chokepoints(
        EARTH_ID,
        seed,
        None,
        &catalog.chokepoints,
        250.0,
        |_| None,
    )
    .map_err(|e| format!("Earth 32k chokepoint resolution failed: {e}"))?;

    let mut world = sim_core::build_simulation_world(first_pass_solar_system());
    world.insert_resource(SurfaceLogisticsGraph {
        chokepoints,
        ..Default::default()
    });
    Ok(world)
}
