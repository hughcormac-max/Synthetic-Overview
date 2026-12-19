#![forbid(unsafe_code)]

//! Native Windows 64-bit Rust `wgpu` point-cloud & symbolic telemetry client binary.

use client_wgpu::app::ClientApp;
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
