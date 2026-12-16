#![forbid(unsafe_code)]

//! Static Solar System J2000/2030s ephemeris catalog and baked `EarthSeed` binary I/O.

pub mod earth_seed;
pub mod solar_system;

pub use earth_seed::{
    DataError, EARTH_SEED_HEADER_BYTES, EARTH_SEED_MAGIC, EARTH_SEED_RECORD_BYTES,
    EARTH_SEED_VERSION, EarthNodeRecord, EarthSeed,
};
pub use solar_system::{
    CALLISTO_ID, EARTH_ID, ENCELADUS_ID, EUROPA_ID, FIRST_PASS_BODY_COUNT, GANYMEDE_ID, IO_ID,
    JUPITER_ID, LUNA_ID, MARS_ID, MERCURY_ID, NEPTUNE_ID, PHOBOS_ID, SATURN_ID, SUN_ID, TITAN_ID,
    TITANIA_ID, TRITON_ID, URANUS_ID, VENUS_ID, first_pass_solar_system,
};
