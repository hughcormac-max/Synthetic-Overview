use std::fmt;

use sim_core::{
    AstroNode, AstroNodeId, AstroPosition, SimClock, SimError, build_simulation_world,
    step_ephemeris,
};

enum WorldOp<'a> {
    Step {
        dt_sec: f64,
        result: &'a mut Result<(), SimError>,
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
}

/// Encapsulates the `sim_core` ECS world behind a strict typed boundary without exposing ECS types.
pub struct SimWorldHandle {
    driver: Box<dyn FnMut(WorldOp<'_>)>,
    clock_cache: SimClock,
    position_scratch: Vec<(AstroNodeId, AstroPosition)>,
}

impl fmt::Debug for SimWorldHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SimWorldHandle")
            .field("clock", &self.clock_cache)
            .finish_non_exhaustive()
    }
}

impl SimWorldHandle {
    /// Creates a live simulation world populated with `bodies`.
    pub fn new(bodies: Vec<AstroNode>) -> Self {
        let count = bodies.len();
        let mut world = build_simulation_world(bodies);
        let driver: Box<dyn FnMut(WorldOp<'_>)> = Box::new(move |op| match op {
            WorldOp::Step { dt_sec, result } => {
                *result = step_ephemeris(&mut world, dt_sec);
            }
            WorldOp::ReadClock { out } => {
                *out = *world.resource::<SimClock>();
            }
            WorldOp::TogglePause => {
                world.resource_mut::<SimClock>().toggle_pause();
            }
            WorldOp::SetTimeScale { scale, result } => {
                *result = world.resource_mut::<SimClock>().set_time_scale(scale);
            }
            WorldOp::ReadPositions { out } => {
                out.clear();
                let mut query = world.query::<(&AstroNode, &AstroPosition)>();
                for (node, pos) in query.iter(&world) {
                    out.push((node.id, *pos));
                }
            }
        });

        let mut handle = Self {
            driver,
            clock_cache: SimClock::default(),
            position_scratch: Vec::with_capacity(count),
        };
        handle.refresh_clock();
        handle
    }

    pub fn clock(&self) -> SimClock {
        self.clock_cache
    }

    pub fn step(&mut self, real_dt_sec: f64) -> Result<(), SimError> {
        let mut result = Ok(());
        (self.driver)(WorldOp::Step {
            dt_sec: real_dt_sec,
            result: &mut result,
        });
        self.refresh_clock();
        result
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

    fn refresh_clock(&mut self) {
        (self.driver)(WorldOp::ReadClock {
            out: &mut self.clock_cache,
        });
    }
}
