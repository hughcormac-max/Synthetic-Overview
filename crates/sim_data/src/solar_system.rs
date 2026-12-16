use sim_core::{AstroNode, AstroNodeId, BodyKind, EARTH_NODE_COUNT, MAX_SURFACE_NODES};

/// Total `AstroNode` count for the Pass 1 Solar System (Sun + 8 planets + 10 major moons).
pub const FIRST_PASS_BODY_COUNT: usize = 19;

pub const SUN_ID: AstroNodeId = AstroNodeId(0);
pub const MERCURY_ID: AstroNodeId = AstroNodeId(1);
pub const VENUS_ID: AstroNodeId = AstroNodeId(2);
pub const EARTH_ID: AstroNodeId = AstroNodeId(3);
pub const LUNA_ID: AstroNodeId = AstroNodeId(4);
pub const MARS_ID: AstroNodeId = AstroNodeId(5);
pub const PHOBOS_ID: AstroNodeId = AstroNodeId(6);
pub const JUPITER_ID: AstroNodeId = AstroNodeId(7);
pub const IO_ID: AstroNodeId = AstroNodeId(8);
pub const EUROPA_ID: AstroNodeId = AstroNodeId(9);
pub const GANYMEDE_ID: AstroNodeId = AstroNodeId(10);
pub const CALLISTO_ID: AstroNodeId = AstroNodeId(11);
pub const SATURN_ID: AstroNodeId = AstroNodeId(12);
pub const TITAN_ID: AstroNodeId = AstroNodeId(13);
pub const ENCELADUS_ID: AstroNodeId = AstroNodeId(14);
pub const URANUS_ID: AstroNodeId = AstroNodeId(15);
pub const TITANIA_ID: AstroNodeId = AstroNodeId(16);
pub const NEPTUNE_ID: AstroNodeId = AstroNodeId(17);
pub const TRITON_ID: AstroNodeId = AstroNodeId(18);

/// Returns the Pass 1 catalog of 19 `AstroNode` definitions.
///
/// Contract stub: full verified J2000/2030s Keplerian orbital elements, axial tilts,
/// rotation periods, and natural albedo RGB tones for all 19 bodies owned by `@sim-data`.
pub fn first_pass_solar_system() -> Vec<AstroNode> {
    vec![
        AstroNode {
            id: SUN_ID,
            name: "Sun",
            kind: BodyKind::Star,
            parent_id: None,
            radius_km: 696_340.0,
            mass_kg: 1.988_47e30,
            axial_tilt_rad: 7.25_f64.to_radians(),
            rotation_period_sec: 2_192_832.0,
            node_count: MAX_SURFACE_NODES,
            default_rgb: [255, 244, 214],
            orbit: None,
        },
        AstroNode {
            id: EARTH_ID,
            name: "Earth",
            kind: BodyKind::Planet,
            parent_id: Some(SUN_ID),
            radius_km: 6_371.0,
            mass_kg: 5.972_2e24,
            axial_tilt_rad: 23.4393_f64.to_radians(),
            rotation_period_sec: 86_164.090_5,
            node_count: EARTH_NODE_COUNT,
            default_rgb: [72, 118, 168],
            orbit: None,
        },
    ]
}
