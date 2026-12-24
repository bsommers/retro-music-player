//! Renders a tracker module to raw 16-bit little-endian stereo PCM.
//!
//! ```text
//! cargo run -p retro-tracker --example render_raw -- song.mod out.raw [rate] [seconds]
//! ```
//!
//! Handy for listening tests (`ffplay -f s16le -ar 44100 -ch_layout stereo
//! out.raw`) and for comparing the AHX replayer against the C reference.

use std::io::Write;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: render_raw <module> <out.raw> [sample-rate=44100] [seconds=track length]");
        std::process::exit(2);
    }
    let rate: u32 = args.get(3).map_or(Ok(44_100), |s| s.parse())?;
    let bytes = std::fs::read(&args[1])?;
    let mut decoder = retro_tracker::open(&bytes, &args[1], rate)?;
    let info = decoder.info().clone();
    let seconds: f64 = match args.get(4) {
        Some(s) => s.parse()?,
        None => info.duration_secs,
    };
    eprintln!(
        "{:?} [{}], {} channels, {:.1}s, {} subsong(s)",
        info.title,
        info.format,
        info.channels,
        info.duration_secs,
        info.subsongs.len()
    );

    let mut out = std::io::BufWriter::new(std::fs::File::create(&args[2])?);
    let mut remaining = (seconds * f64::from(rate)) as usize;
    let mut buf = vec![0.0f32; 2 * 4096];
    while remaining > 0 {
        let want = remaining.min(4096);
        let got = decoder.render(&mut buf[..want * 2]);
        for sample in &buf[..got * 2] {
            let pcm = (sample * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
            out.write_all(&pcm.to_le_bytes())?;
        }
        if got < want {
            break;
        }
        remaining -= got;
    }
    out.flush()?;
    Ok(())
}
