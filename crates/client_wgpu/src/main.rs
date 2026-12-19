#![forbid(unsafe_code)]

//! Native Windows 64-bit Rust `wgpu` point-cloud & symbolic telemetry client.

mod app;
mod camera;
mod corridors;
mod gpu_session;
mod hud;
mod input;
mod lenses;
mod logistics_cache;
mod logistics_fmt;
mod org_panel;
mod picking;
mod radar;
mod radar_hud;
#[cfg(test)]
mod radar_integration_tests;
mod radar_picking;
mod radar_render;
mod renderer;
mod scene;
mod scene_inspect;
mod scene_load;
mod scene_render;
mod society_cache;
mod society_fmt;
#[cfg(test)]
mod society_tests;
mod spatial_grid;
mod time_fmt;
mod world_driver;

use app::ClientApp;
use winit::event_loop::{ControlFlow, EventLoop};

fn main() {
    env_logger::init();
    let event_loop = EventLoop::new().expect("create native winit EventLoop");
    event_loop.set_control_flow(ControlFlow::Poll);

    let mut app = ClientApp::new();
    log::info!(
        "Launching Synthetic Overview client (bodies={}, focus={:?}, lens={:?})",
        app.body_count(),
        app.camera.focus_body,
        app.hud.lens,
    );

    if let Err(err) = event_loop.run_app(&mut app) {
        log::error!("Event loop terminated with error: {err}");
    }
}
