use std::f32::consts::TAU;

use retro_audio::{
    peak, render_to_vec, rms, write_wav, Decoder, Engine, EngineError, Interpolation, PlayState,
    Position, TrackInfo, SCOPE_LEN,
};

const RATE: u32 = 48_000;

/// Full-scale 440 Hz sine of a fixed length, with two "subsongs".
struct Sine {
    info: TrackInfo,
    rate: u32,
    frame: u64,
    len: u64,
    looping: bool,
    subsong: usize,
    separation: u32,
    interpolation: Interpolation,
}

impl Sine {
    fn new(rate: u32, seconds: f64) -> Self {
        Self {
            info: TrackInfo {
                title: "sine".into(),
                format: "Test tone".into(),
                duration_secs: seconds,
                channels: 1,
                subsongs: vec!["a".into(), "b".into()],
                ..Default::default()
            },
            rate,
            frame: 0,
            len: (seconds * rate as f64) as u64,
            looping: false,
            subsong: 0,
            separation: 100,
            interpolation: Interpolation::Default,
        }
    }
}

impl Decoder for Sine {
    fn info(&self) -> &TrackInfo {
        &self.info
    }
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn render(&mut self, out: &mut [f32]) -> usize {
        let mut written = 0;
        for frame in out.chunks_exact_mut(2) {
            if self.frame >= self.len {
                if !self.looping {
                    break;
                }
                self.frame = 0;
            }
            let v = (self.frame as f32 * 440.0 * TAU / self.rate as f32).sin();
            frame[0] = v;
            frame[1] = v;
            self.frame += 1;
            written += 1;
        }
        written
    }
    fn seek(&mut self, seconds: f64) {
        self.frame = ((seconds.max(0.0) * self.rate as f64) as u64).min(self.len);
    }
    fn position(&self) -> Position {
        Position {
            seconds: self.frame as f64 / self.rate as f64,
            subsong: self.subsong,
            active_channels: 1,
            // Smuggle the applied settings out so tests can observe them.
            channel_levels: vec![self.separation as f32, self.interpolation as u8 as f32],
            ..Default::default()
        }
    }
    fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
    }
    fn select_subsong(&mut self, index: usize) {
        if index < self.info.subsongs.len() {
            self.subsong = index;
            self.frame = 0;
            self.info.title = format!("sine/{index}");
        }
    }
    fn set_stereo_separation(&mut self, percent: u32) {
        self.separation = percent;
    }
    fn set_interpolation(&mut self, mode: Interpolation) {
        self.interpolation = mode;
    }
}

fn loaded(seconds: f64) -> Engine {
    let e = Engine::null(RATE);
    e.load(Box::new(Sine::new(RATE, seconds))).unwrap();
    e
}

#[test]
fn engine_is_send_and_sync() {
    fn check<T: Send + Sync>() {}
    check::<Engine>();
}

#[test]
fn empty_engine_is_silent_and_stopped() {
    let e = Engine::null(RATE);
    assert!(e.is_null());
    assert_eq!(e.sample_rate(), RATE);
    e.play();
    let out = e.pump(512);
    assert_eq!(out.len(), 1024);
    assert_eq!(peak(&out), 0.0);
    let s = e.status();
    assert_eq!(s.state, PlayState::Stopped);
    assert!(s.info.is_none() && !s.finished && s.error.is_none());
    assert_eq!(s.scope.len(), SCOPE_LEN);
    assert!(!e.take_finished());
}

#[test]
fn rejects_decoder_at_wrong_rate() {
    let e = Engine::null(RATE);
    let err = e.load(Box::new(Sine::new(44_100, 1.0))).unwrap_err();
    assert_eq!(err, EngineError::SampleRateMismatch { engine: RATE, decoder: 44_100 });
    assert!(e.status().info.is_none());
}

#[test]
fn transport_state_machine() {
    let e = loaded(10.0);
    let s = e.status();
    assert_eq!(s.state, PlayState::Stopped);
    assert_eq!(s.info.unwrap().title, "sine");

    // Loaded but not playing: silence, position does not move.
    assert_eq!(peak(&e.pump(1000)), 0.0);
    assert_eq!(e.status().position.seconds, 0.0);

    // Pause while stopped is a no-op.
    e.pause();
    assert_eq!(e.status().state, PlayState::Stopped);

    e.play();
    assert_eq!(e.status().state, PlayState::Playing);
    let out = e.pump(RATE as usize);
    assert!(rms(&out) > 0.5, "rms {}", rms(&out));
    let s = e.status();
    assert!((s.position.seconds - 1.0).abs() < 1e-6);
    assert!(s.peak[0] > 0.9 && s.peak[1] > 0.9);
    assert!(peak(&s.scope) > 0.9);

    e.pause();
    assert_eq!(e.status().state, PlayState::Paused);
    let tail = e.pump(4800);
    // Fade-out: starts audible, ends silent, no hard cut.
    assert!(tail[1].abs() > 0.0 || tail[3].abs() > 0.0);
    assert_eq!(peak(&tail[2400..]), 0.0);
    let paused_at = e.status().position.seconds;
    assert!(paused_at > 1.0 && paused_at < 1.05);
    e.pump(4800);
    assert_eq!(e.status().position.seconds, paused_at, "paused position must hold");

    e.play();
    let resumed = e.pump(4800);
    // Fade-in: first sample is quieter than the unfaded sine would be.
    assert!(resumed[0].abs() < 0.01);
    assert!(peak(&resumed[4000..]) > 0.9);
    assert_eq!(e.status().state, PlayState::Playing);

    e.stop();
    assert_eq!(e.status().state, PlayState::Stopped);
    e.pump(4800);
    assert_eq!(e.status().position.seconds, 0.0, "stop rewinds");
    assert_eq!(peak(&e.pump(256)), 0.0);
    assert!(!e.take_finished(), "stop is not a natural end");

    e.unload();
    let s = e.status();
    assert!(s.info.is_none());
    assert_eq!(s.state, PlayState::Stopped);
    e.play();
    assert_eq!(peak(&e.pump(256)), 0.0);
}

#[test]
fn play_right_after_stop_restarts_from_zero() {
    let e = loaded(10.0);
    e.play();
    e.pump(RATE as usize);
    e.stop();
    e.play(); // before the stop fade has run
    e.pump(480);
    let pos = e.status().position.seconds;
    assert!((pos - 0.01).abs() < 1e-6, "pos {pos}");
}

#[test]
fn finished_fires_exactly_once() {
    let e = loaded(0.5);
    e.play();
    let out = e.pump(RATE as usize);
    // Audio for the first half second, silence after the end.
    assert!(rms(&out[..RATE as usize]) > 0.5);
    assert_eq!(peak(&out[RATE as usize + 2..]), 0.0);

    let s = e.status();
    assert!(s.finished);
    assert_eq!(s.state, PlayState::Stopped);
    assert_eq!(s.position.seconds, 0.0);
    assert!(e.status().finished, "status() only peeks");
    assert!(e.take_finished());
    assert!(!e.take_finished());
    assert!(!e.status().finished);
    e.pump(1000);
    assert!(!e.take_finished());

    // Replaying the same track finishes again.
    e.play();
    e.pump(RATE as usize);
    assert!(e.take_finished());
}

#[test]
fn loading_a_new_track_discards_stale_finished_flag() {
    let e = loaded(0.1);
    e.play();
    e.pump(RATE as usize);
    assert!(e.status().finished);
    e.load(Box::new(Sine::new(RATE, 5.0))).unwrap();
    assert!(!e.status().finished);
    assert!(!e.take_finished());
    assert_eq!(e.status().state, PlayState::Stopped);
}

#[test]
fn looping_never_finishes_and_persists_across_loads() {
    let e = Engine::null(RATE);
    e.set_looping(true);
    assert!(e.status().looping);
    e.load(Box::new(Sine::new(RATE, 0.25))).unwrap();
    e.play();
    let out = e.pump(RATE as usize * 2);
    assert!(rms(&out[RATE as usize * 3..]) > 0.5, "still sounding after 6 loops");
    assert!(!e.take_finished());
    assert_eq!(e.status().state, PlayState::Playing);

    e.set_looping(false);
    e.pump(RATE as usize);
    assert!(e.take_finished());
}

#[test]
fn volume_ramps_instead_of_jumping() {
    let e = loaded(10.0);
    e.play();
    e.pump(4800);
    assert_eq!(e.status().volume, 1.0);

    e.set_volume(0.0);
    let out = e.pump(4800);
    assert!(peak(&out[..200]) > 0.5, "ramp must not cut instantly");
    assert_eq!(peak(&out[4000..]), 0.0, "ramp must reach the target");
    // Per-sample gain never rises during a downward ramp: the envelope of
    // successive 20 ms windows is non-increasing.
    let windows: Vec<f32> = out.chunks(480).map(peak).collect();
    assert!(windows.windows(2).all(|w| w[1] <= w[0] + 1e-6), "{windows:?}");

    e.set_volume(0.5);
    let out = e.pump(9600);
    let settled = peak(&out[9600..]);
    assert!((settled - 0.5).abs() < 0.01, "settled at {settled}");

    e.set_volume(7.0);
    assert_eq!(e.status().volume, 1.0);
    e.set_volume(f32::NAN);
    assert_eq!(e.status().volume, 0.0);
}

#[test]
fn seek_moves_position_while_playing_and_while_stopped() {
    let e = loaded(10.0);
    e.seek(4.0);
    assert!((e.status().position.seconds - 4.0).abs() < 1e-6);
    e.play();
    e.pump(RATE as usize / 2);
    assert!((e.status().position.seconds - 4.5).abs() < 1e-6);
    e.seek(1.0);
    e.pump(RATE as usize / 2);
    assert!((e.status().position.seconds - 1.5).abs() < 1e-6);
    e.seek(-3.0);
    assert_eq!(e.status().position.seconds, 0.0);
    // Seeking past the end ends the track on the next block.
    e.seek(99.0);
    e.pump(64);
    assert!(e.take_finished());
}

#[test]
fn settings_reach_the_decoder_and_survive_a_load() {
    let e = loaded(10.0);
    e.set_stereo_separation(40);
    e.set_interpolation(Interpolation::Sinc);
    let levels = e.status().position.channel_levels;
    assert_eq!(levels, vec![40.0, Interpolation::Sinc as u8 as f32]);

    e.set_stereo_separation(9999);
    assert_eq!(e.status().position.channel_levels[0], 200.0);

    e.load(Box::new(Sine::new(RATE, 3.0))).unwrap();
    e.pump(16);
    let levels = e.status().position.channel_levels;
    assert_eq!(levels, vec![200.0, Interpolation::Sinc as u8 as f32]);
}

#[test]
fn subsong_selection_updates_info_and_position() {
    let e = loaded(10.0);
    e.play();
    e.pump(RATE as usize);
    e.select_subsong(1);
    let s = e.status();
    assert_eq!(s.position.subsong, 1);
    assert_eq!(s.position.seconds, 0.0);
    assert_eq!(s.info.unwrap().title, "sine/1");
    e.select_subsong(42);
    assert_eq!(e.status().position.subsong, 1);
}

#[test]
fn large_pumps_are_chunked_correctly() {
    let e = loaded(10.0);
    e.play();
    let out = e.pump(50_000);
    assert_eq!(out.len(), 100_000);
    assert!((e.status().position.seconds - 50_000.0 / RATE as f64).abs() < 1e-6);
    // No dropouts at internal chunk boundaries once the fade-in is done.
    assert!(out[4000..].chunks(200).all(|c| peak(c) > 0.9));
}

#[test]
fn offline_render_and_levels() {
    let mut d = Sine::new(RATE, 1.0);
    let all = render_to_vec(&mut d, 5.0);
    assert_eq!(all.len(), RATE as usize * 2, "stops at end of track");
    assert!((rms(&all) - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.01);
    assert!((peak(&all) - 1.0).abs() < 0.01);

    let mut d = Sine::new(RATE, 10.0);
    assert_eq!(render_to_vec(&mut d, 0.25).len(), RATE as usize / 2, "stops at the cap");
    let mut d = Sine::new(RATE, 1.0);
    d.set_looping(true);
    assert_eq!(render_to_vec(&mut d, 3.0).len(), RATE as usize * 6, "looping is capped");

    assert_eq!(rms(&[]), 0.0);
    assert_eq!(peak(&[]), 0.0);
    assert_eq!(peak(&[0.1, -0.8, 0.3]), 0.8);
}

#[test]
fn wav_writer_round_trips_header_and_samples() {
    let path = std::env::temp_dir().join(format!("retro-audio-test-{}.wav", std::process::id()));
    let samples = [0.0f32, 1.0, -1.0, 0.5, 2.0, -2.0];
    write_wav(&path, &samples, 44_100).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();

    let u32_at = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
    let u16_at = |o: usize| u16::from_le_bytes(bytes[o..o + 2].try_into().unwrap());
    assert_eq!(bytes.len(), 44 + 12);
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(u32_at(4) as usize, bytes.len() - 8);
    assert_eq!(&bytes[8..16], b"WAVEfmt ");
    assert_eq!(u32_at(16), 16);
    assert_eq!(u16_at(20), 1, "PCM");
    assert_eq!(u16_at(22), 2, "stereo");
    assert_eq!(u32_at(24), 44_100);
    assert_eq!(u32_at(28), 44_100 * 4, "byte rate");
    assert_eq!(u16_at(32), 4, "block align");
    assert_eq!(u16_at(34), 16, "bits");
    assert_eq!(&bytes[36..40], b"data");
    assert_eq!(u32_at(40), 12);
    let pcm: Vec<i16> =
        bytes[44..].chunks(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    assert_eq!(pcm, [0, 32767, -32767, 16384, 32767, -32767], "scaled and clipped");
}

/// Runs against the real sound card when one exists; on headless machines
/// it only checks that the failure is a clean error.
#[test]
fn real_device_opens_or_fails_cleanly() {
    match Engine::new() {
        Ok(e) => {
            assert!(e.sample_rate() >= 8000);
            assert!(!e.is_null());
            assert!(e.pump(16).is_empty());
            e.set_volume(0.0); // stay silent on developer machines
            e.load(Box::new(Sine::new(e.sample_rate(), 0.2))).unwrap();
            e.play();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !e.take_finished() {
                assert!(e.status().error.is_none(), "{:?}", e.status().error);
                assert!(std::time::Instant::now() < deadline, "device never consumed audio");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(e.status().state, PlayState::Stopped);
        }
        Err(EngineError::NoDevice(why)) => assert!(!why.is_empty()),
        Err(other) => panic!("unexpected error: {other}"),
    }
}
