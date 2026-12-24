//! Audible smoke test for the output path: `cargo run -p retro-audio --example tone`
//! plays one second of a quiet 440 Hz tone on the default device.

use retro_audio::{Decoder, Engine, Position, TrackInfo};

struct Tone {
    info: TrackInfo,
    rate: u32,
    frame: u32,
}

impl Decoder for Tone {
    fn info(&self) -> &TrackInfo {
        &self.info
    }
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn render(&mut self, out: &mut [f32]) -> usize {
        let mut n = 0;
        for f in out.chunks_exact_mut(2) {
            if self.frame >= self.rate {
                break;
            }
            let v = (self.frame as f32 * 440.0 * std::f32::consts::TAU / self.rate as f32).sin();
            f[0] = v;
            f[1] = v;
            self.frame += 1;
            n += 1;
        }
        n
    }
    fn seek(&mut self, seconds: f64) {
        self.frame = (seconds.max(0.0) * self.rate as f64) as u32;
    }
    fn position(&self) -> Position {
        Position { seconds: self.frame as f64 / self.rate as f64, ..Default::default() }
    }
    fn set_looping(&mut self, _: bool) {}
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let engine = Engine::new()?;
    println!("device: {} @ {} Hz", engine.device_name(), engine.sample_rate());
    engine.set_volume(0.2);
    let rate = engine.sample_rate();
    engine.load(Box::new(Tone { info: TrackInfo::default(), rate, frame: 0 }))?;
    engine.play();
    while !engine.take_finished() {
        if let Some(err) = engine.status().error {
            return Err(err.into());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    println!("done");
    Ok(())
}
