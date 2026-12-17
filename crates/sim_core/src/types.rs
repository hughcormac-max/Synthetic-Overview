use thiserror::Error;

/// Unique identifier for an astronomical body (`AstroNode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AstroNodeId(pub u16);

/// Unique identifier for a deterministic Fibonacci `SurfaceNode` on a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SurfaceNodeId {
    pub body_id: AstroNodeId,
    pub node_index: u32,
}

/// Classification of an astronomical body in the first-pass Solar System.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BodyKind {
    Star,
    Planet,
    Moon,
}

/// Strategic gameplay & surface-resolution tier determining a body's Fibonacci `SurfaceNode` count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BodyTier {
    /// Host star photosphere / solar telemetry shell (`36,000` nodes).
    Star,
    /// Inhabited Earth homeworld (`32,000` nodes, `~126 km` spacing).
    Homeworld,
    /// Primary expansion theaters, Venus, and gas/ice giants (`12,000` nodes).
    PrimaryWorld,
    /// Secondary moons and dwarf planets (`2,500` nodes).
    SecondaryBody,
    /// Small asteroids, comets, and tiny moons (`1..=50` nodes via `220 km^2` area floor).
    SmallBody,
}

/// Physical surface substrate classification (`NodeEnvironment.substrate`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum SurfaceDomain {
    Lithic = 1,
    Hydrospheric = 2,
    Cryospheric = 3,
    Aerostatic = 4,
}

impl TryFrom<u8> for SurfaceDomain {
    type Error = SimError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::Lithic),
            2 => Ok(Self::Hydrospheric),
            3 => Ok(Self::Cryospheric),
            4 => Ok(Self::Aerostatic),
            other => Err(SimError::InvalidSurfaceDomain(other)),
        }
    }
}

/// Active surface-node visualization lens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TelemetryLens {
    /// Uniform bone-white telemetry neutral coloring across all bodies.
    #[default]
    BoneWhite,
    /// Natural surface albedo RGB coloring per `SurfaceNode`.
    Geography,
}

/// Explicit domain error type for `sim_core`.
#[derive(Debug, Error, Clone, PartialEq)]
pub enum SimError {
    #[error("unknown AstroNodeId({0})")]
    InvalidBodyId(u16),

    #[error("invalid surface node count: {0}")]
    InvalidNodeCount(u32),

    #[error("invalid surface domain discriminant: {0}")]
    InvalidSurfaceDomain(u8),

    #[error("time scale {0} is out of valid bounds")]
    InvalidTimeScale(f64),

    #[error("invalid Keplerian parameters: {0}")]
    InvalidOrbit(&'static str),

    #[error("Kepler solver failed to converge (M={mean_anomaly_rad}, e={eccentricity})")]
    KeplerConvergenceFailed {
        mean_anomaly_rad: f64,
        eccentricity: f64,
    },
}
