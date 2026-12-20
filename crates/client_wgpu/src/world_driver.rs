use std::collections::HashMap;
use std::fmt;

use sim_core::{
    Agent, AssetStack, AstroNode, AstroNodeId, AstroPosition, EconomySolverConfig,
    GovernanceSolverConfig, GovernanceStepSummary, HOURLY_TICK_SEC, LogisticsSolverConfig,
    LogisticsStepTelemetry, MacroSolverConfig, MacroStepSummary, NationOrgRollups, NodeEconomy,
    NodeInfrastructure, NodeSociety, NodeSpatial, NodeUtilitySnapshot, OperatingPermitTable,
    Organisation, OrganisationId, ScalarFleetPool, SimClock, SimError, SocietySolverConfig,
    SubOrgDivergenceState, SurfaceLogisticsGraph, SurfaceNodeId, TrialStage, UtilitySolverConfig,
    UtilityStepTelemetry, build_simulation_world, compute_world_state_hash, step_daily_economy,
    step_daily_governance, step_daily_logistics, step_daily_macro, step_daily_society,
    step_ephemeris, step_hourly_utilities,
};
use sim_data::{BalanceCatalog, EARTH_ID, Earth32kSeedBundle, hydrate_earth_32k_world};

use crate::logistics_cache::{
    AirSnapContext, LogisticsOverlayCache, NodeLogisticsSnapshot, sync_earth_logistics_from_iter,
};
use crate::overlay_caches::{
    EarthRecipeCache, NodePotentialTable, PowerOverlayCache, sync_earth_power_edges,
    sync_earth_recipes,
};
use crate::society_cache::{
    MacroSummarySnapshot, NodeCohortSnapshot, OrgInspectorSnapshot, SocietySolverResources,
    sync_earth_society_from_iter,
};
use crate::telemetry_detail::{
    AgentCardSnapshot, CohortGridSnapshot, GovernanceSummarySnapshot, MatrixTarget,
    NodeEconomyDetail, OrgDetail, OrgEconomySummary, read_cohort_grid_from_world,
    read_node_economy_from_world, read_org_detail_from_world, read_org_economy_from_world,
};

/// Maximum hourly utility solver sub-steps executed during a single render frame.
pub const MAX_UTILITY_STEPS_PER_FRAME: u32 = 24;

/// Number of hourly utility sub-steps per daily economy and logistics step.
pub const HOURS_PER_DAILY_STEP: u32 = 24;

#[derive(Debug, Clone, Copy, Default)]
struct StepCounts {
    hourly: u32,
    daily: u32,
}

enum WorldOp<'a> {
    Step {
        dt_sec: f64,
        result: &'a mut Result<StepCounts, SimError>,
    },
    ReadClock {
        out: &'a mut SimClock,
    },
    TogglePause,
    SetTimeScale {
        scale: f64,
        result: &'a mut Result<(), SimError>,
    },
    ReadPositions {
        out: &'a mut Vec<(AstroNodeId, AstroPosition)>,
    },
    ReadEarthUtility {
        out: &'a mut Vec<NodeUtilitySnapshot>,
        power_out: &'a mut PowerOverlayCache,
        populated: &'a mut bool,
    },
    ReadEarthLogistics {
        snap_ctx: Option<AirSnapContext<'a>>,
        overlay: &'a mut LogisticsOverlayCache,
        node_snapshots: &'a mut Vec<NodeLogisticsSnapshot>,
        potentials: &'a mut NodePotentialTable,
        recipes: &'a mut EarthRecipeCache,
        populated: &'a mut bool,
    },
    ReadEarthSociety {
        node_cohorts: &'a mut Vec<NodeCohortSnapshot>,
        orgs: &'a mut Vec<OrgInspectorSnapshot>,
        macro_summary: &'a mut Option<MacroSummarySnapshot>,
        agents: &'a mut Vec<AgentCardSnapshot>,
        governance_summary: &'a mut Option<GovernanceSummarySnapshot>,
        populated: &'a mut bool,
    },
    ReadCohortGridDetail {
        target: MatrixTarget,
        out: &'a mut Option<CohortGridSnapshot>,
    },
    ReadNodeEconomyDetail {
        node_id: SurfaceNodeId,
        out: &'a mut Option<NodeEconomyDetail>,
    },
    ReadOrgEconomySummary {
        org_id: OrganisationId,
        out: &'a mut Option<OrgEconomySummary>,
    },
    ReadOrgDetail {
        org_id: OrganisationId,
        out: &'a mut Option<OrgDetail>,
    },
    ComputeStateHash {
        out: &'a mut u64,
    },
    #[cfg(test)]
    EnableDefaultDailySolvers,
}

/// Encapsulates the `sim_core` ECS world behind a strict typed boundary without exposing ECS types.
pub struct SimWorldHandle {
    driver: Box<dyn FnMut(WorldOp<'_>)>,
    clock_cache: SimClock,
    position_scratch: Vec<(AstroNodeId, AstroPosition)>,
    utility_step_epoch: u64,
    daily_step_epoch: u64,
    has_utility_solver: bool,
}

impl fmt::Debug for SimWorldHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SimWorldHandle")
            .field("clock", &self.clock_cache)
            .field("utility_step_epoch", &self.utility_step_epoch)
            .field("daily_step_epoch", &self.daily_step_epoch)
            .field("has_utility_solver", &self.has_utility_solver)
            .finish_non_exhaustive()
    }
}

macro_rules! run_daily_solvers {
    ($world:expr) => {
        if $world.contains_resource::<EconomySolverConfig>() {
            warn_on_err("step_daily_economy", step_daily_economy(&mut $world));
        }
        if $world.contains_resource::<LogisticsSolverConfig>() {
            warn_on_err("step_daily_logistics", step_daily_logistics(&mut $world));
        }
        if $world.contains_resource::<SocietySolverConfig>() {
            warn_on_err("step_daily_society", step_daily_society(&mut $world));
        }
        if $world.contains_resource::<MacroSolverConfig>() {
            warn_on_err("step_daily_macro", step_daily_macro(&mut $world));
        }
        if $world.contains_resource::<GovernanceSolverConfig>() {
            warn_on_err("step_daily_governance", step_daily_governance(&mut $world));
        }
    };
}

macro_rules! step_world_tick {
    ($world:expr, $has_util:expr, $hourly:expr, $daily_hrs:expr, $dt:expr, $res:expr) => {{
        let prev_sim = $world.resource::<SimClock>().sim_time_sec;
        if let Err(err) = step_ephemeris(&mut $world, $dt) {
            *$res = Err(err);
            return;
        }
        if !$has_util {
            *$res = Ok(StepCounts::default());
            return;
        }
        let dt = ($world.resource::<SimClock>().sim_time_sec - prev_sim).max(0.0);
        let sub_steps = advance_hourly_accumulator(&mut $hourly, dt);
        let mut daily = 0_u32;
        for _ in 0..sub_steps {
            if let Err(err) = step_hourly_utilities(&mut $world) {
                *$res = Err(err);
                return;
            }
            if advance_daily_accumulator(&mut $daily_hrs, 1) > 0 {
                run_daily_solvers!($world);
                daily += 1;
            }
        }
        *$res = Ok(StepCounts { hourly: sub_steps, daily });
    }};
}

macro_rules! dispatch_society_and_detail {
    ($world:expr, $op:expr) => {
        match $op {
            WorldOp::ReadEarthSociety {
                node_cohorts, orgs, macro_summary, agents, governance_summary, populated,
            } => {
                let mut q_nodes = $world.query::<(&NodeSpatial, &NodeSociety, Option<&NodeEconomy>)>();
                let mut q_orgs = $world.query::<&Organisation>();
                let mut q_agents = $world.query::<&Agent>();
                let resources = SocietySolverResources {
                    nation_rollups: $world.get_resource::<NationOrgRollups>(),
                    macro_summary: $world.get_resource::<MacroStepSummary>(),
                    suborg_divergence: $world.get_resource::<SubOrgDivergenceState>(),
                    governance_summary: $world.get_resource::<GovernanceStepSummary>(),
                };
                *populated = sync_earth_society_from_iter(
                    q_nodes.iter(&$world).map(|(s, soc, econ)| (s.id, soc, econ)),
                    q_orgs.iter(&$world), q_agents.iter(&$world), resources,
                    node_cohorts, orgs, macro_summary, agents, governance_summary,
                );
            }
            WorldOp::ReadCohortGridDetail { target, out } => {
                let mut q_orgs = $world.query::<&Organisation>();
                let mut q_nodes = $world.query::<(&NodeSpatial, &NodeSociety)>();
                let org_names: HashMap<OrganisationId, &str> = q_orgs.iter(&$world).map(|o| (o.id, o.name.as_str())).collect();
                *out = read_cohort_grid_from_world(
                    target, q_nodes.iter(&$world).map(|(s, soc)| (s.id, soc)),
                    &org_names, $world.get_resource::<NationOrgRollups>(),
                );
            }
            WorldOp::ReadNodeEconomyDetail { node_id, out } => {
                let mut q_orgs = $world.query::<&Organisation>();
                let mut q_nodes = $world.query::<(&NodeSpatial, &NodeEconomy, Option<&NodeSociety>, Option<&NodeInfrastructure>)>();
                let mut q_stacks = $world.query::<&AssetStack>();
                let org_names: HashMap<OrganisationId, &str> = q_orgs.iter(&$world).map(|o| (o.id, o.name.as_str())).collect();
                *out = read_node_economy_from_world(
                    node_id, q_nodes.iter(&$world).map(|(s, e, soc, inf)| (s.id, e, soc, inf)),
                    q_stacks.iter(&$world), &org_names,
                );
            }
            WorldOp::ReadOrgEconomySummary { org_id, out } => {
                let mut q_orgs = $world.query::<&Organisation>();
                let mut q_nodes = $world.query::<(&NodeEconomy, Option<&NodeSociety>)>();
                let mut q_stacks = $world.query::<&AssetStack>();
                let org_names: HashMap<OrganisationId, &str> = q_orgs.iter(&$world).map(|o| (o.id, o.name.as_str())).collect();
                *out = read_org_economy_from_world(org_id, q_nodes.iter(&$world), q_stacks.iter(&$world), &org_names);
            }
            WorldOp::ReadOrgDetail { org_id, out } => {
                let mut q_orgs = $world.query::<&Organisation>();
                let mut q_agents = $world.query::<&Agent>();
                let mut q_nodes = $world.query::<&NodeSociety>();
                let mut q_stacks = $world.query::<&AssetStack>();
                let mut q_fleets = $world.query::<&ScalarFleetPool>();
                let orgs_list: Vec<&Organisation> = q_orgs.iter(&$world).collect();
                let org_names: HashMap<OrganisationId, &str> = orgs_list.iter().map(|o| (o.id, o.name.as_str())).collect();
                let agent_names: HashMap<_, &str> = q_agents.iter(&$world).map(|a| (a.id, a.name.as_str())).collect();
                let owned_count = q_nodes.iter(&$world).filter(|s| s.sovereign_org_id == Some(org_id)).count() as u32;
                *out = read_org_detail_from_world(
                    org_id, &orgs_list, &org_names, &agent_names,
                    $world.get_resource::<SubOrgDivergenceState>(),
                    $world.get_resource::<OperatingPermitTable>(),
                    owned_count, q_stacks.iter(&$world), q_fleets.iter(&$world),
                );
            }
            _ => unreachable!("non-detail WorldOp passed to dispatch_society_and_detail"),
        }
    };
}

impl SimWorldHandle {
    /// Creates a live simulation world, hydrating Earth 32k when `bundle` is provided
    /// and gracefully falling back to ephemeris-only `bodies` otherwise.
    pub fn new_with_earth_bundle(
        bodies: Vec<AstroNode>,
        bundle: Option<&Earth32kSeedBundle>,
    ) -> Self {
        let count = bodies.len();
        let mut world = match bundle {
            Some(b) => BalanceCatalog::load_embedded(TrialStage::Trial1b)
                .and_then(|cat| hydrate_earth_32k_world(b, &cat))
                .unwrap_or_else(|err| {
                    log::warn!("Earth 32k hydration failed, using ephemeris fallback: {err}");
                    build_simulation_world(bodies)
                }),
            None => build_simulation_world(bodies),
        };
        let has_utility_solver = world.contains_resource::<UtilitySolverConfig>();
        warn_on_err("Initial step_ephemeris", step_ephemeris(&mut world, 0.0));
        let initial_epoch = u64::from(
            has_utility_solver
                && warn_on_err("Initial step_hourly_utilities", step_hourly_utilities(&mut world)),
        );

        let (mut hourly_accum_sec, mut hours_since_daily) = (0.0_f64, 0_u32);
        let driver: Box<dyn FnMut(WorldOp<'_>)> = Box::new(move |op| match op {
            WorldOp::Step { dt_sec, result } => {
                step_world_tick!(
                    world,
                    has_utility_solver,
                    hourly_accum_sec,
                    hours_since_daily,
                    dt_sec,
                    result
                );
            }
            WorldOp::ReadClock { out } => *out = *world.resource::<SimClock>(),
            WorldOp::TogglePause => world.resource_mut::<SimClock>().toggle_pause(),
            WorldOp::SetTimeScale { scale, result } => {
                *result = world.resource_mut::<SimClock>().set_time_scale(scale);
            }
            WorldOp::ReadPositions { out } => {
                out.clear();
                let mut q = world.query::<(&AstroNode, &AstroPosition)>();
                out.extend(q.iter(&world).map(|(n, p)| (n.id, *p)));
            }
            WorldOp::ReadEarthUtility { out, power_out, populated } => {
                *populated = world
                    .get_resource::<UtilityStepTelemetry>()
                    .is_some_and(|t| {
                        sync_earth_power_edges(&t.power_corridor_flows, power_out);
                        if let Some(nodes) = t.body_nodes.get(&EARTH_ID) {
                            out.clone_from(nodes);
                            true
                        } else {
                            false
                        }
                    });
            }
            WorldOp::ReadEarthLogistics {
                snap_ctx, overlay, node_snapshots, potentials, recipes, populated,
            } => {
                let mut q = world.query::<(&NodeSpatial, &NodeEconomy)>();
                let mut q_stacks = world.query::<&AssetStack>();
                let graph = world.get_resource::<SurfaceLogisticsGraph>();
                let log_telem = world.get_resource::<LogisticsStepTelemetry>();
                let econ_cfg = world.get_resource::<EconomySolverConfig>();
                let p_base = econ_cfg.map(|c| &c.p_base);
                *populated = sync_earth_logistics_from_iter(
                    q.iter(&world).map(|(s, e)| (s.id, e)),
                    graph,
                    log_telem,
                    p_base,
                    snap_ctx,
                    overlay,
                    node_snapshots,
                    potentials,
                );
                sync_earth_recipes(econ_cfg, q_stacks.iter(&world), recipes);
            }
            op @ (WorldOp::ReadEarthSociety { .. }
            | WorldOp::ReadCohortGridDetail { .. }
            | WorldOp::ReadNodeEconomyDetail { .. }
            | WorldOp::ReadOrgEconomySummary { .. }
            | WorldOp::ReadOrgDetail { .. }) => dispatch_society_and_detail!(world, op),
            WorldOp::ComputeStateHash { out } => {
                *out = compute_world_state_hash(&mut world);
            }
            #[cfg(test)]
            WorldOp::EnableDefaultDailySolvers => {
                world.init_resource::<EconomySolverConfig>();
                world.init_resource::<sim_core::ConstructionQueue>();
                world.init_resource::<LogisticsSolverConfig>();
                world.init_resource::<SocietySolverConfig>();
                world.init_resource::<MacroSolverConfig>();
                world.init_resource::<GovernanceSolverConfig>();
            }
        });
        Self::from_driver(driver, count, initial_epoch, has_utility_solver)
    }

    fn from_driver(
        driver: Box<dyn FnMut(WorldOp<'_>)>,
        body_count: usize,
        utility_step_epoch: u64,
        has_utility_solver: bool,
    ) -> Self {
        let mut handle = Self {
            driver,
            clock_cache: SimClock::default(),
            position_scratch: Vec::with_capacity(body_count),
            utility_step_epoch,
            daily_step_epoch: 0,
            has_utility_solver,
        };
        handle.refresh_clock();
        handle
    }

    pub fn clock(&self) -> SimClock {
        self.clock_cache
    }

    pub fn utility_step_epoch(&self) -> u64 {
        self.utility_step_epoch
    }

    pub fn daily_step_epoch(&self) -> u64 {
        self.daily_step_epoch
    }

    pub fn has_utility_solver(&self) -> bool {
        self.has_utility_solver
    }

    #[cfg(test)]
    pub fn enable_default_daily_solvers_for_test(&mut self) {
        (self.driver)(WorldOp::EnableDefaultDailySolvers);
    }

    /// Advances `SimClock`, ephemeris, capped hourly utilities, and 24-hour daily economy/logistics.
    pub fn step(&mut self, real_dt_sec: f64) -> Result<(), SimError> {
        let mut result = Ok(StepCounts::default());
        (self.driver)(WorldOp::Step { dt_sec: real_dt_sec, result: &mut result });
        self.refresh_clock();
        match result {
            Ok(counts) => {
                if counts.hourly > 0 {
                    self.utility_step_epoch = self.utility_step_epoch.saturating_add(1);
                }
                if counts.daily > 0 {
                    self.daily_step_epoch =
                        self.daily_step_epoch.saturating_add(u64::from(counts.daily));
                }
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    pub fn toggle_pause(&mut self) {
        (self.driver)(WorldOp::TogglePause);
        self.refresh_clock();
    }

    pub fn set_time_scale(&mut self, scale: f64) -> Result<(), SimError> {
        let mut result = Ok(());
        (self.driver)(WorldOp::SetTimeScale {
            scale,
            result: &mut result,
        });
        self.refresh_clock();
        result
    }

    pub fn read_positions(&mut self) -> &[(AstroNodeId, AstroPosition)] {
        (self.driver)(WorldOp::ReadPositions {
            out: &mut self.position_scratch,
        });
        &self.position_scratch
    }

    /// Copies the latest Earth `NodeUtilitySnapshot` slice and signed power flows into caches.
    pub fn read_earth_utility_snapshots(
        &mut self,
        out: &mut Vec<NodeUtilitySnapshot>,
        power_out: &mut PowerOverlayCache,
    ) -> bool {
        let mut populated = false;
        (self.driver)(WorldOp::ReadEarthUtility {
            out,
            power_out,
            populated: &mut populated,
        });
        populated
    }

    /// Syncs Earth logistics overlay, daily flows, potentials, and recipe bitmasks from ECS.
    pub fn read_earth_logistics_snapshots(
        &mut self,
        snap_ctx: Option<AirSnapContext<'_>>,
        overlay: &mut LogisticsOverlayCache,
        node_snapshots: &mut Vec<NodeLogisticsSnapshot>,
        potentials: &mut NodePotentialTable,
        recipes: &mut EarthRecipeCache,
    ) -> bool {
        let mut populated = false;
        (self.driver)(WorldOp::ReadEarthLogistics {
            snap_ctx,
            overlay,
            node_snapshots,
            potentials,
            recipes,
            populated: &mut populated,
        });
        populated
    }

    /// Syncs Earth node cohorts, org snapshots, interlocking agent cards, and macro/gov summaries.
    pub fn read_earth_society_snapshots(
        &mut self,
        node_cohorts: &mut Vec<NodeCohortSnapshot>,
        orgs: &mut Vec<OrgInspectorSnapshot>,
        macro_summary: &mut Option<MacroSummarySnapshot>,
        agents: &mut Vec<AgentCardSnapshot>,
        governance_summary: &mut Option<GovernanceSummarySnapshot>,
    ) -> bool {
        let mut populated = false;
        (self.driver)(WorldOp::ReadEarthSociety {
            node_cohorts,
            orgs,
            macro_summary,
            agents,
            governance_summary,
            populated: &mut populated,
        });
        populated
    }

    /// Reads one full `CohortGridSnapshot` on demand for a surface node or organisation.
    pub fn read_cohort_grid_detail(&mut self, target: MatrixTarget) -> Option<CohortGridSnapshot> {
        let mut out = None;
        (self.driver)(WorldOp::ReadCohortGridDetail { target, out: &mut out });
        out
    }

    /// Reads full economic, stockpile, infrastructure, and asset detail for one `SurfaceNode`.
    pub fn read_node_economy_detail(&mut self, node_id: SurfaceNodeId) -> Option<NodeEconomyDetail> {
        let mut out = None;
        (self.driver)(WorldOp::ReadNodeEconomyDetail { node_id, out: &mut out });
        out
    }

    /// Reads aggregated economic, stockpile, cash, and asset counts for one `Organisation`.
    pub fn read_org_economy_summary(&mut self, org_id: OrganisationId) -> Option<OrgEconomySummary> {
        let mut out = None;
        (self.driver)(WorldOp::ReadOrgEconomySummary { org_id, out: &mut out });
        out
    }

    /// Reads extended hierarchy, divergence, equity, permit, and footprint detail for one org.
    pub fn read_org_detail(&mut self, org_id: OrganisationId) -> Option<OrgDetail> {
        let mut out = None;
        (self.driver)(WorldOp::ReadOrgDetail { org_id, out: &mut out });
        out
    }

    /// Computes the canonical deterministic FNV-1a hash of the live `sim_core` ECS world.
    pub fn compute_state_hash(&mut self) -> u64 {
        let mut out = 0_u64;
        (self.driver)(WorldOp::ComputeStateHash { out: &mut out });
        out
    }

    fn refresh_clock(&mut self) {
        (self.driver)(WorldOp::ReadClock {
            out: &mut self.clock_cache,
        });
    }
}

/// Advances the hourly utility accumulator by `sim_dt_sec` and returns capped sub-steps (`<= 24`).
pub fn advance_hourly_accumulator(hourly_accum_sec: &mut f64, sim_dt_sec: f64) -> u32 {
    if !sim_dt_sec.is_finite() || sim_dt_sec <= 0.0 {
        return 0;
    }
    *hourly_accum_sec += sim_dt_sec;
    let mut steps = 0_u32;
    while *hourly_accum_sec >= HOURLY_TICK_SEC && steps < MAX_UTILITY_STEPS_PER_FRAME {
        *hourly_accum_sec -= HOURLY_TICK_SEC;
        steps += 1;
    }
    if *hourly_accum_sec >= HOURLY_TICK_SEC {
        *hourly_accum_sec = hourly_accum_sec.rem_euclid(HOURLY_TICK_SEC);
    }
    steps
}

/// Advances the hourly counter by `hourly_steps` and returns how many 24-hour daily cycles elapsed.
pub fn advance_daily_accumulator(hours_since_daily: &mut u32, hourly_steps: u32) -> u32 {
    let total = hours_since_daily.saturating_add(hourly_steps);
    *hours_since_daily = total % HOURS_PER_DAILY_STEP;
    total / HOURS_PER_DAILY_STEP
}

fn warn_on_err<T>(label: &str, res: Result<T, SimError>) -> bool {
    match res {
        Ok(_) => true,
        Err(err) => {
            log::warn!("{label} failed: {err}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hourly_accumulator_caps_substeps_at_twenty_four() {
        let mut accum = 0.0;
        assert_eq!(advance_hourly_accumulator(&mut accum, 1_800.0), 0);
        assert_eq!(advance_hourly_accumulator(&mut accum, 1_800.0), 1);
        assert!(accum.abs() < 1.0e-9);

        let steps = advance_hourly_accumulator(&mut accum, HOURLY_TICK_SEC * 50.0 + 420.0);
        assert_eq!(steps, MAX_UTILITY_STEPS_PER_FRAME);
        assert!((accum - 420.0).abs() < 1.0e-6);
    }

    #[test]
    fn daily_accumulator_triggers_every_twenty_four_hourly_steps() {
        let mut hours = 0_u32;
        for _ in 0..23 {
            assert_eq!(advance_daily_accumulator(&mut hours, 1), 0);
        }
        assert_eq!(hours, 23);
        assert_eq!(advance_daily_accumulator(&mut hours, 1), 1);
        assert_eq!(hours, 0);

        assert_eq!(advance_daily_accumulator(&mut hours, 24), 1);
        assert_eq!(hours, 0);
        assert_eq!(advance_daily_accumulator(&mut hours, 50), 2);
        assert_eq!(hours, 2);
    }
}
