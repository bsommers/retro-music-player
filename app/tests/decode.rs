//! `open_decoder` is the path the GUI and `--render` both use; prove it
//! produces sound for a MIDI file and a tracker module.

mod common;

use retro_audio::render_to_vec;
use retro_midi::builtin_soundfont;
use retro_music_player::player::{self, OpenError};

const RATE: u32 = 44_100;

#[test]
fn midi_renders_non_silent_pcm_with_the_builtin_soundfont() {
    let dir = tempfile::tempdir().unwrap();
    let path = common::write(dir.path(), "chord.mid", &common::sample_midi());
    let mut decoder = player::open_decoder(&path, builtin_soundfont(), RATE).unwrap();
    assert!(decoder.info().format.contains("MIDI"), "{}", decoder.info().format);
    assert_eq!(decoder.info().title, "app test");
    assert_eq!(decoder.sample_rate(), RATE);
    let samples = render_to_vec(decoder.as_mut(), 10.0);
    assert!(common::is_audible(&samples), "MIDI rendered silence");
    let seconds = samples.len() as f64 / 2.0 / RATE as f64;
    assert!((0.5..5.0).contains(&seconds), "unexpected length {seconds}");
}

#[test]
fn module_renders_non_silent_pcm() {
    let dir = tempfile::tempdir().unwrap();
    let path = common::write(dir.path(), "tune.mod", &common::sample_mod());
    let mut decoder = player::open_decoder(&path, builtin_soundfont(), RATE).unwrap();
    assert_eq!(decoder.info().title, "app test module");
    assert_eq!(decoder.info().channels, 4);
    let samples = render_to_vec(decoder.as_mut(), 10.0);
    assert!(common::is_audible(&samples), "module rendered silence");
    let seconds = samples.len() as f64 / 2.0 / RATE as f64;
    assert!((0.1..3.0).contains(&seconds), "unexpected length {seconds}");
}

#[test]
fn content_decides_the_backend_not_the_extension() {
    let dir = tempfile::tempdir().unwrap();
    let midi_named_mod = common::write(dir.path(), "really-midi.mod", &common::sample_midi());
    let decoder = player::open_decoder(&midi_named_mod, builtin_soundfont(), RATE).unwrap();
    assert!(decoder.info().format.contains("MIDI"));

    let mod_named_bin = common::write(dir.path(), "mod.tune", &common::sample_mod());
    let decoder = player::open_decoder(&mod_named_bin, builtin_soundfont(), RATE).unwrap();
    assert_eq!(decoder.info().channels, 4);
}

#[test]
fn bad_input_is_an_error_not_a_panic() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nope.mid");
    assert!(matches!(
        player::open_decoder(&missing, builtin_soundfont(), RATE),
        Err(OpenError::Io { .. })
    ));
    let garbage = common::write(dir.path(), "garbage.xm", b"this is not a module at all");
    assert!(matches!(
        player::open_decoder(&garbage, builtin_soundfont(), RATE),
        Err(OpenError::Decode(_))
    ));
    let truncated = common::write(dir.path(), "cut.mid", &common::sample_midi()[..20]);
    assert!(player::open_decoder(&truncated, builtin_soundfont(), RATE).is_err());
}

#[test]
fn missing_soundfont_falls_back_to_builtin_with_a_warning() {
    let dir = tempfile::tempdir().unwrap();
    let loaded = player::load_soundfont_or_builtin(Some(&dir.path().join("absent.sf2")));
    assert!(loaded.warning.is_some());
    assert!(loaded.path.is_none());
    let none = player::load_soundfont_or_builtin(None);
    assert!(none.warning.is_none());

    // The generated font round-trips through a file like any external one.
    let font_path = common::write(dir.path(), "chip.sf2", &retro_midi::builtin_soundfont_bytes());
    let external = player::load_soundfont_or_builtin(Some(&font_path));
    assert!(external.warning.is_none());
    assert_eq!(external.label, "chip.sf2");
}
