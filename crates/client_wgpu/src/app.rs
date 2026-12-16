use sim_core::{AstroNode, build_simulation_world, step_ephemeris};
use sim_data::{EARTH_ID, first_pass_solar_system};

use crate::camera::RteCamera;
use crate::hud::HudState;

/// Top-level native client state uniting `sim_core` ECS world, RTE camera, and monotone HUD.
#[derive(Debug)]
pub struct ClientApp {
    pub bodies_count: usize,
    pub camera: RteCamera,
    pub hud: HudState,
}

impl ClientApp {
    pub fn new() -> Self {
        let bodies: Vec<AstroNode> = first_pass_solar_system();
        let bodies_count = bodies.len();
        let mut world = build_simulation_world(bodies);
        let _ = step_ephemeris(&mut world, 0.0);

        Self {
            bodies_count,
            camera: RteCamera::for_body(EARTH_ID, 24_000.0),
            hud: HudState::new(EARTH_ID),
        }
    }

    pub fn body_count(&self) -> usize {
        self.bodies_count
    }
}
