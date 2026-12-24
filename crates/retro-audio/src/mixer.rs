//! The real-time half of the engine. A [`Mixer`] is owned by exactly one
//! thread (the audio callback, or whoever pumps the null backend) and is the
//! only code that touches the decoder while it plays.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

use crate::decoder::{Decoder, Interpolation, Position, TrackInfo};
use crate::engine::{PlayState, SCOPE_LEN};

/// Play/pause fade length. Long enough to hide the discontinuity, short
/// enough to feel instant.
const FADE_SECS: f32 = 0.012;
/// Volume slider smoothing.
const VOLUME_RAMP_SECS: f32 = 0.03;
/// Peak meter release time constant.
const PEAK_RELEASE_SECS: f32 = 0.25;
const CHUNK_FRAMES: usize = 2048;

pub(crate) enum Command {
    Load(Box<dyn Decoder>, u64),
    Unload,
    Play,
    Pause,
    Stop,
    Seek(f64),
    Volume(f32),
    Looping(bool),
    StereoSeparation(u32),
    Interpolation(Interpolation),
    Subsong(usize),
}

/// What the mixer last told the control side. Written with `try_lock` only.
pub(crate) struct Published {
    pub state: PlayState,
    pub position: Position,
    pub info: Option<TrackInfo>,
    pub generation: u64,
    pub peak: [f32; 2],
    pub scope: Vec<f32>,
}

pub(crate) struct Shared {
    pub published: Mutex<Published>,
    /// Generation of the track that most recently ended naturally (0 = none).
    pub finished_generation: AtomicU64,
    pub error: Mutex<Option<String>>,
}

impl Shared {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            published: Mutex::new(Published {
                state: PlayState::Stopped,
                position: Position::default(),
                info: None,
                generation: 0,
                peak: [0.0; 2],
                scope: vec![0.0; SCOPE_LEN],
            }),
            finished_generation: AtomicU64::new(0),
            error: Mutex::new(None),
        })
    }
}

pub(crate) struct Mixer {
    sample_rate: u32,
    commands: Receiver<Command>,
    /// Replaced decoders are sent back so their (possibly large) memory is
    /// freed on the control thread, not in the audio callback.
    garbage: Sender<Box<dyn Decoder>>,
    shared: Arc<Shared>,

    decoder: Option<Box<dyn Decoder>>,
    generation: u64,
    state: PlayState,
    /// Seek to perform once the pause fade has reached silence (used by Stop).
    pending_seek: Option<f64>,
    info_dirty: bool,

    fade: f32,
    volume: f32,
    volume_target: f32,
    looping: bool,
    separation: u32,
    interpolation: Interpolation,

    peak: [f32; 2],
    scope: Vec<f32>,
    scope_pos: usize,
    scratch: Vec<f32>,
}

impl Mixer {
    pub fn new(
        sample_rate: u32,
        commands: Receiver<Command>,
        garbage: Sender<Box<dyn Decoder>>,
        shared: Arc<Shared>,
    ) -> Self {
        Self {
            sample_rate,
            commands,
            garbage,
            shared,
            decoder: None,
            generation: 0,
            state: PlayState::Stopped,
            pending_seek: None,
            info_dirty: false,
            fade: 0.0,
            volume: 1.0,
            volume_target: 1.0,
            looping: false,
            separation: 100,
            interpolation: Interpolation::Default,
            peak: [0.0; 2],
            scope: vec![0.0; SCOPE_LEN],
            scope_pos: 0,
            scratch: vec![0.0; CHUNK_FRAMES * 2],
        }
    }

    /// Fill `out` (interleaved stereo) with the next block of audio. Never
    /// blocks: commands arrive over a channel and status leaves via `try_lock`.
    pub fn process(&mut self, out: &mut [f32]) {
        self.drain_commands();
        let mut block_peak = [0.0f32; 2];
        for chunk in out.chunks_mut(CHUNK_FRAMES * 2) {
            self.process_chunk(chunk, &mut block_peak);
        }
        let frames = out.len() / 2;
        if frames > 0 {
            let release = (-(frames as f32) / (self.sample_rate as f32 * PEAK_RELEASE_SECS)).exp();
            for (held, block) in self.peak.iter_mut().zip(block_peak) {
                *held = block.max(*held * release);
                if *held < 1e-5 {
                    *held = 0.0;
                }
            }
        }
        self.publish();
    }

    fn retire(&mut self, old: Option<Box<dyn Decoder>>) {
        if let Some(old) = old {
            // If the control side is gone the decoder is dropped right here.
            let _ = self.garbage.send(old);
        }
    }

    fn drain_commands(&mut self) {
        while let Ok(cmd) = self.commands.try_recv() {
            match cmd {
                Command::Load(mut dec, generation) => {
                    dec.set_looping(self.looping);
                    dec.set_stereo_separation(self.separation);
                    dec.set_interpolation(self.interpolation);
                    let old = self.decoder.replace(dec);
                    self.retire(old);
                    self.generation = generation;
                    self.state = PlayState::Stopped;
                    self.pending_seek = None;
                    self.fade = 0.0;
                }
                Command::Unload => {
                    let old = self.decoder.take();
                    self.retire(old);
                    self.state = PlayState::Stopped;
                    self.pending_seek = None;
                    self.fade = 0.0;
                }
                Command::Play => {
                    if let Some(dec) = self.decoder.as_mut() {
                        if let Some(t) = self.pending_seek.take() {
                            dec.seek(t);
                            self.fade = 0.0;
                        }
                        self.state = PlayState::Playing;
                    }
                }
                Command::Pause => {
                    if self.state == PlayState::Playing {
                        self.state = PlayState::Paused;
                    }
                }
                Command::Stop => {
                    if let Some(dec) = self.decoder.as_mut() {
                        self.state = PlayState::Stopped;
                        if self.fade > 0.0 {
                            self.pending_seek = Some(0.0);
                        } else {
                            dec.seek(0.0);
                        }
                    }
                }
                Command::Seek(t) => {
                    if let Some(dec) = self.decoder.as_mut() {
                        self.pending_seek = None;
                        dec.seek(t.max(0.0));
                    }
                }
                Command::Volume(v) => self.volume_target = v,
                Command::Looping(on) => {
                    self.looping = on;
                    if let Some(dec) = self.decoder.as_mut() {
                        dec.set_looping(on);
                    }
                }
                Command::StereoSeparation(pct) => {
                    self.separation = pct;
                    if let Some(dec) = self.decoder.as_mut() {
                        dec.set_stereo_separation(pct);
                    }
                }
                Command::Interpolation(mode) => {
                    self.interpolation = mode;
                    if let Some(dec) = self.decoder.as_mut() {
                        dec.set_interpolation(mode);
                    }
                }
                Command::Subsong(index) => {
                    if let Some(dec) = self.decoder.as_mut() {
                        self.pending_seek = None;
                        dec.select_subsong(index);
                        self.info_dirty = true;
                    }
                }
            }
        }
    }

    fn process_chunk(&mut self, out: &mut [f32], block_peak: &mut [f32; 2]) {
        let frames = out.len() / 2;
        let playing = self.state == PlayState::Playing;
        let Some(dec) = self.decoder.as_mut() else {
            out.fill(0.0);
            self.volume = self.volume_target;
            return;
        };
        if !playing && self.fade <= 0.0 {
            out.fill(0.0);
            // Nothing audible: no need to ramp.
            self.volume = self.volume_target;
            if let Some(t) = self.pending_seek.take() {
                dec.seek(t);
            }
            return;
        }

        let scratch = &mut self.scratch[..frames * 2];
        let got = dec.render(scratch).min(frames);
        scratch[got * 2..].fill(0.0);

        let fade_step = 1.0 / (self.sample_rate as f32 * FADE_SECS);
        let vol_step = 1.0 / (self.sample_rate as f32 * VOLUME_RAMP_SECS);
        let fade_target = if playing { 1.0 } else { 0.0 };
        for (dst, src) in out.chunks_exact_mut(2).zip(scratch.chunks_exact(2)) {
            self.fade = approach(self.fade, fade_target, fade_step);
            self.volume = approach(self.volume, self.volume_target, vol_step);
            let gain = self.fade * self.volume;
            let (l, r) = (src[0] * gain, src[1] * gain);
            dst[0] = l;
            dst[1] = r;
            block_peak[0] = block_peak[0].max(l.abs());
            block_peak[1] = block_peak[1].max(r.abs());
            self.scope[self.scope_pos] = (l + r) * 0.5;
            self.scope_pos = (self.scope_pos + 1) % SCOPE_LEN;
        }

        if got < frames && playing {
            // Natural end of track: rewind so Play restarts it, and tell the
            // control side exactly once (keyed by generation).
            dec.seek(0.0);
            self.state = PlayState::Stopped;
            self.fade = 0.0;
            self.pending_seek = None;
            self.shared.finished_generation.store(self.generation, Ordering::Release);
        } else if !playing && self.fade <= 0.0 {
            if let Some(t) = self.pending_seek.take() {
                dec.seek(t);
            }
        }
    }

    fn publish(&mut self) {
        // Skipping an update when the UI holds the lock is fine: the next
        // block (a few ms later) will carry fresher data anyway.
        let Ok(mut p) = self.shared.published.try_lock() else { return };
        p.state = self.state;
        p.generation = self.generation;
        p.peak = self.peak;
        match self.decoder.as_ref() {
            Some(dec) => {
                p.position = dec.position();
                if self.info_dirty {
                    p.info = Some(dec.info().clone());
                    self.info_dirty = false;
                }
            }
            None => p.position = Position::default(),
        }
        let (newer, older) = self.scope.split_at(self.scope_pos);
        p.scope[..older.len()].copy_from_slice(older);
        p.scope[older.len()..].copy_from_slice(newer);
    }
}

fn approach(current: f32, target: f32, step: f32) -> f32 {
    if current < target {
        (current + step).min(target)
    } else {
        (current - step).max(target)
    }
}
