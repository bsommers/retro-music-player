//! Tracker module decoding for Retro Music Player.
//!
//! Two backends sit behind one [`open`] call:
//!
//! * **libopenmpt** (vendored, statically linked) for MOD, XM, IT, S3M and
//!   the many other formats it understands;
//! * a native **AHX / HivelyTracker** replayer for `.ahx` and `.hvl`, which
//!   libopenmpt does not support.
//!
//! Both produce interleaved stereo `f32` through [`retro_audio::Decoder`].

// `as_chunks` needs Rust 1.88; the workspace supports older toolchains.
#![allow(unknown_lints, clippy::chunks_exact_to_as_chunks)]

mod hvl;
mod openmpt;

pub use hvl::HvlDecoder;
pub use openmpt::OpenMptDecoder;

use retro_audio::{DecodeError, Decoder};

/// File extensions (lower case, no dot) this crate can play. The first six
/// are the formats the player advertises; the rest are common module
/// formats libopenmpt handles just as well.
pub const EXTENSIONS: &[&str] = &[
    "mod", "xm", "it", "s3m", "ahx", "hvl", "mptm", "stm", "mtm", "med", "okt", "669", "far",
    "ult", "dbm", "digi", "dmf", "dsm", "amf", "gdm", "imf", "j2b", "mdl", "mo3", "psm", "ptm",
    "sfx", "stk", "umx", "wow", "nst", "m15",
];

/// Whether `ext` (with or without a leading dot, any case) is a tracker
/// format handled here. Amiga-style names such as `mod.songname` are covered
/// by passing the prefix.
pub fn is_supported_extension(ext: &str) -> bool {
    let ext = ext.trim_start_matches('.');
    EXTENSIONS.iter().any(|known| known.eq_ignore_ascii_case(ext))
}

/// Opens a tracker module held in memory.
///
/// The backend is chosen from the file's magic bytes, not its name, so a
/// mislabelled download still plays; `filename` is only used to make error
/// messages useful. `sample_rate` is the rate the decoder will render at.
pub fn open(bytes: &[u8], filename: &str, sample_rate: u32) -> Result<Box<dyn Decoder>, DecodeError> {
    let with_name = |e: DecodeError| {
        if filename.is_empty() {
            e
        } else {
            DecodeError(format!("{filename}: {e}"))
        }
    };
    if bytes.is_empty() {
        return Err(with_name(DecodeError("file is empty".to_owned())));
    }
    if hvl::is_ahx(bytes) || hvl::is_hvl(bytes) {
        return HvlDecoder::open(bytes, sample_rate)
            .map(|d| Box::new(d) as Box<dyn Decoder>)
            .map_err(with_name);
    }
    OpenMptDecoder::open(bytes, sample_rate)
        .map(|d| Box::new(d) as Box<dyn Decoder>)
        .map_err(with_name)
}

#[cfg(test)]
mod tests;
