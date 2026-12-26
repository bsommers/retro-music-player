//! Crate-level tests: backend selection and libopenmpt playback, using a
//! ProTracker module generated in code so the suite needs no fixtures.

use super::*;
use retro_audio::Interpolation;

const RATE: u32 = 44_100;

/// A 4-channel ProTracker `M.K.` module: one looping square-wave sample,
/// two patterns in a three-entry order list, notes hard-panned by channel.
pub(crate) fn sample_mod() -> Vec<u8> {
    const SAMPLE_LEN: usize = 64;
    let mut f = Vec::new();

    let mut title = [0u8; 20];
    title[..14].copy_from_slice(b"retro test mod");
    f.extend_from_slice(&title);

    // 31 sample headers; only the first is used.
    for i in 0..31 {
        let mut header = [0u8; 30];
        if i == 0 {
            header[..6].copy_from_slice(b"square");
            header[22..24].copy_from_slice(&((SAMPLE_LEN / 2) as u16).to_be_bytes());
            header[24] = 0; // finetune
            header[25] = 64; // volume
            header[26..28].copy_from_slice(&0u16.to_be_bytes()); // loop start
            header[28..30].copy_from_slice(&((SAMPLE_LEN / 2) as u16).to_be_bytes());
        // loop length
        } else {
            header[28..30].copy_from_slice(&1u16.to_be_bytes());
        }
        f.extend_from_slice(&header);
    }

    f.push(3); // song length in orders
    f.push(127); // restart byte
    let mut orders = [0u8; 128];
    orders[..3].copy_from_slice(&[0, 1, 0]);
    f.extend_from_slice(&orders);
    f.extend_from_slice(b"M.K.");

    // Amiga periods for C-2, E-2, G-2, C-3.
    let periods = [428u16, 339, 285, 214];
    for pattern in 0..2usize {
        for row in 0..64usize {
            for channel in 0..4usize {
                let play = row % 8 == 0 && (pattern == 0 || channel < 2);
                let (period, sample) =
                    if play { (periods[(row / 8 + channel + pattern) % 4], 1u8) } else { (0, 0) };
                f.push((sample & 0xf0) | (period >> 8) as u8);
                f.push(period as u8);
                f.push((sample & 0x0f) << 4);
                f.push(0);
            }
        }
    }

    // 8-bit signed square wave.
    f.extend((0..SAMPLE_LEN).map(|i| if i < SAMPLE_LEN / 2 { 100i8 } else { -100i8 } as u8));
    f
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |m, s| m.max(s.abs()))
}

fn render_seconds(decoder: &mut dyn Decoder, seconds: f64) -> Vec<f32> {
    let mut buf = vec![0.0f32; 2 * (seconds * f64::from(RATE)) as usize];
    let frames = decoder.render(&mut buf);
    buf.truncate(frames * 2);
    buf
}

#[test]
fn extensions() {
    for ext in ["mod", "xm", "it", "s3m", "ahx", "XM", ".S3M", "hvl"] {
        assert!(is_supported_extension(ext), "{ext}");
    }
    for ext in ["mid", "mp3", "", "sf2"] {
        assert!(!is_supported_extension(ext), "{ext}");
    }
}

#[test]
fn mod_metadata() {
    let decoder = open(&sample_mod(), "test.mod", RATE).unwrap();
    let info = decoder.info();
    assert_eq!(info.title, "retro test mod");
    assert!(info.format.to_lowercase().contains("protracker"), "{}", info.format);
    assert_eq!(info.channels, 4);
    assert_eq!(info.subsongs.len(), 1);
    assert!(info.message.contains("square") || info.message.is_empty());
    // 3 orders * 64 rows * 6 ticks at 125 BPM (50 ticks/s) = 23.04 s.
    assert!((info.duration_secs - 23.04).abs() < 0.05, "{}", info.duration_secs);
    assert_eq!(decoder.sample_rate(), RATE);
}

#[test]
fn mod_renders_non_silent_pcm() {
    let mut decoder = open(&sample_mod(), "test.mod", RATE).unwrap();
    let pcm = render_seconds(decoder.as_mut(), 2.0);
    assert_eq!(pcm.len(), 2 * 2 * RATE as usize);
    assert!(pcm.iter().all(|s| s.is_finite()));
    assert!(peak(&pcm) > 0.05, "peak {}", peak(&pcm));
    let rms = (pcm.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / pcm.len() as f64).sqrt();
    assert!(rms > 0.01, "rms {rms}");
}

#[test]
fn mod_reports_order_pattern_row_and_levels() {
    let mut decoder = open(&sample_mod(), "test.mod", RATE).unwrap();
    let start = decoder.position();
    assert_eq!(start.order, Some((0, 3)));
    assert_eq!(start.pattern, Some(0));
    assert_eq!(start.row, Some((0, 64)));

    render_seconds(decoder.as_mut(), 1.0);
    let position = decoder.position();
    assert!((position.seconds - 1.0).abs() < 0.05, "{}", position.seconds);
    assert_eq!(position.order, Some((0, 3)));
    // One row lasts 0.12 s, so one second in is row 8.
    assert_eq!(position.row, Some((8, 64)));
    assert_eq!(position.channel_levels.len(), 4);
    assert!(position.active_channels > 0);
    assert!(position.channel_levels.iter().any(|&level| level > 0.0));
    assert!(position.channel_levels.iter().all(|level| (0.0..=1.0).contains(level)));
}

#[test]
fn mod_seek_moves_position_and_clamps() {
    let mut decoder = open(&sample_mod(), "test.mod", RATE).unwrap();
    // 64 rows * 0.12 s = 7.68 s per pattern; 10 s is inside order 1.
    decoder.seek(10.0);
    let position = decoder.position();
    assert!((position.seconds - 10.0).abs() < 0.2, "{}", position.seconds);
    assert_eq!(position.order, Some((1, 3)));
    assert_eq!(position.pattern, Some(1));
    assert!(peak(&render_seconds(decoder.as_mut(), 1.0)) > 0.05);

    decoder.seek(-5.0);
    assert!(decoder.position().seconds < 0.01);
    decoder.seek(1.0e9);
    assert!(decoder.position().seconds <= decoder.info().duration_secs + 0.01);
    decoder.seek(f64::NAN);
    assert!(decoder.position().seconds < 0.01);
}

#[test]
fn mod_ends_once_and_loops_forever() {
    let mut once = open(&sample_mod(), "test.mod", RATE).unwrap();
    let pcm = render_seconds(once.as_mut(), 40.0);
    let seconds = pcm.len() as f64 / 2.0 / f64::from(RATE);
    // libopenmpt lets the last notes ring out briefly past the final row.
    assert!((23.0..23.5).contains(&seconds), "played {seconds}s");
    let mut tail = [0.0f32; 512];
    assert_eq!(once.render(&mut tail), 0);

    let mut looped = open(&sample_mod(), "test.mod", RATE).unwrap();
    looped.set_looping(true);
    let pcm = render_seconds(looped.as_mut(), 40.0);
    assert_eq!(pcm.len(), 2 * 40 * RATE as usize);
    assert!(peak(&pcm[pcm.len() - 2 * RATE as usize..]) > 0.05);
}

#[test]
fn mod_stereo_separation() {
    let mut wide = open(&sample_mod(), "test.mod", RATE).unwrap();
    wide.set_stereo_separation(100);
    let pcm = render_seconds(wide.as_mut(), 1.0);
    assert!(pcm.chunks_exact(2).any(|f| (f[0] - f[1]).abs() > 1e-3), "expected stereo content");

    let mut mono = open(&sample_mod(), "test.mod", RATE).unwrap();
    mono.set_stereo_separation(0);
    let pcm = render_seconds(mono.as_mut(), 1.0);
    assert!(peak(&pcm) > 0.02);
    assert!(pcm.chunks_exact(2).all(|f| f[0] == f[1]), "separation 0 must be mono");
}

#[test]
fn mod_interpolation_changes_output() {
    let mut renders = Vec::new();
    for mode in [Interpolation::Nearest, Interpolation::Sinc] {
        let mut decoder = open(&sample_mod(), "test.mod", RATE).unwrap();
        decoder.set_interpolation(mode);
        let pcm = render_seconds(decoder.as_mut(), 0.5);
        assert!(peak(&pcm) > 0.05, "{mode:?}");
        renders.push(pcm);
    }
    assert_ne!(renders[0], renders[1], "filter choice should be audible");
    // Every mode, including the default, must be accepted.
    for mode in Interpolation::ALL {
        let mut decoder = open(&sample_mod(), "test.mod", RATE).unwrap();
        decoder.set_interpolation(mode);
        assert!(peak(&render_seconds(decoder.as_mut(), 0.2)) > 0.05, "{mode:?}");
    }
}

#[test]
fn backend_is_chosen_by_content_not_name() {
    // An AHX file with a misleading name still goes to the AHX replayer.
    let ahx = crate::hvl::tests::sample_ahx();
    let mut decoder = open(&ahx, "mislabelled.mod", RATE).unwrap();
    assert!(decoder.info().format.starts_with("AHX"));
    assert!(peak(&render_seconds(decoder.as_mut(), 1.0)) > 0.05);
    assert_eq!(decoder.position().pattern, None);

    let decoder = open(&sample_mod(), "mislabelled.ahx", RATE).unwrap();
    assert!(decoder.info().format.to_lowercase().contains("protracker"));
}

#[test]
fn bad_input_is_an_error_not_a_crash() {
    let err = open(&[], "empty.mod", RATE).err().unwrap();
    assert!(err.to_string().contains("empty.mod"), "{err}");
    assert!(open(b"definitely not a module", "junk.xm", RATE).is_err());
    assert!(open(&vec![0u8; 4096], "zeros.it", RATE).is_err());
    assert!(open(&sample_mod(), "test.mod", 0).is_err());
    // Truncated sample data is tolerated by trackers; it must not crash.
    let module = sample_mod();
    if let Ok(mut decoder) = open(&module[..module.len() - 40], "short.mod", RATE) {
        render_seconds(decoder.as_mut(), 0.5);
    }
}

#[test]
fn decoders_are_send() {
    fn assert_send<T: Send>() {}
    assert_send::<OpenMptDecoder>();
    assert_send::<HvlDecoder>();
    let decoder = open(&sample_mod(), "test.mod", RATE).unwrap();
    std::thread::spawn(move || {
        let mut decoder = decoder;
        let mut buf = [0.0f32; 256];
        decoder.render(&mut buf)
    })
    .join()
    .unwrap();
}
