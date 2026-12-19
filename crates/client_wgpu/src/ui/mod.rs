//! Shared monotone UI theme primitives, window/target/action types, and canonical axis metadata.

pub mod econ_win;
pub mod history;
pub mod matrix_win;
pub mod theme;
pub mod trends_win;
pub mod types;

#[cfg(test)]
mod data_wins_tests;

pub use types::*;
