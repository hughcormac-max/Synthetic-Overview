//! Shared monotone UI theme primitives, window/target/action types, and canonical axis metadata.

pub mod agent_view;
pub mod body_drawer;
pub mod econ_win;
pub mod history;
pub mod matrix_win;
pub mod org_win;
pub mod selection_card;
pub mod theme;
pub mod top_bar;
pub mod trends_win;
pub mod types;
pub mod watch_win;
pub mod window_mgr;

#[cfg(test)]
mod data_wins_tests;
#[cfg(test)]
mod org_watch_tests;
#[cfg(test)]
mod window_mgr_tests;

pub use types::*;
