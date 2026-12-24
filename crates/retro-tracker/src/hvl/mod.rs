//! AHX (`THX`) and HivelyTracker (`HVL`) modules.
//!
//! libopenmpt does not play these, so they get their own replayer (see
//! [`replay`]). The replayer synthesises directly at the output rate, so no
//! resampling is involved.

mod replay;

use retro_audio::{DecodeError, Decoder, Position, TrackInfo};

use replay::{Cursor, Tune};

pub use replay::{is_ahx, is_hvl};

/// Give up looking for the end of a song after this much play time; such a
/// tune reports an unknown duration and simply plays on.
const MAX_SCAN_SECONDS: u64 = 30 * 60;
/// Distance between seek keyframes.
const KEYFRAME_SECONDS: u64 = 10;

/// What one pass over a subsong learned about it.
struct Timeline {
    /// Tick count at which the song ends (loops); `None` if no end was found.
    end_tick: Option<u64>,
    /// Tick at which each song position was first entered.
    first_seen: Vec<Option<u64>>,
    /// Replay state every `KEYFRAME_SECONDS`, ascending by tick.
    keyframes: Vec<(u64, Cursor)>,
}

pub struct HvlDecoder {
    tune: Tune,
    sample_rate: u32,
    info: TrackInfo,
    timeline: Timeline,
    looping: bool,
    /// 0.0 = mono, 1.0 = as authored, 2.0 = widest.
    separation: f32,
    /// Audio of the current tick not yet handed out (interleaved `i16`).
    pending: Vec<i16>,
    pending_at: usize,
    ticks_played: u64,
    /// The song-end flag was raised but the jump back has not happened yet.
    end_flagged: bool,
    ended: bool,
}

impl HvlDecoder {
    pub fn open(bytes: &[u8], sample_rate: u32) -> Result<Self, DecodeError> {
        if !(8_000..=384_000).contains(&sample_rate) {
            return Err(DecodeError(format!("unsupported sample rate {sample_rate}")));
        }
        let tune = Tune::load(bytes, sample_rate)
            .map_err(|e| DecodeError(format!("cannot load AHX/HVL module: {e}")))?;

        let format = if tune.is_hvl() {
            format!("HivelyTracker (HVL), {} channels", tune.channels())
        } else {
            format!("AHX v{} (Abyss' Highest eXperience)", if bytes[3] == 0 { 1 } else { 2 })
        };
        let subsongs = (0..tune.song_count())
            .map(|i| if i == 0 { "Main song".to_owned() } else { format!("Subsong {i}") })
            .collect();
        let message = tune
            .instrument_names()
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let info = TrackInfo {
            title: tune.name().to_owned(),
            artist: String::new(),
            format,
            duration_secs: 0.0,
            channels: tune.channels() as u32,
            subsongs,
            message,
        };

        let mut decoder = Self {
            tune,
            sample_rate,
            info,
            timeline: Timeline { end_tick: None, first_seen: Vec::new(), keyframes: Vec::new() },
            looping: false,
            separation: 1.0,
            pending: Vec::new(),
            pending_at: 0,
            ticks_played: 0,
            end_flagged: false,
            ended: false,
        };
        decoder.restart_subsong(0);
        Ok(decoder)
    }

    /// Selects `index`, measures it and leaves playback at its start.
    fn restart_subsong(&mut self, index: usize) {
        self.tune.init_subsong(index);
        self.timeline = self.scan();
        self.info.duration_secs = self
            .timeline
            .end_tick
            .map_or(0.0, |ticks| ticks as f64 / f64::from(self.tune.ticks_per_second()));
        self.tune.init_subsong(index);
        self.reset_playback(0);
    }

    fn reset_playback(&mut self, tick: u64) {
        self.pending.clear();
        self.pending_at = 0;
        self.ticks_played = tick;
        self.end_flagged = false;
        self.ended = false;
    }

    /// Advances one tick; returns true if that tick completed the song
    /// (i.e. the next tick starts the loop).
    fn step_song_end(tune: &mut Tune, end_flagged: &mut bool) -> bool {
        if tune.song_end_reached() {
            tune.clear_song_end();
            *end_flagged = true;
        }
        // The flag is raised when the row containing a backwards jump
        // starts; the song is only over once that jump is taken. A zero
        // tempo ("F00") stops the replayer for good, so it ends at once.
        if *end_flagged && (tune.position_changed() || tune.tempo() == 0) {
            *end_flagged = false;
            return true;
        }
        false
    }

    /// Plays the current subsong silently from its start to find its
    /// length, when each position starts, and seek keyframes.
    fn scan(&mut self) -> Timeline {
        let tps = u64::from(self.tune.ticks_per_second());
        let max_ticks = MAX_SCAN_SECONDS * tps;
        let keyframe_every = KEYFRAME_SECONDS * tps;

        let mut timeline = Timeline {
            end_tick: None,
            first_seen: vec![None; self.tune.position_count() as usize],
            keyframes: Vec::new(),
        };
        let mut end_flagged = false;
        let note_position = |timeline: &mut Timeline, tune: &Tune, tick: u64| {
            if let Some(slot) = timeline.first_seen.get_mut(tune.position() as usize) {
                slot.get_or_insert(tick);
            }
        };
        note_position(&mut timeline, &self.tune, 0);

        for tick in 0..max_ticks {
            if tick % keyframe_every == 0 {
                timeline.keyframes.push((tick, self.tune.cursor()));
            }
            self.tune.tick();
            if Self::step_song_end(&mut self.tune, &mut end_flagged) {
                timeline.end_tick = Some(tick + 1);
                break;
            }
            if self.tune.position_changed() {
                note_position(&mut timeline, &self.tune, tick + 1);
            }
        }
        timeline
    }

    /// Runs one tick and queues its audio. Returns false at the end of a
    /// non-looping song.
    fn next_tick(&mut self) -> bool {
        if self.ended {
            return false;
        }
        self.pending.clear();
        self.pending_at = 0;
        self.tune.tick_and_mix(&mut self.pending);
        self.ticks_played += 1;

        if Self::step_song_end(&mut self.tune, &mut self.end_flagged) {
            if !self.looping {
                self.ended = true;
            } else if self.tune.tempo() == 0 {
                // Halted by a zero tempo: looping means starting over.
                self.tune.init_subsong(self.tune.subsong());
                self.ticks_played = 0;
            } else {
                // Report time as if the loop start had been reached the
                // first time round.
                self.ticks_played = self
                    .timeline
                    .first_seen
                    .get(self.tune.position() as usize)
                    .copied()
                    .flatten()
                    .unwrap_or(0);
            }
        }
        true
    }
}

impl Decoder for HvlDecoder {
    fn info(&self) -> &TrackInfo {
        &self.info
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn render(&mut self, out: &mut [f32]) -> usize {
        let frames = out.len() / 2;
        let mut written = 0;
        while written < frames {
            if self.pending_at >= self.pending.len() && !self.next_tick() {
                break;
            }
            let available = (self.pending.len() - self.pending_at) / 2;
            let count = available.min(frames - written);
            let source = &self.pending[self.pending_at..self.pending_at + count * 2];
            let target = &mut out[written * 2..(written + count) * 2];
            for (dst, src) in target.chunks_exact_mut(2).zip(source.chunks_exact(2)) {
                let left = f32::from(src[0]) / 32768.0;
                let right = f32::from(src[1]) / 32768.0;
                if self.separation == 1.0 {
                    dst[0] = left;
                    dst[1] = right;
                } else {
                    let mid = (left + right) * 0.5;
                    let side = (left - right) * 0.5 * self.separation;
                    dst[0] = (mid + side).clamp(-1.0, 1.0);
                    dst[1] = (mid - side).clamp(-1.0, 1.0);
                }
            }
            self.pending_at += count * 2;
            written += count;
        }
        written
    }

    fn seek(&mut self, seconds: f64) {
        let tps = f64::from(self.tune.ticks_per_second());
        let mut target = if seconds.is_finite() { (seconds.max(0.0) * tps) as u64 } else { 0 };
        if let Some(end) = self.timeline.end_tick {
            target = target.min(end.saturating_sub(1));
        }
        target = target.min(MAX_SCAN_SECONDS * tps as u64);

        // Jump to the last keyframe at or before the target, then tick
        // silently for the remainder (at most one keyframe interval).
        let keyframe = self.timeline.keyframes.iter().rev().find(|(tick, _)| *tick <= target);
        let mut tick = match keyframe {
            Some((tick, cursor)) => {
                self.tune.restore(cursor.clone());
                *tick
            }
            None => {
                self.tune.init_subsong(self.tune.subsong());
                0
            }
        };
        let mut end_flagged = false;
        while tick < target {
            self.tune.tick();
            Self::step_song_end(&mut self.tune, &mut end_flagged);
            tick += 1;
        }
        self.reset_playback(target);
        self.end_flagged = end_flagged;
    }

    fn position(&self) -> Position {
        let channels = self.tune.channels();
        let levels: Vec<f32> = (0..channels)
            .map(|ch| (f32::from(self.tune.voice_volume(ch)) / 64.0).clamp(0.0, 1.0))
            .collect();
        // Subtract what is rendered but not yet handed out, so the clock
        // does not run a tick ahead of the audio.
        let frames_per_tick = self.tune.frames_per_tick() as f64;
        let unplayed = ((self.pending.len() - self.pending_at) / 2) as f64 / frames_per_tick;
        let ticks = (self.ticks_played as f64 - unplayed).max(0.0);
        Position {
            seconds: ticks / f64::from(self.tune.ticks_per_second()),
            subsong: self.tune.subsong(),
            order: Some((self.tune.position(), self.tune.position_count())),
            // AHX has no shared patterns: every channel plays its own track.
            pattern: None,
            row: Some((self.tune.row(), self.tune.track_length())),
            active_channels: levels.iter().filter(|&&level| level > 0.0).count() as u32,
            channel_levels: levels,
        }
    }

    fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
        if looping && self.ended {
            // The replayer is already positioned at the loop start.
            self.ended = false;
        }
    }

    fn select_subsong(&mut self, index: usize) {
        if index < self.tune.song_count() {
            self.restart_subsong(index);
        }
    }

    fn set_stereo_separation(&mut self, percent: u32) {
        self.separation = percent.min(200) as f32 / 100.0;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Builds a small but complete AHX (version 1) module: one square-wave
    /// instrument playing an arpeggio on channel 0 over two positions.
    pub(crate) fn sample_ahx() -> Vec<u8> {
        const TRACK_LEN: usize = 16;
        let mut f = vec![b'T', b'H', b'X', 1];
        f.extend_from_slice(&[0, 0]); // name table offset, patched below
        f.extend_from_slice(&[0x00, 2]); // flags | 2 positions; track 0 is stored
        f.extend_from_slice(&[0, 0]); // restart position
        f.push(TRACK_LEN as u8);
        f.push(1); // highest track number -> tracks 0 and 1
        f.push(1); // instruments
        f.push(1); // subsongs
        f.extend_from_slice(&[0, 1]); // subsong 1 starts at position 1

        // Positions: channel 0 plays track 1, the rest the empty track 0.
        for transpose in [0i8, 3] {
            f.extend_from_slice(&[1, transpose as u8, 0, 0, 0, 0, 0, 0]);
        }
        // Track 0: empty rows.
        f.extend_from_slice(&[0; TRACK_LEN * 3]);
        // Track 1: a note with instrument 1 every fourth row.
        for row in 0..TRACK_LEN {
            let (note, instrument) = if row % 4 == 0 { (13 + row as u8, 1u8) } else { (0, 0) };
            f.push((note << 2) | (instrument >> 4));
            f.push(instrument << 4);
            f.push(0);
        }
        // Instrument 1.
        let mut ins = [0u8; 22];
        ins[0] = 64; // volume
        ins[1] = 5; // filter speed 0, wave length 5
        ins[2] = 1; // attack frames
        ins[3] = 64; // attack volume
        ins[4] = 4; // decay frames
        ins[5] = 48; // decay volume
        ins[6] = 20; // sustain frames
        ins[7] = 10; // release frames
        ins[8] = 0; // release volume
        ins[16] = 0x10; // square lower limit
        ins[17] = 0x30; // square upper limit
        ins[18] = 1; // square speed
        ins[20] = 1; // playlist speed
        ins[21] = 1; // playlist length
        f.extend_from_slice(&ins);
        // Playlist entry: waveform 3 (square), fx0 = 3 (init square) with
        // param 0x20, note 1, not fixed.
        f.extend_from_slice(&[(3 << 2) | (3 >> 1), ((3 & 1) << 7) | 1, 0x20, 0]);

        let names = f.len() as u16;
        f[4..6].copy_from_slice(&names.to_be_bytes());
        f.extend_from_slice(b"retro test tune\0square lead\0");
        f
    }

    fn peak(samples: &[f32]) -> f32 {
        samples.iter().fold(0.0f32, |m, s| m.max(s.abs()))
    }

    #[test]
    fn ahx_metadata_and_duration() {
        let d = HvlDecoder::open(&sample_ahx(), 44_100).unwrap();
        let info = d.info();
        assert_eq!(info.title, "retro test tune");
        assert_eq!(info.message, "square lead");
        assert_eq!(info.channels, 4);
        assert_eq!(info.subsongs.len(), 2);
        assert!(info.format.starts_with("AHX v2"));
        // 2 positions * 16 rows * 6 ticks at 50 Hz.
        assert!((info.duration_secs - 3.84).abs() < 1e-9, "{}", info.duration_secs);
    }

    #[test]
    fn ahx_renders_non_silent_audio_and_ends() {
        let mut d = HvlDecoder::open(&sample_ahx(), 44_100).unwrap();
        let mut buf = vec![0.0f32; 2 * 44_100];
        assert_eq!(d.render(&mut buf), 44_100);
        assert!(peak(&buf) > 0.05, "peak {}", peak(&buf));
        let position = d.position();
        assert_eq!(position.order, Some((0, 2)));
        assert!(position.row.unwrap().0 > 0);
        assert_eq!(position.row.unwrap().1, 16);
        assert!((position.seconds - 1.0).abs() < 0.03, "{}", position.seconds);
        assert_eq!(position.channel_levels.len(), 4);

        let mut total = 44_100;
        loop {
            let n = d.render(&mut buf);
            total += n;
            if n < 44_100 {
                break;
            }
        }
        assert_eq!(total, 192 * 882);
        assert_eq!(d.render(&mut buf), 0);
    }

    #[test]
    fn ahx_looping_never_ends_and_wraps_clock() {
        let mut d = HvlDecoder::open(&sample_ahx(), 48_000).unwrap();
        d.set_looping(true);
        let mut buf = vec![0.0f32; 2 * 48_000];
        for _ in 0..10 {
            assert_eq!(d.render(&mut buf), 48_000);
        }
        assert!(d.position().seconds < 3.84);
        assert!(peak(&buf) > 0.05);
    }

    #[test]
    fn ahx_seek_matches_linear_playback() {
        let bytes = sample_ahx();
        let mut linear = HvlDecoder::open(&bytes, 44_100).unwrap();
        let mut skip = vec![0.0f32; 2 * 882 * 100];
        linear.render(&mut skip);

        let mut seeked = HvlDecoder::open(&bytes, 44_100).unwrap();
        seeked.seek(2.0);
        assert!((seeked.position().seconds - 2.0).abs() < 1e-9);
        assert_eq!(seeked.position().order, linear.position().order);
        assert_eq!(seeked.position().row, linear.position().row);

        // Song state is identical; only oscillator phase may differ, so
        // compare loudness rather than samples.
        let mut a = vec![0.0f32; 2 * 8820];
        let mut b = vec![0.0f32; 2 * 8820];
        linear.render(&mut a);
        seeked.render(&mut b);
        assert!(peak(&b) > 0.05);
        assert!((peak(&a) - peak(&b)).abs() < 0.1);

        seeked.seek(1e9);
        assert!(seeked.position().seconds < 3.84);
        seeked.seek(f64::NAN);
        assert_eq!(seeked.position().seconds, 0.0);
    }

    #[test]
    fn ahx_separation_zero_is_mono_and_default_is_stereo() {
        let bytes = sample_ahx();
        let mut stereo = HvlDecoder::open(&bytes, 44_100).unwrap();
        let mut buf = vec![0.0f32; 2 * 22_050];
        stereo.render(&mut buf);
        // Channel 0 is hard left on the Amiga.
        assert!(buf.chunks_exact(2).any(|f| f[0] != f[1]));

        let mut mono = HvlDecoder::open(&bytes, 44_100).unwrap();
        mono.set_stereo_separation(0);
        mono.render(&mut buf);
        assert!(peak(&buf) > 0.02);
        assert!(buf.chunks_exact(2).all(|f| f[0] == f[1]));
    }

    #[test]
    fn ahx_subsong_starts_at_its_position() {
        let mut d = HvlDecoder::open(&sample_ahx(), 44_100).unwrap();
        d.select_subsong(1);
        assert_eq!(d.position().subsong, 1);
        assert_eq!(d.position().order, Some((1, 2)));
        assert!((d.info().duration_secs - 1.92).abs() < 1e-9);
        d.select_subsong(7); // out of range: ignored
        assert_eq!(d.position().subsong, 1);
        let mut buf = vec![0.0f32; 2 * 22_050];
        d.render(&mut buf);
        assert!(peak(&buf) > 0.05);
    }

    #[test]
    fn rejects_garbage_and_truncation() {
        assert!(HvlDecoder::open(b"THX", 44_100).is_err());
        assert!(HvlDecoder::open(b"not a module at all", 44_100).is_err());
        let bytes = sample_ahx();
        // Cutting anywhere inside the structural data must fail cleanly.
        let structural = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
        for len in 4..structural {
            assert!(HvlDecoder::open(&bytes[..len], 44_100).is_err(), "len {len}");
        }
        assert!(HvlDecoder::open(&bytes, 100).is_err());
    }

    /// Hostile input must never panic or read out of bounds: mutate the
    /// sample tune and feed random bodies behind valid headers.
    #[test]
    fn corrupt_modules_do_not_panic() {
        let base = sample_ahx();
        let mut rng = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        let mut buf = vec![0.0f32; 2 * 4096];
        for round in 0..160 {
            let mut bytes = if round % 2 == 0 {
                let mut b = base.clone();
                for _ in 0..1 + next() % 8 {
                    let at = 3 + (next() as usize) % (b.len() - 3);
                    b[at] = next() as u8;
                }
                b
            } else {
                let mut b: Vec<u8> = (0..2048).map(|_| next() as u8).collect();
                let hvl = round % 4 == 1;
                b[..3].copy_from_slice(if hvl { b"HVL" } else { b"THX" });
                b[3] = (next() % 2) as u8;
                b[6] &= 0xe0; // keep the position count small enough to fit
                b[7] = 1 + (next() % 8) as u8;
                if hvl {
                    b[8] &= 0x33; // at most 16 channels
                }
                b[10] = 1 + (next() % 64) as u8;
                b[11] = (next() % 4) as u8;
                b[12] = (next() % 4) as u8;
                b[13] = (next() % 4) as u8;
                b
            };
            bytes.extend_from_slice(&[0; 4]);
            if let Ok(mut d) = HvlDecoder::open(&bytes, 22_050) {
                d.set_looping(round % 3 == 0);
                for _ in 0..8 {
                    d.render(&mut buf);
                }
                d.seek(1.5);
                d.render(&mut buf);
                let count = d.info().subsongs.len();
                d.select_subsong(count - 1);
                d.render(&mut buf);
                assert!(buf.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
            }
        }
    }
}
