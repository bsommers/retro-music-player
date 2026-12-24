//! The control half of the engine: what the UI and tests talk to.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use crate::decoder::{Decoder, Interpolation, Position, TrackInfo};
use crate::mixer::{Command, Mixer, Shared};
use crate::output::{self, DeviceOutput};

/// Number of mono samples in [`Status::scope`].
pub const SCOPE_LEN: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlayState {
    #[default]
    Stopped,
    Playing,
    Paused,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    /// No usable output device, or it could not be opened.
    NoDevice(String),
    /// The decoder was built for a different rate than the engine runs at.
    SampleRateMismatch { engine: u32, decoder: u32 },
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoDevice(why) => write!(f, "audio output unavailable: {why}"),
            Self::SampleRateMismatch { engine, decoder } => write!(
                f,
                "decoder renders at {decoder} Hz but the audio engine runs at {engine} Hz"
            ),
        }
    }
}
impl std::error::Error for EngineError {}

/// Snapshot of the engine, cheap enough to poll every UI frame.
#[derive(Debug, Clone, Default)]
pub struct Status {
    pub state: PlayState,
    /// `None` when nothing is loaded.
    pub info: Option<TrackInfo>,
    pub position: Position,
    /// The loaded track ended on its own and nobody has called
    /// [`Engine::take_finished`] yet.
    pub finished: bool,
    /// Post-volume peak level per channel (L, R) with a short release.
    pub peak: [f32; 2],
    /// The most recent [`SCOPE_LEN`] mono output samples, oldest first.
    pub scope: Vec<f32>,
    pub volume: f32,
    pub looping: bool,
    /// Set when the output device failed (e.g. unplugged). Playback has
    /// stopped; create a new `Engine` to recover.
    pub error: Option<String>,
}

enum Backend {
    /// Held only so dropping the engine shuts the stream down.
    Device(#[allow(dead_code)] DeviceOutput),
    /// No sound card: the caller pulls audio with [`Engine::pump`].
    Null(Mutex<Mixer>),
}

struct Settings {
    volume: f32,
    looping: bool,
}

/// Playback engine. All methods take `&self` and never block on the audio
/// thread; the engine is `Send + Sync`.
///
/// Transport calls are asynchronous on a real device: they take effect at
/// the next audio block (a few milliseconds), so `status()` immediately
/// after `play()` may still report the previous state. The null backend
/// applies them synchronously.
pub struct Engine {
    commands: Sender<Command>,
    garbage: Mutex<Receiver<Box<dyn Decoder>>>,
    shared: Arc<Shared>,
    backend: Backend,
    sample_rate: u32,
    device_name: String,
    generation: AtomicU64,
    settings: Mutex<Settings>,
}

impl Engine {
    /// Open the system default output device.
    pub fn new() -> Result<Self, EngineError> {
        let shared = Shared::new();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (garbage_tx, garbage_rx) = mpsc::channel();
        let mixer_shared = shared.clone();
        let out = output::open(shared.clone(), move |rate| {
            Mixer::new(rate, cmd_rx, garbage_tx, mixer_shared)
        })
        .map_err(EngineError::NoDevice)?;
        Ok(Self::assemble(
            cmd_tx,
            garbage_rx,
            shared,
            out.sample_rate,
            out.device_name.clone(),
            Backend::Device(out),
        ))
    }

    /// An engine with no audio device. Identical API; audio only advances
    /// when [`pump`](Self::pump) is called.
    pub fn null(sample_rate: u32) -> Self {
        let shared = Shared::new();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (garbage_tx, garbage_rx) = mpsc::channel();
        let mixer = Mixer::new(sample_rate, cmd_rx, garbage_tx, shared.clone());
        Self::assemble(
            cmd_tx,
            garbage_rx,
            shared,
            sample_rate,
            "null output".into(),
            Backend::Null(Mutex::new(mixer)),
        )
    }

    fn assemble(
        commands: Sender<Command>,
        garbage: Receiver<Box<dyn Decoder>>,
        shared: Arc<Shared>,
        sample_rate: u32,
        device_name: String,
        backend: Backend,
    ) -> Self {
        Self {
            commands,
            garbage: Mutex::new(garbage),
            shared,
            backend,
            sample_rate,
            device_name,
            generation: AtomicU64::new(0),
            settings: Mutex::new(Settings { volume: 1.0, looping: false }),
        }
    }

    /// Rate decoders must be constructed with.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    /// True for [`Engine::null`].
    pub fn is_null(&self) -> bool {
        matches!(self.backend, Backend::Null(_))
    }

    /// Replace the current track. The new track starts stopped at 0:00;
    /// looping, stereo separation and interpolation settings carry over.
    pub fn load(&self, decoder: Box<dyn Decoder>) -> Result<(), EngineError> {
        if decoder.sample_rate() != self.sample_rate {
            return Err(EngineError::SampleRateMismatch {
                engine: self.sample_rate,
                decoder: decoder.sample_rate(),
            });
        }
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        {
            let mut p = lock(&self.shared.published);
            p.info = Some(decoder.info().clone());
            p.position = decoder.position();
            p.state = PlayState::Stopped;
            p.generation = generation;
        }
        self.send(Command::Load(decoder, generation));
        Ok(())
    }

    pub fn unload(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        {
            let mut p = lock(&self.shared.published);
            p.info = None;
            p.position = Position::default();
            p.state = PlayState::Stopped;
        }
        self.send(Command::Unload);
    }

    pub fn play(&self) {
        self.send(Command::Play);
    }

    /// Fades out over a few milliseconds, keeping the position.
    pub fn pause(&self) {
        self.send(Command::Pause);
    }

    /// Pause and rewind to the start.
    pub fn stop(&self) {
        self.send(Command::Stop);
    }

    pub fn seek(&self, seconds: f64) {
        self.send(Command::Seek(seconds));
    }

    /// Linear gain 0.0..=1.0 (clamped), smoothed over ~30 ms.
    pub fn set_volume(&self, volume: f32) {
        let volume = if volume.is_finite() { volume.clamp(0.0, 1.0) } else { 0.0 };
        lock(&self.settings).volume = volume;
        self.send(Command::Volume(volume));
    }

    pub fn set_looping(&self, looping: bool) {
        lock(&self.settings).looping = looping;
        self.send(Command::Looping(looping));
    }

    pub fn set_stereo_separation(&self, percent: u32) {
        self.send(Command::StereoSeparation(percent.min(200)));
    }

    pub fn set_interpolation(&self, mode: Interpolation) {
        self.send(Command::Interpolation(mode));
    }

    pub fn select_subsong(&self, index: usize) {
        self.send(Command::Subsong(index));
    }

    pub fn status(&self) -> Status {
        self.collect_garbage();
        let current = self.generation.load(Ordering::Acquire);
        let finished =
            current != 0 && self.shared.finished_generation.load(Ordering::Acquire) == current;
        let error = lock(&self.shared.error).clone();
        let (volume, looping) = {
            let s = lock(&self.settings);
            (s.volume, s.looping)
        };
        let p = lock(&self.shared.published);
        // A snapshot from before the latest load/unload describes the old track.
        let fresh = p.generation == current;
        Status {
            state: if fresh && error.is_none() { p.state } else { PlayState::Stopped },
            info: p.info.clone(),
            position: if fresh { p.position.clone() } else { Position::default() },
            finished,
            peak: p.peak,
            scope: p.scope.clone(),
            volume,
            looping,
            error,
        }
    }

    /// Returns `true` exactly once after the loaded track ends naturally.
    /// Loading or unloading a track discards an unobserved flag.
    pub fn take_finished(&self) -> bool {
        let current = self.generation.load(Ordering::Acquire);
        current != 0
            && self
                .shared
                .finished_generation
                .compare_exchange(current, 0, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
    }

    /// Null backend only: run the mixer for `frames` frames and return the
    /// interleaved stereo output. On a device engine this returns an empty
    /// vector (the sound card is the one pulling).
    pub fn pump(&self, frames: usize) -> Vec<f32> {
        match &self.backend {
            Backend::Null(mixer) => {
                let mut out = vec![0.0; frames * 2];
                lock(mixer).process(&mut out);
                out
            }
            Backend::Device(_) => Vec::new(),
        }
    }

    fn send(&self, cmd: Command) {
        // The receiver only disappears if the audio thread died; that is
        // reported through `Status::error`, so a failed send is not news.
        let _ = self.commands.send(cmd);
        if let Backend::Null(mixer) = &self.backend {
            lock(mixer).process(&mut []);
        }
        self.collect_garbage();
    }

    /// Drop decoders the mixer has retired, here rather than on the audio thread.
    fn collect_garbage(&self) {
        let rx = lock(&self.garbage);
        while rx.try_recv().is_ok() {}
    }
}

/// Our mutexes guard plain data, so a panic elsewhere cannot leave them in a
/// state worth refusing to read.
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
