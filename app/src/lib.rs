//! Retro Music Player application crate.
//!
//! The binary is a thin shell around this library so that everything apart
//! from the egui drawing code can be driven from tests: decoder selection
//! ([`player`]), the play queue ([`playlist`]), background jobs ([`worker`]),
//! config/library start-up ([`startup`]) and the command line ([`cli`]).

pub mod cli;
pub mod player;
pub mod playlist;
pub mod snapshot;
pub mod startup;
pub mod theme;
pub mod ui;
pub mod worker;

pub const APP_NAME: &str = "Retro Music Player";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
