#![forbid(unsafe_code)]

//! Static Solar System J2000/2030s ephemeris catalog, baked `EarthSeed` / `EarthWorldSeed`
//! binary I/O, physical-average RON balance tables, chokepoint resolution, and Micro-Earth fixture.

pub mod balance;
pub mod chokepoints;
pub mod earth_hydrate;
mod earth_hydrate_assets;
mod earth_hydrate_logistics;
mod earth_hydrate_orgs;
mod earth_hydrate_roles;
mod earth_hydrate_suborgs;
pub mod earth_seed;
mod logistics_seed;
pub mod micro_earth;
mod society_seed;
pub mod solar_system;
pub mod solver_configs;
pub mod world_seed;

pub use balance::{BalanceCatalog, ChokepointSpec};
pub use chokepoints::{geodesic_distance_km, lat_lon_deg_to_unit_pos, resolve_chokepoints};
pub use earth_hydrate::{
    Earth32kSeedBundle, build_utility_solver_config, hydrate_earth_32k_world,
    load_earth_32k_bundle,
};
pub use earth_seed::{
    DataError, EARTH_SEED_HEADER_BYTES, EARTH_SEED_MAGIC, EARTH_SEED_RECORD_BYTES,
    EARTH_SEED_VERSION, EarthNodeRecord, EarthSeed,
};
pub use micro_earth::{
    MICRO_EARTH_BODY_ID, MICRO_EARTH_NODE_COUNT, MICRO_EARTH_TOTAL_POP, MicroEarthFixture,
    build_and_hydrate_micro_earth, build_micro_earth_fixture, hydrate_micro_earth_world,
};
pub use solar_system::{
    CALLISTO_ID, EARTH_ID, ENCELADUS_ID, EUROPA_ID, FIRST_PASS_BODY_COUNT, GANYMEDE_ID, IO_ID,
    JUPITER_ID, LUNA_ID, MARS_ID, MERCURY_ID, NEPTUNE_ID, PHOBOS_ID, SATURN_ID, SUN_ID, TITAN_ID,
    TITANIA_ID, TRITON_ID, URANUS_ID, VENUS_ID, first_pass_solar_system,
};
pub use solver_configs::{
    build_default_operating_permits, build_economy_solver_config,
    build_governance_solver_config, build_logistics_solver_config, build_macro_solver_config,
    build_society_solver_config,
};
pub use world_seed::{
    CountryProvenance, CountrySeedProfile, CountrySeedTable, DataProvenance,
    EARTH_WORLD_HEADER_BYTES, EARTH_WORLD_MAGIC, EARTH_WORLD_RECORD_BYTES, EARTH_WORLD_VERSION,
    EarthWorldNodeRecord, EarthWorldSeed, NO_SOVEREIGN_COUNTRY, RegimeArchetype,
};
