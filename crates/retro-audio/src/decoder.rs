use std::fmt;

/// Resampling filter used by tracker backends. Backends that have no such
/// control ignore it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Interpolation {
    /// Backend default (libopenmpt picks per module).
    #[default]
    Default,
    /// No interpolation: raw, crunchy, period-correct for Amiga modules.
    Nearest,
    Linear,
    Cubic,
    /// 8-tap windowed sinc.
    Sinc,
}

impl Interpolation {
    pub const ALL: [Interpolation; 5] =
        [Self::Default, Self::Nearest, Self::Linear, Self::Cubic, Self::Sinc];

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Nearest => "None (nearest)",
            Self::Linear => "Linear",
            Self::Cubic => "Cubic",
            Self::Sinc => "Sinc (8-tap)",
        }
    }
}

/// Static facts about an opened track.
#[derive(Debug, Clone, Default)]
pub struct TrackInfo {
    /// Song title from the file, or empty if the file has none.
    pub title: String,
    pub artist: String,
    /// Human-readable format, e.g. "ProTracker MOD", "Standard MIDI (format 1)".
    pub format: String,
    /// Length of the current subsong in seconds (0.0 if unknown).
    pub duration_secs: f64,
    /// Pattern channels (trackers) or MIDI channels in use.
    pub channels: u32,
    /// One entry per subsong; always at least one.
    pub subsongs: Vec<String>,
    /// Free-form song message / instrument text.
    pub message: String,
}

/// Live playback position, polled by the UI a few times per second.
#[derive(Debug, Clone, Default)]
pub struct Position {
    pub seconds: f64,
    pub subsong: usize,
    /// Tracker order-list position and length; `None` for MIDI.
    pub order: Option<(u32, u32)>,
    /// Tracker pattern index; `None` for MIDI.
    pub pattern: Option<u32>,
    /// Current row and rows in the pattern; `None` for MIDI.
    pub row: Option<(u32, u32)>,
    /// Channels currently sounding.
    pub active_channels: u32,
    /// Per-channel level, 0.0..=1.0, one entry per `TrackInfo::channels`
    /// (may be empty if the backend cannot report it).
    pub channel_levels: Vec<f32>,
}

#[derive(Debug)]
pub struct DecodeError(pub String);

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for DecodeError {}

/// A track opened for playback. Output is always interleaved stereo `f32`
/// at the sample rate the decoder was constructed with.
///
/// `render` is called from the real-time audio thread: it must not block on
/// I/O or take locks shared with other threads.
pub trait Decoder: Send {
    fn info(&self) -> &TrackInfo;

    fn sample_rate(&self) -> u32;

    /// Fill `out` (interleaved L/R, so `out.len()` is even) and return the
    /// number of *frames* written. Returning fewer frames than requested
    /// (including 0) means the track has ended; the remainder of `out` is
    /// left untouched. With looping enabled a decoder never ends.
    fn render(&mut self, out: &mut [f32]) -> usize;

    /// Jump to `seconds` from the start of the current subsong (clamped).
    fn seek(&mut self, seconds: f64);

    fn position(&self) -> Position;

    fn set_looping(&mut self, looping: bool);

    /// Switch subsong and restart from its beginning. Out-of-range is a no-op.
    fn select_subsong(&mut self, _index: usize) {}

    /// 0 = mono, 100 = as authored, up to 200 = exaggerated.
    fn set_stereo_separation(&mut self, _percent: u32) {}

    fn set_interpolation(&mut self, _mode: Interpolation) {}
}
