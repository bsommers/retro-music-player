//! Sample music files generated in code, so the tests need no fixtures
//! and no network.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

/// A four-channel ProTracker module, about a third of a second long:
/// one pattern at speed 1 with a looping square-wave sample, cut short by a
/// pattern break on row 15.
pub fn sample_mod() -> Vec<u8> {
    let mut out = Vec::new();
    let mut title = b"app test module".to_vec();
    title.resize(20, 0);
    out.extend_from_slice(&title);
    for i in 0..31 {
        let mut header = [0u8; 30];
        if i == 0 {
            header[..6].copy_from_slice(b"square");
            header[22..24].copy_from_slice(&32u16.to_be_bytes()); // length in words
            header[25] = 64; // volume
            header[26..28].copy_from_slice(&0u16.to_be_bytes()); // loop start
            header[28..30].copy_from_slice(&32u16.to_be_bytes()); // loop length
        } else {
            header[28..30].copy_from_slice(&1u16.to_be_bytes());
        }
        out.extend_from_slice(&header);
    }
    out.push(1); // song length
    out.push(127);
    out.extend_from_slice(&[0u8; 128]); // order list: pattern 0
    out.extend_from_slice(b"M.K.");

    let mut pattern = vec![0u8; 64 * 4 * 4];
    let mut cell = |row: usize, channel: usize, period: u16, sample: u8, effect: u8, param: u8| {
        let at = (row * 4 + channel) * 4;
        pattern[at] = (sample & 0xf0) | (period >> 8) as u8;
        pattern[at + 1] = (period & 0xff) as u8;
        pattern[at + 2] = ((sample & 0x0f) << 4) | effect;
        pattern[at + 3] = param;
    };
    cell(0, 0, 428, 1, 0, 0); // C-2
    cell(0, 1, 339, 1, 0, 0); // E-2
    cell(0, 2, 0, 0, 0x0f, 1); // speed 1
    cell(8, 0, 285, 1, 0, 0); // G-2
    cell(15, 3, 0, 0, 0x0d, 0); // pattern break -> end of song
    out.extend_from_slice(&pattern);

    for i in 0..64 {
        out.push(if i < 32 { 100 } else { 156 }); // +100 / -100 as i8
    }
    out
}

fn var_len(mut value: u32) -> Vec<u8> {
    let mut bytes = vec![(value & 0x7f) as u8];
    value >>= 7;
    while value > 0 {
        bytes.push((value & 0x7f) as u8 | 0x80);
        value >>= 7;
    }
    bytes.reverse();
    bytes
}

/// A format-0 MIDI file: half a second of a C major chord on channel 1 and
/// a bass drum on channel 10, at the default 120 BPM.
pub fn sample_midi() -> Vec<u8> {
    let mut track = Vec::new();
    let mut event = |delta: u32, bytes: &[u8]| {
        track.extend_from_slice(&var_len(delta));
        track.extend_from_slice(bytes);
    };
    event(0, &[0xff, 0x03, 8, b'a', b'p', b'p', b' ', b't', b'e', b's', b't']);
    event(0, &[0xc0, 0]);
    event(0, &[0x90, 60, 100]);
    event(0, &[0x90, 64, 100]);
    event(0, &[0x90, 67, 100]);
    event(0, &[0x99, 36, 110]);
    event(480, &[0x80, 60, 64]);
    event(0, &[0x80, 64, 64]);
    event(0, &[0x80, 67, 64]);
    event(0, &[0x89, 36, 64]);
    event(0, &[0xff, 0x2f, 0]);

    let mut out = Vec::new();
    out.extend_from_slice(b"MThd");
    out.extend_from_slice(&6u32.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&480u16.to_be_bytes());
    out.extend_from_slice(b"MTrk");
    out.extend_from_slice(&(track.len() as u32).to_be_bytes());
    out.extend_from_slice(&track);
    out
}

pub fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).expect("write sample file");
    path
}

pub fn is_audible(samples: &[f32]) -> bool {
    retro_audio::peak(samples) > 0.01 && retro_audio::rms(samples) > 0.001
}
