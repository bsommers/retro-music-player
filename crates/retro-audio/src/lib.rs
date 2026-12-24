//! Shared audio contract for Retro Music Player.
//!
//! Every format backend (tracker modules, MIDI) implements [`Decoder`]; the
//! playback engine and the UI only ever talk to this trait.

pub mod decoder;
pub mod engine;
mod mixer;
pub mod offline;
mod output;

pub use decoder::*;
pub use engine::{Engine, EngineError, PlayState, Status, SCOPE_LEN};
pub use offline::{peak, render_to_vec, rms, write_wav};
