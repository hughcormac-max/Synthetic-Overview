#![forbid(unsafe_code)]

//! Reusable library surface for `client_probe` headless capture and validation.

pub mod assertions;
pub mod image_checks;
pub mod input_bridge;
pub mod overlays_scenario;
pub mod pick_probe;
pub mod runner;
pub mod scenario;
pub mod scope_a_scenario;
