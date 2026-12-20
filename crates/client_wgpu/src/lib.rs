#![forbid(unsafe_code)]

//! Native Windows 64-bit Rust `wgpu` point-cloud & symbolic telemetry client library.

pub mod app;
pub mod camera;
pub(crate) mod corridors;
pub mod flow_chain;
pub mod flow_dashes;
#[cfg(test)]
mod flow_overlays_tests;
mod gpu_common;
pub mod gpu_session;
pub mod hud;
pub mod input;
pub mod lenses;
pub mod logistics_cache;
pub(crate) mod logistics_fmt;
pub mod offscreen;
pub mod overlay_caches;
pub mod overlay_render_cache;
pub mod overlay_state;
pub mod picking;
pub mod radar;
pub mod radar_hud;
#[cfg(test)]
mod radar_integration_tests;
pub mod radar_picking;
pub(crate) mod radar_render;
pub mod renderer;
pub mod scene;
pub(crate) mod scene_inspect;
pub(crate) mod scene_load;
pub mod scene_render;
pub mod society_cache;
pub(crate) mod society_fmt;
#[cfg(test)]
mod society_tests;
pub mod spatial_grid;
pub mod telemetry_detail;
pub(crate) mod telemetry_detail_read;
pub(crate) mod time_fmt;
pub mod ui;
pub mod world_driver;

pub use app::ClientApp;
pub use camera::RteCamera;
pub use gpu_session::GpuSession;
pub use hud::{HudActions, HudState};
pub use input::{MouseInputOutcome, PointerController};
pub use offscreen::{
    AdapterTelemetry, DrawCounts, OffscreenConfig, OffscreenFrameOutput, OffscreenSession,
};
pub use picking::{PickBodyRef, PickConfig, PickTarget};
pub use radar::{RadarScreenTransform, RadarViewState};
pub use radar_hud::RadarHudView;
pub use renderer::{FrameDrawLists, SceneRenderer};
pub use scene::SceneState;
