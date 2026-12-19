use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Unique identifier for an astronomical body (`AstroNode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct AstroNodeId(pub u16);

/// Unique identifier for a deterministic Fibonacci `SurfaceNode` on a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SurfaceNodeId {
    pub body_id: AstroNodeId,
    pub node_index: u32,
}

/// Unique identifier for an `Organisation` (Nation-State, Megacorp, Joint Venture, Sub-Org).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct OrganisationId(pub u32);

/// Unique identifier for a stacked Class A facility (`AssetStack`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct AssetStackId(pub u32);

/// Identifier for a data-driven parameterized asset preset in `sim_data`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AssetPresetId(pub u16);

/// Unique identifier for a Layer 2 logical `TransportCorridor`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct CorridorId(pub u32);

/// Unique identifier for a mapped maritime `Chokepoint` (`Canal` or `Strait`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ChokepointId(pub u16);

/// Unique identifier for a Class C scalar freight fleet pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct FleetPoolId(pub u32);

/// Unique identifier for a crystallized leadership `Agent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct AgentId(pub u32);

/// Unique identifier for a cultural identity bucket in `CultureAffinityMatrix`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct CultureId(pub u16);

/// Economic actor identity eligible to hold equity shares and `Global Credits` ledgers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ActorId {
    Organisation(OrganisationId),
    Agent(AgentId),
}

/// Jurisdictional status of a sovereign `SurfaceNode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum AdminStatus {
    #[default]
    Core = 0,
    Territory = 1,
    Occupied = 2,
    Autonomous = 3,
    CorporateEnclave = 4,
}

impl TryFrom<u8> for AdminStatus {
    type Error = SimError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Core),
            1 => Ok(Self::Territory),
            2 => Ok(Self::Occupied),
            3 => Ok(Self::Autonomous),
            4 => Ok(Self::CorporateEnclave),
            other => Err(SimError::InvalidAdminStatus(other)),
        }
    }
}

/// Active Earth Trial-1 technology/tier stage toggle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum TrialStage {
    /// Closed `T1..T3` Earth baseline with zero `T4` dependencies.
    #[default]
    Trial1a,
    /// `T4` overlay enabled (including `NuclearFission` via `Fuel 4`, zero Fusion).
    Trial1b,
}

/// Classification of an astronomical body in the first-pass Solar System.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BodyKind {
    Star,
    Planet,
    Moon,
}

/// Strategic gameplay & surface-resolution tier determining a body's Fibonacci `SurfaceNode` count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
    /// Sovereign political jurisdiction modulated by local population density.
    SovereigntyPop,
    /// Live solar terminator, irradiance, and connected power grid health.
    SolarPowerGrid,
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

    #[error("invalid admin status discriminant: {0}")]
    InvalidAdminStatus(u8),

    #[error("invalid commodity tier: {0}")]
    InvalidCommodityTier(u8),

    #[error("invalid cohort axis specification: {0}")]
    InvalidCohortAxis(&'static str),

    #[error("cohort invariant violation: {0}")]
    CohortInvariantViolation(&'static str),

    #[error("negative or non-finite value for {0}")]
    NegativeOrNonFiniteValue(&'static str),

    #[error("conservation violation in {domain}: residual={residual} exceeds tolerance={tolerance}")]
    ConservationViolation {
        domain: &'static str,
        residual: f64,
        tolerance: f64,
    },

    #[error("chokepoint resolution failed: {0}")]
    ChokepointResolutionFailed(String),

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
