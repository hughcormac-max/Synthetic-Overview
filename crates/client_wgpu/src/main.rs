//! Native Windows 64-bit Rust `wgpu` point-cloud & symbolic telemetry client.

mod app;
mod camera;
mod hud;
mod picking;
mod renderer;

use app::ClientApp;
use camera::compute_surface_lod_count;
use sim_core::{EARTH_NODE_COUNT, EARTH_RADIUS_KM};

fn main() {
    env_logger::init();
    let app = ClientApp::new();
    let origin_rte = app.camera.world_to_rte(glam::DVec3::ZERO);
    let earth_lod = compute_surface_lod_count(
        EARTH_RADIUS_KM,
        app.camera.distance_km,
        1080.0,
        app.camera.fov_y_rad,
        6.0,
        EARTH_NODE_COUNT,
    );
    log::info!(
        "Synthetic Overview client_wgpu scaffold initialized (bodies={}, focus={:?}, lens={:?}, origin_rte={:?}, earth_lod={})",
        app.body_count(),
        app.camera.focus_body,
        app.hud.lens,
        origin_rte,
        earth_lod,
    );
}
