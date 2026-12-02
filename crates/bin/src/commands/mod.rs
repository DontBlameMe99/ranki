//! Command handlers grouped by the feature each subcommand operates on.

pub mod cards;
pub mod check;
pub mod decks;
#[cfg(feature = "desktop")]
pub mod gui;
pub mod limits;
pub mod models;
pub mod notes;
pub mod occlusion;
pub mod package;
pub mod review;
pub mod search;
pub mod shared;
pub mod stats;
