//! Standard MIDI file playback for Retro Music Player.
//!
//! [`open`] turns the bytes of a `.mid` (or RIFF-wrapped `.rmi`) file into a
//! [`retro_audio::Decoder`]. Notes are synthesised by `rustysynth` from a
//! SoundFont: either an external `.sf2` loaded with [`load_soundfont`] or the
//! [`builtin_soundfont`], a chip-style General MIDI set generated in code so
//! that MIDI playback needs no downloads and no files on disk.

mod builtin_sf2;
mod player;
mod song;

use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::Arc;

use retro_audio::{DecodeError, Decoder};

pub use builtin_sf2::{builtin_soundfont, builtin_soundfont_bytes};
pub use rustysynth::SoundFont;

/// File extensions (lower-case, no dot) this crate can open.
pub const EXTENSIONS: &[&str] = &["mid", "midi", "kar", "rmi"];

/// Open a MIDI file for playback through `soundfont` at `sample_rate` Hz
/// (16 000 to 192 000).
pub fn open(
    bytes: &[u8],
    soundfont: Arc<SoundFont>,
    sample_rate: u32,
) -> Result<Box<dyn Decoder>, DecodeError> {
    let song = song::Song::parse(bytes, sample_rate)?;
    Ok(Box::new(player::MidiDecoder::new(song, soundfont, sample_rate)?))
}

/// Load an external SoundFont 2 (`.sf2`) file. Compressed `.sf3` fonts are
/// not supported and are reported as an error.
pub fn load_soundfont(path: &Path) -> Result<Arc<SoundFont>, DecodeError> {
    let file = File::open(path)
        .map_err(|e| DecodeError(format!("cannot open SoundFont {}: {e}", path.display())))?;
    let font = SoundFont::new(&mut BufReader::new(file))
        .map_err(|e| DecodeError(format!("invalid SoundFont {}: {e}", path.display())))?;
    Ok(Arc::new(font))
}
