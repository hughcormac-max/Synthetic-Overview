//! Shared monotone UI theme primitives, window/target/action types, and canonical axis metadata.

pub mod agent_view;
pub mod org_win;
pub mod theme;
pub mod types;
pub mod watch_win;
#[cfg(test)]
mod org_watch_tests;

pub use types::*;
