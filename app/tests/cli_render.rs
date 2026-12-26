//! Drive the real binary: `--render` must produce a valid, non-silent WAV
//! for a MIDI file and a module, and the other modes must behave.

mod common;

use std::path::Path;
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_retro-music-player");

fn run(args: &[&str]) -> Output {
    Command::new(BIN).args(args).output().expect("run retro-music-player")
}

/// Parse a 16-bit PCM WAV; returns (channels, sample rate, samples).
fn read_wav(path: &Path) -> (u16, u32, Vec<i16>) {
    let bytes = std::fs::read(path).expect("read wav");
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WAVE");
    let (mut channels, mut rate, mut samples) = (0, 0, Vec::new());
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = &bytes[at + 8..(at + 8 + size).min(bytes.len())];
        if id == b"fmt " {
            assert_eq!(u16::from_le_bytes([body[0], body[1]]), 1, "not PCM");
            channels = u16::from_le_bytes([body[2], body[3]]);
            rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            assert_eq!(u16::from_le_bytes([body[14], body[15]]), 16, "not 16-bit");
        } else if id == b"data" {
            samples = body
                .chunks(2)
                .filter(|c| c.len() == 2)
                .map(|c| i16::from_le_bytes([c[0], c[1]]))
                .collect();
        }
        at += 8 + size + (size & 1);
    }
    (channels, rate, samples)
}

fn assert_rendered(input: &Path, out: &Path, extra: &[&str]) -> String {
    let mut args = vec!["--render", input.to_str().unwrap(), "--out", out.to_str().unwrap()];
    args.extend_from_slice(extra);
    let output = run(&args);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "render failed: {stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let (channels, rate, samples) = read_wav(out);
    assert_eq!(channels, 2);
    assert_eq!(rate, 48_000);
    assert!(!samples.is_empty());
    let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap();
    assert!(peak > 300, "WAV is (nearly) silent: peak {peak}");
    for field in ["format:", "duration:", "rms:", "peak:", "wrote:"] {
        assert!(stdout.contains(field), "{field} missing from:\n{stdout}");
    }
    stdout
}

#[test]
fn render_midi_to_wav() {
    let dir = tempfile::tempdir().unwrap();
    let input = common::write(dir.path(), "chord.mid", &common::sample_midi());
    let out = dir.path().join("chord.wav");
    let stdout = assert_rendered(&input, &out, &["--soundfont", "builtin"]);
    assert!(stdout.contains("MIDI"), "{stdout}");
    assert!(stdout.contains("Built-in"), "{stdout}");
}

#[test]
fn render_module_to_wav() {
    let dir = tempfile::tempdir().unwrap();
    let input = common::write(dir.path(), "tune.mod", &common::sample_mod());
    let out = dir.path().join("tune.wav");
    let stdout = assert_rendered(&input, &out, &[]);
    assert!(stdout.contains("app test module"), "{stdout}");
}

#[test]
fn seconds_limits_the_render() {
    let dir = tempfile::tempdir().unwrap();
    let input = common::write(dir.path(), "chord.mid", &common::sample_midi());
    let out = dir.path().join("short.wav");
    assert_rendered(&input, &out, &["--soundfont", "builtin", "--seconds", "0.25"]);
    let (_, rate, samples) = read_wav(&out);
    let seconds = samples.len() as f64 / 2.0 / rate as f64;
    assert!((0.2..0.3).contains(&seconds), "{seconds}");
}

#[test]
fn errors_exit_non_zero_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("never.wav");
    let missing = dir.path().join("missing.mid");
    let output = run(&["--render", missing.to_str().unwrap(), "--out", out.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("error:"));
    assert!(!out.exists());

    let output = run(&["--render", missing.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(2), "usage errors exit with 2");

    let garbage = common::write(dir.path(), "garbage.it", b"definitely not impulse tracker");
    let output = run(&["--render", garbage.to_str().unwrap(), "--out", out.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(!out.exists());
}

#[test]
fn version_help_and_list_sources() {
    let output = run(&["--version"]);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains(env!("CARGO_PKG_VERSION")));

    let output = run(&["--help"]);
    assert!(output.status.success());
    let help = String::from_utf8_lossy(&output.stdout).into_owned();
    for flag in ["--config", "--render", "--out", "--seconds", "--list-sources", "--play"] {
        assert!(help.contains(flag), "{flag} missing from help");
    }

    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("libraries.json");
    let output = run(&["--list-sources", "--config", config.to_str().unwrap()]);
    assert!(output.status.success());
    let listing = String::from_utf8_lossy(&output.stdout).into_owned();
    assert_eq!(listing.lines().filter(|l| l.starts_with("[x]")).count(), 6, "{listing}");
    assert!(config.is_file());
}
