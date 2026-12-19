//! Shared monotone UI theme primitives, window/target/action types, and canonical axis metadata.

pub mod body_drawer;
pub mod selection_card;
pub mod theme;
pub mod top_bar;
pub mod types;
pub mod window_mgr;
#[cfg(test)]
mod window_mgr_tests;

pub use types::*;
