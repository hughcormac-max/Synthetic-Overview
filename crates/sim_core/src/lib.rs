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

pub mod assets;
pub mod clock;
pub mod economy_solver;
pub mod ephemeris;
pub mod fibonacci;
pub mod governance;
pub mod governance_solver;
pub mod logistics;
pub mod logistics_solver;
pub mod macro_solver;
pub mod mesh;
mod mesh_buckets;
mod neumaier;
pub mod resources;
pub mod soak;
pub mod society;
pub mod society_solver;
pub mod types;
pub mod utility;
pub mod utility_solver;
pub mod world;

pub use assets::{
    AssetOutput, AssetStack, AssetStackKey, ClassAArchetype, ClassBCorridorKind, ClassCFleetKind,
    ConstructionQueueItem, DurableCapKind, ScalarFleetPool, ServiceKind,
};
pub use clock::{J2000_TO_2030_SEC, MAX_TIME_SCALE, MIN_TIME_SCALE, SimClock};
pub use economy_solver::{
    ConstructionQueue, EconomyPresetSpec, EconomyRecipeInput, EconomySolverConfig,
    EconomyStepSummary, preset_commodity_io, recompute_node_infrastructure,
    refresh_node_potentials, step_daily_economy,
};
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
pub use governance::{
    ActorLedger, CoalitionVoteOutcome, DivergenceStatus, GovernanceProposal,
    GovernanceProposalKind, GovernanceSeat, GovernanceStructure, HouseholdCashPools,
    OperatingPermit, OperatingPermitTable, Organisation, OrganisationKind, PriorityWeights,
    SeatDomain, SelectorSource, SubOrgDivergenceRecord, SubOrgDivergenceState,
};
pub use governance_solver::{
    GovernanceSolverConfig, GovernanceStepSummary, compute_effective_stance, dot_stance,
    evaluate_coalition_vote, normalize_stance, step_daily_governance, update_suborg_divergence,
};
pub use logistics::{
    CargoBatch, ChokepointInstance, ChokepointKind, ChokepointStatus, StalledCargoEntry,
    StalledCargoKey, SurfaceLogisticsGraph, TerminalTier, TransportCorridor, TransportMode,
};
pub use logistics_solver::{
    ChokepointEventSummary, CorridorFlowRecord, FeederFlowRecord, LogisticsSolverConfig,
    LogisticsStepSummary, LogisticsStepTelemetry, ModeTransportSpec, RoutedPath,
    rebuild_node_to_routes, route_corridor_astar, route_corridor_astar_on_graph,
    set_chokepoint_status, step_daily_logistics,
};
pub use macro_solver::{
    MacroPresetSpec, MacroSolverConfig, MacroSolverScratch, MacroStepSummary, OrgMacroTelemetry,
    step_daily_macro,
};
pub use mesh::{
    build_node_spatial_neighbors, build_spherical_voronoi_neighbors, great_circle_distance_km,
};
pub use resources::{
    COMMODITY_TIER_COUNT, CommodityId, CommodityTier, PotentialCurveParams,
    RESOURCE_CATEGORY_COUNT, ResourceCategory, ResourceStage, StockpileCell, StockpileGrid,
    evaluate_potential_curve,
};
pub use soak::{
    InvariantCheckResult, SliceGate, SoakAcceptanceBounds, SoakReport, SoakStepMetrics,
    compute_world_state_hash,
};
pub use society::{
    Agent, AgentCoords, COHORT_ACTIVE_CELLS, COHORT_AXIS_BUCKETS, COHORT_AXIS_COUNT,
    COHORT_GRID_LEN, COHORT_PAIR_COUNT, CohortAxis, CohortGrid, CultureAffinityMatrix,
    EmploymentStatus, IdeologyVector, MARGINAL_OFFSETS, PAIR_OFFSETS, Qualification, Sector,
    Temperament,
};
pub use society_solver::{
    NationOrgRollups, SocietyLaborDemand, SocietyPresetSpec, SocietySolverConfig,
    SocietySolverScratch, SocietyStepSummary, StackStaffingCache, rebuild_nation_org_rollups,
    step_daily_society, step_monthly_demographics,
};
pub use types::{
    ActorId, AdminStatus, AgentId, AssetPresetId, AssetStackId, AstroNodeId, BodyKind, BodyTier,
    ChokepointId, CorridorId, CultureId, FleetPoolId, OrganisationId, SimError, SurfaceDomain,
    SurfaceNodeId, TelemetryLens, TrialStage,
};
pub use utility::{
    CommsCorridorEdge, CommsLayer, ComputeInterface, ComputeNetworkTelemetry,
    ConnectedPowerGridTelemetry, DiurnalCurveSpec, HOURLY_TICK_SEC, NodeUtilitySnapshot,
    PowerCorridorEdge, PowerCorridorFlow, PowerPriority, PowerSourceKind, UtilityFuelSpec,
    UtilityNetworkGraph, UtilityPresetSpec, UtilitySolverConfig, UtilityStepSummary,
    UtilityStepTelemetry, evaluate_diurnal_multiplier,
};
pub use utility_solver::{
    AU_KM, body_orientation, compute_eclipse_factor, compute_local_solar_hour,
    compute_solar_irradiance, step_hourly_utilities,
};
pub use world::{
    AstroNode, AstroPosition, DepositState, NodeDeposits, NodeEconomy, NodeEnvironment,
    NodeInfrastructure, NodeSociety, NodeSpatial, build_simulation_world, step_ephemeris,
};
