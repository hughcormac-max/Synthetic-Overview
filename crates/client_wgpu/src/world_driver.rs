use std::fmt;

use sim_core::{
    AstroNode, AstroNodeId, AstroPosition, HOURLY_TICK_SEC, NodeEconomy, NodeSpatial,
    NodeUtilitySnapshot, SimClock, SimError, SurfaceLogisticsGraph, TrialStage,
    UtilitySolverConfig, UtilityStepTelemetry, build_simulation_world, step_ephemeris,
    step_hourly_utilities,
};
use sim_data::{BalanceCatalog, EARTH_ID, Earth32kSeedBundle, hydrate_earth_32k_world};

use crate::logistics_cache::{
    LogisticsOverlayCache, NodeLogisticsSnapshot, apply_graph_to_node_snapshots,
    ensure_earth_logistics_len, extract_logistics_overlay,
};

/// Maximum hourly utility solver sub-steps executed during a single render frame.
pub const MAX_UTILITY_STEPS_PER_FRAME: u32 = 24;

enum WorldOp<'a> {
    Step {
        dt_sec: f64,
        result: &'a mut Result<u32, SimError>,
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
        populated: &'a mut bool,
    },
    ReadEarthLogistics {
        overlay: &'a mut LogisticsOverlayCache,
        node_snapshots: &'a mut Vec<NodeLogisticsSnapshot>,
        populated: &'a mut bool,
    },
}

/// Encapsulates the `sim_core` ECS world behind a strict typed boundary without exposing ECS types.
pub struct SimWorldHandle {
    driver: Box<dyn FnMut(WorldOp<'_>)>,
    clock_cache: SimClock,
    position_scratch: Vec<(AstroNodeId, AstroPosition)>,
    utility_step_epoch: u64,
    has_utility_solver: bool,
}

impl fmt::Debug for SimWorldHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SimWorldHandle")
            .field("clock", &self.clock_cache)
            .field("utility_step_epoch", &self.utility_step_epoch)
            .field("has_utility_solver", &self.has_utility_solver)
            .finish_non_exhaustive()
    }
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
        if let Err(err) = step_ephemeris(&mut world, 0.0) {
            log::warn!("Initial step_ephemeris failed: {err}");
        }
        let initial_epoch = if has_utility_solver {
            match step_hourly_utilities(&mut world) {
                Ok(_) => 1,
                Err(err) => {
                    log::warn!("Initial step_hourly_utilities failed: {err}");
                    0
                }
            }
        } else {
            0
        };

        let mut hourly_accum_sec = 0.0_f64;
        let driver: Box<dyn FnMut(WorldOp<'_>)> = Box::new(move |op| match op {
            WorldOp::Step { dt_sec, result } => {
                let prev_sim = world.resource::<SimClock>().sim_time_sec;
                if let Err(err) = step_ephemeris(&mut world, dt_sec) {
                    *result = Err(err);
                    return;
                }
                if !has_utility_solver {
                    *result = Ok(0);
                    return;
                }
                let dt = (world.resource::<SimClock>().sim_time_sec - prev_sim).max(0.0);
                let sub_steps = advance_hourly_accumulator(&mut hourly_accum_sec, dt);
                for _ in 0..sub_steps {
                    if let Err(err) = step_hourly_utilities(&mut world) {
                        *result = Err(err);
                        return;
                    }
                }
                *result = Ok(sub_steps);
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
            WorldOp::ReadEarthUtility { out, populated } => {
                *populated = world
                    .get_resource::<UtilityStepTelemetry>()
                    .and_then(|t| t.body_nodes.get(&EARTH_ID))
                    .is_some_and(|nodes| {
                        out.clone_from(nodes);
                        true
                    });
            }
            WorldOp::ReadEarthLogistics { overlay, node_snapshots, populated } => {
                let mut has_any = false;
                ensure_earth_logistics_len(node_snapshots);
                let mut q = world.query::<(&NodeSpatial, &NodeEconomy)>();
                for (spatial, econ) in q.iter(&world) {
                    if spatial.id.body_id == EARTH_ID
                        && let Some(slot) = node_snapshots.get_mut(spatial.id.node_index as usize)
                    {
                        slot.set_from_economy(econ);
                        has_any = true;
                    }
                }
                if let Some(graph) = world.get_resource::<SurfaceLogisticsGraph>() {
                    extract_logistics_overlay(graph, overlay);
                    apply_graph_to_node_snapshots(graph, node_snapshots);
                    has_any = true;
                }
                if !has_any {
                    node_snapshots.clear();
                }
                *populated = has_any;
            }
        });

        let mut handle = Self {
            driver,
            clock_cache: SimClock::default(),
            position_scratch: Vec::with_capacity(count),
            utility_step_epoch: initial_epoch,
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

    pub fn has_utility_solver(&self) -> bool {
        self.has_utility_solver
    }

    /// Advances `SimClock`, ephemeris positions, and capped hourly utility sub-steps.
    pub fn step(&mut self, real_dt_sec: f64) -> Result<(), SimError> {
        let mut result = Ok(0);
        (self.driver)(WorldOp::Step {
            dt_sec: real_dt_sec,
            result: &mut result,
        });
        self.refresh_clock();
        match result {
            Ok(utility_steps) => {
                if utility_steps > 0 {
                    self.utility_step_epoch = self.utility_step_epoch.saturating_add(1);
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

    /// Copies the latest Earth `NodeUtilitySnapshot` slice into `out`, reusing capacity.
    pub fn read_earth_utility_snapshots(&mut self, out: &mut Vec<NodeUtilitySnapshot>) -> bool {
        let mut populated = false;
        (self.driver)(WorldOp::ReadEarthUtility {
            out,
            populated: &mut populated,
        });
        populated
    }

    /// Syncs Earth `LogisticsOverlayCache` and per-node `NodeLogisticsSnapshot`s from ECS state.
    pub fn read_earth_logistics_snapshots(
        &mut self,
        overlay: &mut LogisticsOverlayCache,
        node_snapshots: &mut Vec<NodeLogisticsSnapshot>,
    ) -> bool {
        let mut populated = false;
        (self.driver)(WorldOp::ReadEarthLogistics {
            overlay,
            node_snapshots,
            populated: &mut populated,
        });
        populated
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
}
