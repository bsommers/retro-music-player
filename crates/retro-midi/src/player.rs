//! The MIDI [`Decoder`]: a sample-accurate sequencer driving `rustysynth`.

use std::sync::Arc;

use retro_audio::{DecodeError, Decoder, Position, TrackInfo};
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};

use crate::song::{Event, Song};

/// Frames rendered per synthesizer call; also the size of the scratch buffers.
const CHUNK: usize = 1024;
const CHANNELS: usize = 16;
/// Time constant of the per-channel level meters, in seconds.
const METER_DECAY_SECS: f32 = 0.3;

/// Sequencer-side picture of what each channel is doing, used only for the
/// UI meters. The synthesizer keeps its own (authoritative) state.
struct ChannelMeters {
    /// Velocity of each held key, 0 when up.
    held: Box<[[u8; 128]; CHANNELS]>,
    held_count: [u16; CHANNELS],
    volume: [u8; CHANNELS],
    expression: [u8; CHANNELS],
    /// Decaying peak, 0.0..=1.0.
    level: [f32; CHANNELS],
}

impl ChannelMeters {
    fn new() -> Self {
        Self {
            held: Box::new([[0; 128]; CHANNELS]),
            held_count: [0; CHANNELS],
            volume: [100; CHANNELS],
            expression: [127; CHANNELS],
            level: [0.0; CHANNELS],
        }
    }

    fn reset(&mut self) {
        *self = Self::new();
    }

    fn gain(&self, ch: usize) -> f32 {
        (self.volume[ch] as f32 / 127.0) * (self.expression[ch] as f32 / 127.0)
    }

    fn release(&mut self, ch: usize, key: usize) {
        if self.held[ch][key] != 0 {
            self.held[ch][key] = 0;
            self.held_count[ch] -= 1;
        }
    }

    fn release_all(&mut self, ch: usize) {
        self.held[ch] = [0; 128];
        self.held_count[ch] = 0;
    }

    fn observe(&mut self, e: &Event) {
        let ch = e.channel as usize & 0x0F;
        let key = e.data1 as usize & 0x7F;
        match (e.command, e.data1) {
            (0x90, _) if e.data2 > 0 => {
                if self.held[ch][key] == 0 {
                    self.held_count[ch] += 1;
                }
                self.held[ch][key] = e.data2;
                let hit = (e.data2 as f32 / 127.0) * self.gain(ch);
                self.level[ch] = self.level[ch].max(hit);
            }
            (0x80 | 0x90, _) => self.release(ch, key),
            (0xB0, 0x07) => self.volume[ch] = e.data2,
            (0xB0, 0x0B) => self.expression[ch] = e.data2,
            (0xB0, 0x78 | 0x7B) => self.release_all(ch),
            (0xB0, 0x79) => self.expression[ch] = 127,
            _ => {}
        }
    }

    fn decay(&mut self, frames: usize, sample_rate: u32) {
        let factor = (-(frames as f32) / (sample_rate as f32 * METER_DECAY_SECS)).exp();
        for level in &mut self.level {
            *level *= factor;
        }
    }

    /// Current meter value: the decaying hit, held up by sustained notes.
    fn value(&self, ch: usize) -> f32 {
        let sustain = if self.held_count[ch] > 0 { 0.35 * self.gain(ch) } else { 0.0 };
        self.level[ch].max(sustain).clamp(0.0, 1.0)
    }
}

pub(crate) struct MidiDecoder {
    info: TrackInfo,
    sample_rate: u32,
    synth: Synthesizer,
    events: Vec<Event>,
    /// Index of the next event to dispatch.
    next: usize,
    /// Frames rendered since the start of the song.
    pos: u64,
    total_frames: u64,
    looping: bool,
    /// Whether notes left hanging after the final event were released.
    tail_released: bool,
    /// Side-channel gain: 0.0 mono, 1.0 as synthesised, 2.0 widest.
    separation: f32,
    left: Vec<f32>,
    right: Vec<f32>,
    meters: ChannelMeters,
}

impl MidiDecoder {
    pub fn new(song: Song, soundfont: Arc<SoundFont>, sample_rate: u32) -> Result<Self, DecodeError> {
        let mut settings = SynthesizerSettings::new(sample_rate as i32);
        // Layered presets use two voices per note.
        settings.maximum_polyphony = 128;
        let synth = Synthesizer::new(&soundfont, &settings)
            .map_err(|e| DecodeError(format!("cannot start MIDI synthesizer: {e}")))?;
        Ok(Self {
            info: song.info,
            sample_rate,
            synth,
            events: song.events,
            next: 0,
            pos: 0,
            total_frames: song.total_frames,
            looping: false,
            tail_released: false,
            separation: 1.0,
            left: vec![0.0; CHUNK],
            right: vec![0.0; CHUNK],
            meters: ChannelMeters::new(),
        })
    }

    fn send(&mut self, e: Event) {
        self.synth.process_midi_message(
            e.channel as i32,
            e.command as i32,
            e.data1 as i32,
            e.data2 as i32,
        );
        self.meters.observe(&e);
    }

    /// Silence everything and move to `frame`, restoring the controller,
    /// program and pitch-bend state the song would have there. Notes that
    /// started before `frame` are not re-triggered.
    fn jump_to(&mut self, frame: u64) {
        let frame = frame.min(self.total_frames);
        self.synth.reset();
        self.meters.reset();
        self.next = self.events.partition_point(|e| e.frame < frame);
        for i in 0..self.next {
            let e = self.events[i];
            if !e.is_note() {
                self.send(e);
            }
        }
        self.pos = frame;
        self.tail_released = false;
    }

    /// Dispatch every event due at or before the current position.
    fn dispatch_due(&mut self) {
        while self.next < self.events.len() && self.events[self.next].frame <= self.pos {
            let e = self.events[self.next];
            self.next += 1;
            self.send(e);
        }
        if self.next == self.events.len() && !self.tail_released {
            // Files that never send their final note-offs would otherwise
            // drone through the tail.
            self.synth.note_off_all(false);
            for ch in 0..CHANNELS {
                self.meters.release_all(ch);
            }
            self.tail_released = true;
        }
    }
}

impl Decoder for MidiDecoder {
    fn info(&self) -> &TrackInfo {
        &self.info
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn render(&mut self, out: &mut [f32]) -> usize {
        let wanted = out.len() / 2;
        let mut written = 0;

        while written < wanted {
            if self.pos >= self.total_frames {
                if !self.looping {
                    break;
                }
                self.jump_to(0);
            }
            self.dispatch_due();

            let boundary = match self.events.get(self.next) {
                Some(e) => e.frame.min(self.total_frames),
                None => self.total_frames,
            };
            let n = ((boundary - self.pos) as usize).min(wanted - written).min(CHUNK);
            if n == 0 {
                // Only reachable for events at or past the end of the song.
                self.next = self.events.len();
                continue;
            }

            self.synth.render(&mut self.left[..n], &mut self.right[..n]);
            let dst = &mut out[written * 2..(written + n) * 2];
            for i in 0..n {
                let (l, r) = (self.left[i], self.right[i]);
                let mid = (l + r) * 0.5;
                let side = (l - r) * 0.5 * self.separation;
                dst[i * 2] = (mid + side).clamp(-1.0, 1.0);
                dst[i * 2 + 1] = (mid - side).clamp(-1.0, 1.0);
            }

            self.meters.decay(n, self.sample_rate);
            self.pos += n as u64;
            written += n;
        }
        written
    }

    fn seek(&mut self, seconds: f64) {
        let seconds = if seconds.is_finite() { seconds.max(0.0) } else { 0.0 };
        self.jump_to((seconds * self.sample_rate as f64).round() as u64);
    }

    fn position(&self) -> Position {
        let levels: Vec<f32> = (0..CHANNELS).map(|ch| self.meters.value(ch)).collect();
        Position {
            seconds: self.pos as f64 / self.sample_rate as f64,
            subsong: 0,
            order: None,
            pattern: None,
            row: None,
            active_channels: levels.iter().filter(|l| **l > 0.02).count() as u32,
            channel_levels: levels,
        }
    }

    fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
    }

    fn select_subsong(&mut self, index: usize) {
        if index == 0 {
            self.jump_to(0);
        }
    }

    fn set_stereo_separation(&mut self, percent: u32) {
        self.separation = percent.min(200) as f32 / 100.0;
    }
}
