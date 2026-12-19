#![forbid(unsafe_code)]

//! Reusable library surface for `tools/sim_soak` diagnostics and tests.

pub mod checks;
pub mod diagnostics;
pub mod fixtures;
pub mod report;
pub mod runner;
pub mod slice2_checks;
pub mod slice2_telemetry;
pub mod slice3_checks;
pub mod slice3_telemetry;
pub mod step_loops;
pub mod trace_extract;
pub mod utility_checks;

#[cfg(test)]
mod checks_tests;
#[cfg(test)]
mod slice2_checks_tests;
#[cfg(test)]
mod slice3_checks_tests;
