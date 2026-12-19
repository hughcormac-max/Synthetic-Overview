//! Shared monotone UI theme primitives, window/target/action types, and canonical axis metadata.

pub mod agent_view;
pub mod body_drawer;
pub mod org_win;
pub mod selection_card;
pub mod theme;
pub mod top_bar;
pub mod types;
pub mod watch_win;
pub mod window_mgr;

#[cfg(test)]
mod org_watch_tests;
#[cfg(test)]
mod window_mgr_tests;

pub use types::*;
