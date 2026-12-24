//! Hermetic playback tests: every MIDI file is assembled in code and
//! rendered through the built-in SoundFont.

use std::io::Cursor;

use retro_audio::Decoder;
use retro_midi::{builtin_soundfont, builtin_soundfont_bytes, open, SoundFont};
use rustysynth::{Synthesizer, SynthesizerSettings};

const RATE: u32 = 44_100;
/// Ticks per quarter note used by all test files.
const TPQ: u16 = 480;

/// MIDI variable-length quantity.
fn vlq(mut value: u32) -> Vec<u8> {
    let mut bytes = vec![(value & 0x7F) as u8];
    value >>= 7;
    while value > 0 {
        bytes.push((value & 0x7F) as u8 | 0x80);
        value >>= 7;
    }
    bytes.reverse();
    bytes
}

/// Builds one MTrk chunk from (delta ticks, event bytes) pairs.
#[derive(Default)]
struct Track(Vec<u8>);

impl Track {
    fn ev(mut self, delta: u32, bytes: &[u8]) -> Self {
        self.0.extend(vlq(delta));
        self.0.extend_from_slice(bytes);
        self
    }

    fn meta(self, delta: u32, kind: u8, data: &[u8]) -> Self {
        let mut bytes = vec![0xFF, kind];
        bytes.extend(vlq(data.len() as u32));
        bytes.extend_from_slice(data);
        self.ev(delta, &bytes)
    }

    fn tempo(self, delta: u32, bpm: u32) -> Self {
        let us = 60_000_000 / bpm;
        self.meta(delta, 0x51, &us.to_be_bytes()[1..])
    }

    fn finish(self) -> Vec<u8> {
        let body = self.meta(0, 0x2F, &[]).0;
        let mut chunk = b"MTrk".to_vec();
        chunk.extend((body.len() as u32).to_be_bytes());
        chunk.extend(body);
        chunk
    }
}

fn smf(format: u16, division: u16, tracks: Vec<Track>) -> Vec<u8> {
    let mut file = b"MThd".to_vec();
    file.extend(6u32.to_be_bytes());
    file.extend(format.to_be_bytes());
    file.extend((tracks.len() as u16).to_be_bytes());
    file.extend(division.to_be_bytes());
    for track in tracks {
        file.extend(track.finish());
    }
    file
}

/// Format 1 test song, three tracks.
///
/// Conductor: 120 BPM for two beats (1.0 s), then 60 BPM.
/// Lead (channel 1, square lead): a note on beats 0-1 and one on beats 2-3.
/// Drums (channel 10): kick on beat 0, snare on beat 3.
///
/// Timeline: beat 0 = 0.0 s, beat 1 = 0.5 s, beat 2 = 1.0 s, beat 3 = 2.0 s,
/// beat 4 = 3.0 s. The last event (lead note-off) is at beat 4, so the song
/// lasts 3.0 s plus the 1.5 s tail.
fn test_song() -> Vec<u8> {
    let q = TPQ as u32;
    let conductor =
        Track::default().meta(0, 0x03, b"Test Tune").tempo(0, 120).tempo(2 * q, 60);
    let lead = Track::default()
        .meta(0, 0x03, b"Lead")
        .ev(0, &[0xC0, 80])
        .ev(0, &[0xB0, 7, 110])
        .ev(0, &[0x90, 60, 100])
        .ev(q, &[0x80, 60, 0])
        .ev(q, &[0x90, 67, 100])
        .ev(2 * q, &[0x80, 67, 0]);
    let drums = Track::default()
        .ev(0, &[0x99, 36, 120])
        .ev(q / 4, &[0x89, 36, 0])
        .ev(3 * q - q / 4, &[0x99, 38, 120])
        // Running status: note-on with velocity 0 acts as note-off.
        .ev(q / 4, &[38, 0]);
    smf(1, TPQ, vec![conductor, lead, drums])
}

const SONG_SECS: f64 = 3.0 + 1.5;

fn open_song(bytes: &[u8]) -> Box<dyn Decoder> {
    open(bytes, builtin_soundfont(), RATE).expect("test song opens")
}

/// Render `frames` frames, returning the interleaved samples actually produced.
fn render(decoder: &mut dyn Decoder, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; frames * 2];
    let mut done = 0;
    // Odd-sized requests exercise the chunking logic.
    while done < frames {
        let n = (frames - done).min(777);
        let got = decoder.render(&mut out[done * 2..(done + n) * 2]);
        done += got;
        if got < n {
            break;
        }
    }
    out.truncate(done * 2);
    out
}

fn render_all(decoder: &mut dyn Decoder) -> Vec<f32> {
    render(decoder, RATE as usize * 600)
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |m, s| m.max(s.abs()))
}

fn secs(s: f64) -> usize {
    (s * RATE as f64).round() as usize
}

/// Samples of the interleaved buffer between two times.
fn window(samples: &[f32], from: f64, to: f64) -> &[f32] {
    &samples[secs(from) * 2..(secs(to) * 2).min(samples.len())]
}

#[test]
fn builtin_soundfont_parses() {
    let bytes = builtin_soundfont_bytes();
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"sfbk");
    assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize, bytes.len() - 8);
    let font = SoundFont::new(&mut Cursor::new(bytes)).expect("strict parser accepts it");
    assert_eq!(font.get_presets().len(), 129);
}

#[test]
fn every_gm_program_and_drum_key_makes_sound() {
    let font = builtin_soundfont();
    let mut synth = Synthesizer::new(&font, &SynthesizerSettings::new(RATE as i32)).unwrap();
    let mut left = vec![0.0f32; secs(0.6)];
    let mut right = left.clone();

    let (mut loudest, mut quietest) = (0.0f32, 1.0f32);
    for program in 0..128 {
        synth.reset();
        synth.process_midi_message(0, 0xC0, program, 0);
        for key in [36, 60, 84] {
            synth.note_on(0, key, 100);
        }
        // Slow pads and swells need a moment to rise.
        let mut p = 0.0f32;
        for _ in 0..3 {
            synth.render(&mut left, &mut right);
            p = p.max(peak(&left)).max(peak(&right));
        }
        assert!(p > 0.03, "GM program {program} is silent (peak {p})");
        assert!(p < 1.0, "GM program {program} clips (peak {p})");
        loudest = loudest.max(p);
        quietest = quietest.min(p);
    }

    // Programs should be roughly level with each other (within ~20 dB).
    assert!(loudest / quietest < 10.0, "program levels range {quietest}..{loudest}");

    for key in 35..=81 {
        synth.reset();
        synth.note_on(9, key, 110);
        synth.render(&mut left, &mut right);
        let p = peak(&left).max(peak(&right));
        assert!(p > 0.01, "drum key {key} is silent (peak {p})");
    }
}

#[test]
fn reports_metadata() {
    let decoder = open_song(&test_song());
    let info = decoder.info();
    assert_eq!(info.title, "Test Tune");
    assert_eq!(info.format, "Standard MIDI (format 1)");
    assert_eq!(info.channels, 2);
    assert_eq!(info.subsongs.len(), 1);
    assert!(info.message.contains("Lead"));
    assert!((info.duration_secs - SONG_SECS).abs() < 1e-6, "duration {}", info.duration_secs);
    assert_eq!(decoder.sample_rate(), RATE);
}

#[test]
fn renders_non_silent_audio_for_exactly_the_reported_duration() {
    let mut decoder = open_song(&test_song());
    let pcm = render_all(decoder.as_mut());

    let frames = pcm.len() / 2;
    assert!(frames.abs_diff(secs(SONG_SECS)) <= 1, "rendered {frames} frames");
    assert!(pcm.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
    assert!(peak(&pcm) > 0.05, "song is silent");

    // Both stereo channels carry signal.
    assert!(pcm.iter().step_by(2).any(|s| s.abs() > 0.02));
    assert!(pcm.iter().skip(1).step_by(2).any(|s| s.abs() > 0.02));

    // Ended: further renders produce nothing.
    assert_eq!(decoder.render(&mut [0.0; 64]), 0);
}

#[test]
fn tempo_map_places_notes_correctly() {
    let mut decoder = open_song(&test_song());
    let pcm = render_all(decoder.as_mut());

    // First lead note sounds during beat 0-1.
    assert!(peak(window(&pcm, 0.1, 0.45)) > 0.03);
    // Gap between the notes (beat 1-2 = 0.5-1.0 s): the lead has a fast
    // release and the kick is long gone.
    assert!(peak(window(&pcm, 0.85, 0.98)) < 0.01, "gap is not quiet");
    // Second note starts at 1.0 s and, at the slower tempo, lasts until 3.0 s.
    assert!(peak(window(&pcm, 1.1, 1.9)) > 0.03);
    assert!(peak(window(&pcm, 2.5, 2.95)) > 0.03);
    // After the last note-off only the tail remains, decaying to silence.
    assert!(peak(window(&pcm, 4.3, 4.5)) < 0.005, "tail does not decay");
}

#[test]
fn drum_channel_is_audible_on_its_own() {
    let q = TPQ as u32;
    let drums = Track::default()
        .ev(0, &[0x99, 36, 127])
        .ev(q, &[0x99, 38, 127])
        .ev(q, &[0x99, 42, 127])
        .ev(q, &[0x89, 42, 0]);
    let mut decoder = open_song(&smf(0, TPQ, vec![drums]));
    assert_eq!(decoder.info().format, "Standard MIDI (format 0)");
    let pcm = render_all(decoder.as_mut());
    for (name, from) in [("kick", 0.0), ("snare", 0.5), ("hi-hat", 1.0)] {
        let p = peak(window(&pcm, from, from + 0.1));
        assert!(p > 0.03, "{name} is silent (peak {p})");
    }
}

#[test]
fn melodic_channel_is_audible_on_its_own() {
    let q = TPQ as u32;
    let piano = Track::default().ev(0, &[0x90, 64, 100]).ev(q, &[0x80, 64, 0]);
    let mut decoder = open_song(&smf(0, TPQ, vec![piano]));
    let pcm = render_all(decoder.as_mut());
    assert!(peak(window(&pcm, 0.0, 0.4)) > 0.03);
}

#[test]
fn position_tracks_time_and_channel_activity() {
    let mut decoder = open_song(&test_song());
    let start = decoder.position();
    assert_eq!(start.seconds, 0.0);
    assert!(start.order.is_none() && start.pattern.is_none() && start.row.is_none());
    assert_eq!(start.channel_levels.len(), 16);

    render(decoder.as_mut(), secs(0.1));
    let pos = decoder.position();
    assert!((pos.seconds - 0.1).abs() < 0.001);
    assert_eq!(pos.active_channels, 2, "lead and drums are both playing");
    assert!(pos.channel_levels[0] > 0.1 && pos.channel_levels[9] > 0.1);
    assert!(pos.channel_levels[1] == 0.0);

    // In the gap before beat 2 nothing is held and the meters have fallen.
    render(decoder.as_mut(), secs(0.88));
    let pos = decoder.position();
    assert!(pos.channel_levels[0] < 0.2, "lead meter stuck at {}", pos.channel_levels[0]);
}

#[test]
fn seek_lands_at_the_requested_time_with_state_restored() {
    let mut decoder = open_song(&test_song());

    // Into the middle of the second lead note: it started before the seek
    // point, so it must not sound, and nothing else is due until the snare.
    decoder.seek(1.5);
    assert!((decoder.position().seconds - 1.5).abs() < 1e-4);
    let pcm = render(decoder.as_mut(), secs(0.4));
    assert!(peak(&pcm) < 1e-4, "stuck or re-triggered note after seek (peak {})", peak(&pcm));
    assert_eq!(decoder.position().active_channels, 0);

    // Just before the snare at 2.0 s.
    decoder.seek(1.95);
    let pcm = render(decoder.as_mut(), secs(0.3));
    assert!(peak(&pcm[..secs(0.04) * 2]) < 1e-4);
    assert!(peak(&pcm) > 0.03, "snare after seek is silent");

    // Remaining length is measured from the seek point.
    decoder.seek(4.0);
    let rest = render_all(decoder.as_mut());
    assert!((rest.len() / 2).abs_diff(secs(SONG_SECS - 4.0)) <= 1);
}

#[test]
fn seek_restores_program_and_cuts_sounding_notes() {
    let mut decoder = open_song(&test_song());
    // Seeking back while a note sounds must silence it immediately.
    render(decoder.as_mut(), secs(1.3));
    decoder.seek(0.6);
    let pcm = render(decoder.as_mut(), secs(0.3));
    assert!(peak(&pcm) < 1e-4, "note kept sounding across seek");

    // Seek to just before the second note: it must play with the program
    // selected at time zero (a sustained lead, not the default piano decay).
    decoder.seek(0.99);
    let pcm = render(decoder.as_mut(), secs(1.9));
    let early = peak(window(&pcm, 0.1, 0.3));
    let late = peak(window(&pcm, 1.6, 1.8));
    assert!(early > 0.03);
    assert!(late > early * 0.5, "program change was lost on seek ({early} -> {late})");
}

#[test]
fn seek_is_clamped() {
    let mut decoder = open_song(&test_song());
    decoder.seek(-5.0);
    assert_eq!(decoder.position().seconds, 0.0);
    decoder.seek(f64::NAN);
    assert_eq!(decoder.position().seconds, 0.0);
    decoder.seek(1e9);
    assert!((decoder.position().seconds - SONG_SECS).abs() < 1e-3);
    assert_eq!(decoder.render(&mut [0.0; 64]), 0);
}

#[test]
fn looping_never_ends_and_restarts_the_song() {
    let mut decoder = open_song(&test_song());
    decoder.set_looping(true);
    let frames = secs(SONG_SECS * 3.2);
    let pcm = render(decoder.as_mut(), frames);
    assert_eq!(pcm.len() / 2, frames, "looping decoder stopped early");

    // The opening note is heard again in the second and third passes.
    for pass in 1..3 {
        let t = SONG_SECS * pass as f64;
        assert!(peak(window(&pcm, t + 0.1, t + 0.4)) > 0.03, "pass {pass} is silent");
    }
    let pos = decoder.position().seconds;
    assert!(pos > 0.0 && pos < SONG_SECS, "position {pos} did not wrap");

    // Turning looping off lets the current pass finish.
    decoder.set_looping(false);
    let rest = render_all(decoder.as_mut());
    assert!(rest.len() / 2 < secs(SONG_SECS));
}

#[test]
fn stereo_separation_zero_is_mono() {
    let mut decoder = open_song(&test_song());
    decoder.set_stereo_separation(0);
    let pcm = render(decoder.as_mut(), secs(0.5));
    assert!(peak(&pcm) > 0.03);
    assert!((0..pcm.len() / 2).all(|i| (pcm[i * 2] - pcm[i * 2 + 1]).abs() < 1e-6));
}

#[test]
fn smpte_timing_and_rmi_wrapper() {
    // 25 fps, 40 ticks per frame: one tick is exactly one millisecond.
    let division = u16::from_be_bytes([(-25i8) as u8, 40]);
    let track = Track::default().ev(0, &[0x90, 60, 100]).ev(2000, &[0x80, 60, 0]);
    let midi = smf(0, division, vec![track]);
    let decoder = open_song(&midi);
    assert!((decoder.info().duration_secs - 3.5).abs() < 1e-6);

    let mut rmi = b"RIFF".to_vec();
    rmi.extend((midi.len() as u32 + 12).to_le_bytes());
    rmi.extend(b"RMIDdata");
    rmi.extend((midi.len() as u32).to_le_bytes());
    rmi.extend(&midi);
    let mut decoder = open_song(&rmi);
    assert_eq!(decoder.info().format, "RIFF MIDI (format 0)");
    assert!(peak(&render(decoder.as_mut(), secs(0.3))) > 0.03);
}

#[test]
fn hanging_notes_are_released_at_the_end() {
    // An organ note that never gets a note-off.
    let track = Track::default().ev(0, &[0xC0, 16]).ev(0, &[0x90, 60, 100]).ev(480, &[0xB0, 1, 0]);
    let mut decoder = open_song(&smf(0, TPQ, vec![track]));
    let pcm = render_all(decoder.as_mut());
    assert!(peak(window(&pcm, 0.1, 0.4)) > 0.03);
    assert!(peak(window(&pcm, 1.8, 2.0)) < 0.005, "hanging note drones through the tail");
}

#[test]
fn malformed_input_is_an_error_not_a_panic() {
    let font = builtin_soundfont();
    let good = test_song();
    let mut cases: Vec<Vec<u8>> = vec![
        vec![],
        b"MThd".to_vec(),
        b"not a midi file at all".to_vec(),
        b"RIFF\x04\0\0\0RMID".to_vec(),
        vec![0xFF; 256],
        // Valid header, no tracks.
        smf(1, TPQ, vec![]),
        // Valid file without a single note.
        smf(0, TPQ, vec![Track::default().ev(0, &[0xC0, 5])]),
    ];
    // Truncations of a good file must never panic (some still parse).
    for len in (0..good.len()).step_by(7) {
        cases.push(good[..len].to_vec());
    }
    for (i, case) in cases.iter().enumerate() {
        let result = open(case, font.clone(), RATE);
        if i < 7 {
            assert!(result.is_err(), "case {i} should be rejected");
        } else if let Ok(mut decoder) = result {
            render(decoder.as_mut(), secs(0.2));
        }
    }

    // Garbage inside a track body: must not panic either way.
    let mut noisy = good.clone();
    for (i, byte) in noisy.iter_mut().enumerate().skip(22) {
        *byte = byte.wrapping_mul(31).wrapping_add(i as u8);
    }
    if let Ok(mut decoder) = open(&noisy, font.clone(), RATE) {
        render(decoder.as_mut(), secs(0.2));
    }

    // Unsupported sample rates are reported, not panicked on.
    assert!(open(&good, font.clone(), 4_000).is_err());
    assert!(open(&good, font, 0).is_err());
}

#[test]
fn load_soundfont_round_trips_and_reports_errors() {
    let dir = std::env::temp_dir().join(format!("retro-midi-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("builtin.sf2");
    std::fs::write(&path, builtin_soundfont_bytes()).unwrap();
    let font = retro_midi::load_soundfont(&path).expect("exported font loads");
    assert!(peak(&render(open(&test_song(), font, RATE).unwrap().as_mut(), secs(0.3))) > 0.03);

    let bad = dir.join("bad.sf2");
    std::fs::write(&bad, b"nope").unwrap();
    assert!(retro_midi::load_soundfont(&bad).is_err());
    assert!(retro_midi::load_soundfont(&dir.join("missing.sf2")).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}
