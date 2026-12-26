//! Turning a file into a [`Decoder`], and picking the SoundFont for MIDI.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use retro_audio::{DecodeError, Decoder, Interpolation};
use retro_library::{Config, Library, TrackFormat};
use retro_midi::SoundFont;

/// Nothing this player handles comes close; guards against opening a
/// mislabelled disk image and reading it all into memory.
pub const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;

/// `settings.soundfont_path` value that forces the built-in font even when
/// a downloaded one is available.
pub const BUILTIN_SOUNDFONT: &str = "builtin";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Midi,
    Tracker,
}

#[derive(Debug)]
pub enum OpenError {
    Io { path: PathBuf, message: String },
    TooLarge { path: PathBuf, bytes: u64 },
    Decode(DecodeError),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpenError::Io { path, message } => write!(f, "cannot read {}: {message}", path.display()),
            OpenError::TooLarge { path, bytes } => write!(
                f,
                "{} is {} MB, larger than any supported music file",
                path.display(),
                bytes / (1024 * 1024)
            ),
            OpenError::Decode(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for OpenError {}

fn extension(file_name: &str) -> &str {
    file_name.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("")
}

/// Decide which backend should open a file. Content wins over the name so a
/// mislabelled download still plays; anything that is not MIDI is handed to
/// the tracker backend, which probes the content itself.
pub fn detect_kind(bytes: &[u8], file_name: &str) -> MediaKind {
    let riff_midi = bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"RMID";
    if bytes.starts_with(b"MThd") || riff_midi {
        return MediaKind::Midi;
    }
    // Known module signatures must not be overridden by a `.mid` name.
    if bytes.starts_with(b"THX")
        || bytes.starts_with(b"HVL")
        || bytes.starts_with(b"Extended Module")
        || bytes.starts_with(b"IMPM")
    {
        return MediaKind::Tracker;
    }
    let ext = extension(file_name);
    if retro_midi::EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext)) {
        MediaKind::Midi
    } else {
        MediaKind::Tracker
    }
}

/// Whether a path looks like something the player can open (used for
/// drag-and-drop and the file dialog; the decoders have the final say).
pub fn is_playable_path(path: &Path) -> bool {
    let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
        return false;
    };
    let ext = extension(&name);
    retro_midi::EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext))
        || retro_tracker::is_supported_extension(ext)
        || TrackFormat::from_file_name(&name).is_some()
}

/// Every extension offered by the "Open file" dialog.
pub fn all_extensions() -> Vec<&'static str> {
    let mut all: Vec<&'static str> = retro_midi::EXTENSIONS.to_vec();
    all.extend_from_slice(retro_tracker::EXTENSIONS);
    all
}

/// Open in-memory file contents for playback at `sample_rate`.
pub fn open_decoder_bytes(
    bytes: &[u8],
    file_name: &str,
    soundfont: Arc<SoundFont>,
    sample_rate: u32,
) -> Result<Box<dyn Decoder>, DecodeError> {
    match detect_kind(bytes, file_name) {
        MediaKind::Midi => retro_midi::open(bytes, soundfont, sample_rate),
        MediaKind::Tracker => retro_tracker::open(bytes, file_name, sample_rate),
    }
}

/// Open a file on disk for playback. This is the one path used by the GUI,
/// the `--render` command and the tests.
pub fn open_decoder(
    path: &Path,
    soundfont: Arc<SoundFont>,
    sample_rate: u32,
) -> Result<Box<dyn Decoder>, OpenError> {
    let io = |e: std::io::Error| OpenError::Io { path: path.to_path_buf(), message: e.to_string() };
    let size = std::fs::metadata(path).map_err(io)?.len();
    if size > MAX_FILE_BYTES {
        return Err(OpenError::TooLarge { path: path.to_path_buf(), bytes: size });
    }
    let bytes = std::fs::read(path).map_err(io)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    open_decoder_bytes(&bytes, &name, soundfont, sample_rate).map_err(OpenError::Decode)
}

/// The SoundFont MIDI files are played with, and where it came from.
#[derive(Clone)]
pub struct LoadedSoundFont {
    pub font: Arc<SoundFont>,
    /// Short name for the UI, e.g. "Built-in Retro Chip GM".
    pub label: String,
    /// `None` for the built-in font.
    pub path: Option<PathBuf>,
    /// Set when a font was wanted but could not be used.
    pub warning: Option<String>,
}

impl LoadedSoundFont {
    pub fn builtin() -> Self {
        LoadedSoundFont {
            font: retro_midi::builtin_soundfont(),
            label: "Built-in Retro Chip GM".to_string(),
            path: None,
            warning: None,
        }
    }
}

/// Load the font at `path`, falling back to the built-in one (with a
/// warning) if it is missing or invalid. `None` selects the built-in font.
pub fn load_soundfont_or_builtin(path: Option<&Path>) -> LoadedSoundFont {
    let Some(path) = path else {
        return LoadedSoundFont::builtin();
    };
    match retro_midi::load_soundfont(path) {
        Ok(font) => LoadedSoundFont {
            font,
            label: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            path: Some(path.to_path_buf()),
            warning: None,
        },
        Err(e) => LoadedSoundFont {
            warning: Some(format!("{e}; using the built-in SoundFont")),
            ..LoadedSoundFont::builtin()
        },
    }
}

/// Which SoundFont file the current configuration selects: the configured
/// path, else a previously downloaded font, else `None` (built-in). The
/// special path [`BUILTIN_SOUNDFONT`] always selects the built-in font.
pub fn soundfont_path(config: &Config, library: &Library) -> Option<PathBuf> {
    if wants_builtin(config) {
        return None;
    }
    library.soundfont()
}

pub fn wants_builtin(config: &Config) -> bool {
    config
        .settings
        .soundfont_path
        .as_deref()
        .is_some_and(|p| p.trim().eq_ignore_ascii_case(BUILTIN_SOUNDFONT))
}

/// Parse the config's interpolation string; unknown values mean `Default`.
pub fn parse_interpolation(text: &str) -> Interpolation {
    match text.trim().to_ascii_lowercase().as_str() {
        "nearest" | "none" => Interpolation::Nearest,
        "linear" => Interpolation::Linear,
        "cubic" => Interpolation::Cubic,
        "sinc" => Interpolation::Sinc,
        _ => Interpolation::Default,
    }
}

pub fn interpolation_key(mode: Interpolation) -> &'static str {
    match mode {
        Interpolation::Default => "default",
        Interpolation::Nearest => "nearest",
        Interpolation::Linear => "linear",
        Interpolation::Cubic => "cubic",
        Interpolation::Sinc => "sinc",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_beats_file_name() {
        assert_eq!(detect_kind(b"MThd\0\0\0\x06", "song.mod"), MediaKind::Midi);
        assert_eq!(detect_kind(b"RIFF\x10\0\0\0RMIDdata", "x.bin"), MediaKind::Midi);
        assert_eq!(detect_kind(b"THX\x01....", "tune.mid"), MediaKind::Tracker);
        assert_eq!(detect_kind(b"????", "tune.MID"), MediaKind::Midi);
        assert_eq!(detect_kind(b"????", "mod.tune"), MediaKind::Tracker);
    }

    #[test]
    fn playable_paths() {
        assert!(is_playable_path(Path::new("/a/b/Song.MID")));
        assert!(is_playable_path(Path::new("x.xm")));
        assert!(is_playable_path(Path::new("mod.axelf")));
        assert!(!is_playable_path(Path::new("notes.txt")));
        assert!(!is_playable_path(Path::new("/")));
    }

    #[test]
    fn interpolation_round_trips() {
        for mode in Interpolation::ALL {
            assert_eq!(parse_interpolation(interpolation_key(mode)), mode);
        }
        assert_eq!(parse_interpolation("bogus"), Interpolation::Default);
    }
}
