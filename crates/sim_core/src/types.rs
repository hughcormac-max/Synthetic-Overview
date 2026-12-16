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
