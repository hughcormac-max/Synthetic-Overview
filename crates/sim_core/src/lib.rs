#![forbid(unsafe_code)]

//! Pure deterministic simulation core for Synthetic Overview.
//!
//! # Layering Invariant
//! Zero filesystem, network, windowing, or GPU dependencies.
//!
//! # Coordinate Frame Convention
//! - Right-handed J2000 Ecliptic frame: `XY` = Ecliptic Plane, `+Z` = Ecliptic North.
//! - Spatial units: kilometers (`km`, `f64`).
//! - Time units: seconds (`s`, `f64`) relative to the `2030-01-01T00:00:00Z` simulation epoch.
//! - Geographic coordinates on a body's unit sphere (`+Z` North Pole):
//!   `lat_rad = z.asin()`, `lon_rad = y.atan2(x)` (`+X` = 0 deg Prime Meridian, `+Y` = +90 deg E).

pub mod clock;
pub mod ephemeris;
pub mod fibonacci;
pub mod types;
pub mod world;

pub use clock::{J2000_TO_2030_SEC, MAX_TIME_SCALE, MIN_TIME_SCALE, SimClock};
pub use ephemeris::{
    KeplerianElements, OrbitalState, evaluate_keplerian_state, sample_orbit_uniform_arclength,
    solve_kepler_eccentric_anomaly,
};
pub use fibonacci::{
    EARTH_NODE_COUNT, EARTH_RADIUS_KM, GOLDEN_ANGLE_RAD, MAX_SURFACE_NODES, MIN_NODE_AREA_KM2,
    PRIMARY_WORLD_NODE_COUNT, SECONDARY_BODY_NODE_COUNT, SMALL_BODY_MAX_NODES, STAR_NODE_COUNT,
    compute_progressive_lod_order, fibonacci_unit_pos, generate_fibonacci_lattice,
    small_body_node_count, tier_node_count, unit_pos_to_lat_lon_deg,
};
pub use types::{
    AstroNodeId, BodyKind, BodyTier, SimError, SurfaceDomain, SurfaceNodeId, TelemetryLens,
};
pub use world::{
    AstroNode, AstroPosition, NodeEnvironment, NodeSpatial, build_simulation_world, step_ephemeris,
};
