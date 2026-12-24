//! cpal output. The stream lives on its own thread because cpal streams are
//! not `Send` on every platform, and we want `Engine` to be.

use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, SampleFormat, SizedSample, StreamConfig};

use crate::mixer::{Mixer, Shared};

pub(crate) struct DeviceOutput {
    pub sample_rate: u32,
    pub device_name: String,
    shutdown: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for DeviceOutput {
    fn drop(&mut self) {
        let _ = self.shutdown.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Open the default output device. `make_mixer` is called with the device
/// sample rate once it is known.
pub(crate) fn open(
    shared: Arc<Shared>,
    make_mixer: impl FnOnce(u32) -> Mixer + Send + 'static,
) -> Result<DeviceOutput, String> {
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(u32, String), String>>();
    let (shutdown_tx, shutdown_rx) = mpsc::channel::<()>();
    let thread = thread::Builder::new()
        .name("retro-audio-output".into())
        .spawn(move || match build(shared, make_mixer) {
            Ok((stream, rate, name)) => {
                let _ = ready_tx.send(Ok((rate, name)));
                // Park until the engine is dropped; the stream must stay
                // alive (and on this thread) for audio to keep flowing.
                let _ = shutdown_rx.recv();
                drop(stream);
            }
            Err(e) => {
                let _ = ready_tx.send(Err(e));
            }
        })
        .map_err(|e| format!("could not start audio thread: {e}"))?;

    match ready_rx.recv() {
        Ok(Ok((sample_rate, device_name))) => {
            Ok(DeviceOutput { sample_rate, device_name, shutdown: shutdown_tx, thread: Some(thread) })
        }
        Ok(Err(e)) => Err(e),
        Err(_) => Err("audio thread exited while opening the output device".into()),
    }
}

fn build(
    shared: Arc<Shared>,
    make_mixer: impl FnOnce(u32) -> Mixer,
) -> Result<(cpal::Stream, u32, String), String> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| "no audio output device found".to_string())?;
    let name = device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|_| "default output".into());
    let supported = device
        .default_output_config()
        .map_err(|e| format!("could not query output format of \"{name}\": {e}"))?;
    let format = supported.sample_format();
    let config: StreamConfig = supported.config();
    let rate = config.sample_rate;
    let mixer = make_mixer(rate);

    let stream = match format {
        SampleFormat::F32 => stream::<f32>(&device, config, mixer, shared),
        SampleFormat::F64 => stream::<f64>(&device, config, mixer, shared),
        SampleFormat::I8 => stream::<i8>(&device, config, mixer, shared),
        SampleFormat::I16 => stream::<i16>(&device, config, mixer, shared),
        SampleFormat::I24 => stream::<cpal::I24>(&device, config, mixer, shared),
        SampleFormat::I32 => stream::<i32>(&device, config, mixer, shared),
        SampleFormat::I64 => stream::<i64>(&device, config, mixer, shared),
        SampleFormat::U8 => stream::<u8>(&device, config, mixer, shared),
        SampleFormat::U16 => stream::<u16>(&device, config, mixer, shared),
        SampleFormat::U32 => stream::<u32>(&device, config, mixer, shared),
        SampleFormat::U64 => stream::<u64>(&device, config, mixer, shared),
        other => Err(format!("unsupported output sample format {other:?}")),
    }
    .map_err(|e| format!("could not open \"{name}\": {e}"))?;
    stream.play().map_err(|e| format!("could not start \"{name}\": {e}"))?;
    Ok((stream, rate, name))
}

fn stream<T>(
    device: &cpal::Device,
    config: StreamConfig,
    mut mixer: Mixer,
    shared: Arc<Shared>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels as usize;
    // Sized for any realistic callback; if a host asks for more we process
    // the callback in several passes rather than allocate.
    let mut stereo = vec![0.0f32; 8192 * 2];
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                for block in data.chunks_mut((stereo.len() / 2) * channels) {
                    let frames = block.len() / channels;
                    let mix = &mut stereo[..frames * 2];
                    mixer.process(mix);
                    map_channels(mix, block, channels);
                }
            },
            move |err| {
                // A reroute to a new default device keeps the stream alive.
                if err.kind() == ErrorKind::DeviceChanged {
                    return;
                }
                if let Ok(mut slot) = shared.error.lock() {
                    *slot = Some(format!("audio output error: {err}"));
                }
            },
            Some(Duration::from_secs(5)),
        )
        .map_err(|e| e.to_string())
}

/// Stereo → device layout: mono gets the average, extra channels get silence.
fn map_channels<T: SizedSample + FromSample<f32>>(stereo: &[f32], out: &mut [T], channels: usize) {
    for (src, dst) in stereo.chunks_exact(2).zip(out.chunks_exact_mut(channels)) {
        if channels == 1 {
            dst[0] = T::from_sample((src[0] + src[1]) * 0.5);
        } else {
            dst[0] = T::from_sample(src[0]);
            dst[1] = T::from_sample(src[1]);
            for extra in &mut dst[2..] {
                *extra = T::EQUILIBRIUM;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::map_channels;

    #[test]
    fn maps_stereo_to_mono_i16_and_surround() {
        let stereo = [1.0f32, 0.0, -0.5, -0.5];
        let mut mono = [0i16; 2];
        map_channels(&stereo, &mut mono, 1);
        assert!((mono[0] as i32 - 16383).abs() <= 1);
        assert!((mono[1] as i32 + 16384).abs() <= 1);

        let mut quad = [9.0f32; 8];
        map_channels(&stereo, &mut quad, 4);
        assert_eq!(quad, [1.0, 0.0, 0.0, 0.0, -0.5, -0.5, 0.0, 0.0]);

        let mut u = [0u16; 4];
        map_channels(&stereo, &mut u, 2);
        assert_eq!(u[1], 32768);
    }
}
