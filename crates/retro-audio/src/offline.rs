//! Helpers for rendering without an audio device: tests and `--render`.

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;

use crate::decoder::Decoder;

/// Render from the decoder's current position until it ends or
/// `max_seconds` of audio has been produced. Returns interleaved stereo.
pub fn render_to_vec(decoder: &mut dyn Decoder, max_seconds: f64) -> Vec<f32> {
    let max_frames = (max_seconds.max(0.0) * decoder.sample_rate() as f64) as usize;
    let mut out = Vec::with_capacity(max_frames.min(1 << 24) * 2);
    let mut buf = [0.0f32; 4096];
    while out.len() / 2 < max_frames {
        let want = (max_frames - out.len() / 2).min(buf.len() / 2);
        let got = decoder.render(&mut buf[..want * 2]).min(want);
        out.extend_from_slice(&buf[..got * 2]);
        if got < want {
            break;
        }
    }
    out
}

/// Write interleaved stereo samples as a 16-bit PCM WAV file.
pub fn write_wav(path: impl AsRef<Path>, samples: &[f32], sample_rate: u32) -> io::Result<()> {
    const CHANNELS: u16 = 2;
    let data_len = u32::try_from(samples.len() * 2)
        .ok()
        .filter(|n| *n <= u32::MAX - 36)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "too many samples for a WAV file"))?;
    let mut w = BufWriter::new(File::create(path)?);
    w.write_all(b"RIFF")?;
    w.write_all(&(36 + data_len).to_le_bytes())?;
    w.write_all(b"WAVEfmt ")?;
    w.write_all(&16u32.to_le_bytes())?;
    w.write_all(&1u16.to_le_bytes())?; // PCM
    w.write_all(&CHANNELS.to_le_bytes())?;
    w.write_all(&sample_rate.to_le_bytes())?;
    w.write_all(&(sample_rate * CHANNELS as u32 * 2).to_le_bytes())?;
    w.write_all(&(CHANNELS * 2).to_le_bytes())?;
    w.write_all(&16u16.to_le_bytes())?;
    w.write_all(b"data")?;
    w.write_all(&data_len.to_le_bytes())?;
    for &s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        w.write_all(&v.to_le_bytes())?;
    }
    w.flush()
}

/// Root-mean-square level of a buffer (0.0 for an empty one).
pub fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|&s| s as f64 * s as f64).sum();
    (sum / samples.len() as f64).sqrt() as f32
}

/// Largest absolute sample value.
pub fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |m, s| m.max(s.abs()))
}
