//! AHX / HivelyTracker replayer.
//!
//! This is a Rust port of `hvl_replay.c` from HivelyTracker
//! (Copyright (c) 2006-2018 Pete Gordon, BSD 3-Clause, see
//! `vendor/hivelytracker/LICENSE`). The playback logic follows the C code
//! statement for statement, including its fixed-width integer truncation,
//! because the sound of these formats *is* those quirks; output is bit-exact
//! with the reference for well-formed tunes.
//!
//! What differs is everything the C code trusts the file for. Modules come
//! straight off the internet, so the loader bounds-checks every read and
//! every table lookup that is driven by file data is checked instead of
//! being undefined behaviour.

use std::sync::OnceLock;

pub const MAX_CHANNELS: usize = 16;

/// Size of one filter bank: triangles, sawtooths, squares and white noise.
const BLOCK: usize = 0xfc + 0xfc + 0x80 * 0x1f + 0x80 + 3 * 0x280;
const WHITENOISELEN: usize = 0x280 * 3;

const WO_LOWPASSES: usize = 0;
const WO_TRIANGLE_04: usize = WO_LOWPASSES + BLOCK * 31;
const WO_TRIANGLE_08: usize = WO_TRIANGLE_04 + 0x04;
const WO_TRIANGLE_10: usize = WO_TRIANGLE_08 + 0x08;
const WO_TRIANGLE_20: usize = WO_TRIANGLE_10 + 0x10;
const WO_TRIANGLE_40: usize = WO_TRIANGLE_20 + 0x20;
const WO_TRIANGLE_80: usize = WO_TRIANGLE_40 + 0x40;
const WO_SAWTOOTH_04: usize = WO_TRIANGLE_80 + 0x80;
const WO_SAWTOOTH_08: usize = WO_SAWTOOTH_04 + 0x04;
const WO_SAWTOOTH_10: usize = WO_SAWTOOTH_08 + 0x08;
const WO_SAWTOOTH_20: usize = WO_SAWTOOTH_10 + 0x10;
const WO_SAWTOOTH_40: usize = WO_SAWTOOTH_20 + 0x20;
const WO_SAWTOOTH_80: usize = WO_SAWTOOTH_40 + 0x40;
const WO_SQUARES: usize = WO_SAWTOOTH_80 + 0x80;
const WO_WHITENOISE: usize = WO_SQUARES + 0x80 * 0x20;
const WO_HIGHPASSES: usize = WO_WHITENOISE + WHITENOISELEN;
const WAVES_SIZE: usize = WO_HIGHPASSES + BLOCK * 31;

/// Length of a voice's looped sample buffer, in samples.
const VOICE_LEN: usize = 0x280;
/// Same, as 16.16 fixed point.
const VOICE_LIMIT: u32 = (VOICE_LEN as u32) << 16;

const STEREOPAN_LEFT: [u32; 5] = [128, 96, 64, 32, 0];
const STEREOPAN_RIGHT: [u32; 5] = [128, 160, 193, 225, 255];

const VIB_TAB: [i16; 64] = [
    0, 24, 49, 74, 97, 120, 141, 161, 180, 197, 212, 224, 235, 244, 250, 253, 255, 253, 250, 244, 235,
    224, 212, 197, 180, 161, 141, 120, 97, 74, 49, 24, 0, -24, -49, -74, -97, -120, -141, -161, -180,
    -197, -212, -224, -235, -244, -250, -253, -255, -253, -250, -244, -235, -224, -212, -197, -180,
    -161, -141, -120, -97, -74, -49, -24,
];

const PERIOD_TAB: [u16; 61] = [
    0x0000, 0x0D60, 0x0CA0, 0x0BE8, 0x0B40, 0x0A98, 0x0A00, 0x0970, 0x08E8, 0x0868, 0x07F0, 0x0780,
    0x0714, 0x06B0, 0x0650, 0x05F4, 0x05A0, 0x054C, 0x0500, 0x04B8, 0x0474, 0x0434, 0x03F8, 0x03C0,
    0x038A, 0x0358, 0x0328, 0x02FA, 0x02D0, 0x02A6, 0x0280, 0x025C, 0x023A, 0x021A, 0x01FC, 0x01E0,
    0x01C5, 0x01AC, 0x0194, 0x017D, 0x0168, 0x0153, 0x0140, 0x012E, 0x011D, 0x010D, 0x00FE, 0x00F0,
    0x00E2, 0x00D6, 0x00CA, 0x00BE, 0x00B4, 0x00AA, 0x00A0, 0x0097, 0x008F, 0x0087, 0x007F, 0x0078,
    0x0071,
];

/// Offsets of the 4/8/16/32/64/128-sample variants inside a waveform group.
const WAVE_OFFSETS: [usize; 6] = [0x00, 0x04, 0x0c, 0x1c, 0x3c, 0x7c];

fn period(note: i32) -> i32 {
    usize::try_from(note).ok().and_then(|n| PERIOD_TAB.get(n)).map_or(0, |&p| i32::from(p))
}

// ---------------------------------------------------------------------------
// Precomputed tables
// ---------------------------------------------------------------------------

struct Tables {
    waves: Vec<i8>,
    panning_left: [u32; 256],
    panning_right: [u32; 256],
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut waves = vec![0i8; WAVES_SIZE];
        for (offset, len) in [
            (WO_SAWTOOTH_04, 0x04),
            (WO_SAWTOOTH_08, 0x08),
            (WO_SAWTOOTH_10, 0x10),
            (WO_SAWTOOTH_20, 0x20),
            (WO_SAWTOOTH_40, 0x40),
            (WO_SAWTOOTH_80, 0x80),
        ] {
            gen_sawtooth(&mut waves[offset..offset + len]);
        }
        for (offset, len) in [
            (WO_TRIANGLE_04, 0x04),
            (WO_TRIANGLE_08, 0x08),
            (WO_TRIANGLE_10, 0x10),
            (WO_TRIANGLE_20, 0x20),
            (WO_TRIANGLE_40, 0x40),
            (WO_TRIANGLE_80, 0x80),
        ] {
            gen_triangle(&mut waves[offset..offset + len]);
        }
        gen_square(&mut waves[WO_SQUARES..WO_WHITENOISE]);
        gen_white_noise(&mut waves[WO_WHITENOISE..WO_HIGHPASSES]);
        gen_filter_waves(&mut waves);

        let mut panning_left = [0u32; 256];
        let mut panning_right = [0u32; 256];
        // Sine based panning table. The truncated value of pi and the mixed
        // f32/f64 arithmetic are what the C code does; keeping them keeps
        // the table identical.
        #[allow(clippy::approx_constant, clippy::excessive_precision)]
        let mut aa = f64::from((3.14159265f32 * 2.0f32) / 4.0f32);
        let mut ab = 0.0f64;
        #[allow(clippy::approx_constant)]
        let step = (3.14159265f64 * 2.0 / 4.0) / 256.0;
        for i in 0..256 {
            panning_left[i] = (aa.sin() * 255.0) as u32;
            panning_right[i] = (ab.sin() * 255.0) as u32;
            aa += step;
            ab += step;
        }
        panning_left[255] = 0;
        panning_right[0] = 0;

        Tables { waves, panning_left, panning_right }
    })
}

fn gen_sawtooth(buf: &mut [i8]) {
    let add = 256 / (buf.len() as i32 - 1);
    let mut val = -128i32;
    for s in buf {
        *s = val as i8;
        val += add;
    }
}

fn gen_triangle(buf: &mut [i8]) {
    let len = buf.len();
    let d5 = len >> 2;
    let d1 = 128 / d5 as i32;
    let mut val = 0i32;
    let mut at = 0;
    for _ in 0..d5 {
        buf[at] = val as i8;
        at += 1;
        val += d1;
    }
    buf[at] = 0x7f;
    at += 1;
    if d5 != 1 {
        val = 128;
        for _ in 0..d5 - 1 {
            val -= d1;
            buf[at] = val as i8;
            at += 1;
        }
    }
    // Second half: the first half mirrored around zero.
    for i in 0..d5 * 2 {
        let c = buf[i];
        buf[at] = if c == 0x7f { -128 } else { c.wrapping_neg() };
        at += 1;
    }
}

fn gen_square(buf: &mut [i8]) {
    let mut at = 0;
    for i in 1..=0x20usize {
        for _ in 0..(0x40 - i) * 2 {
            buf[at] = -128;
            at += 1;
        }
        for _ in 0..i * 2 {
            buf[at] = 0x7f;
            at += 1;
        }
    }
}

fn gen_white_noise(buf: &mut [i8]) {
    let mut ays: u32 = 0x4159_5321;
    for out in buf {
        // (The C test for the 0x80 case can never succeed; kept as-is.)
        *out = if ays & 0x100 != 0 { 0x7f } else { ays as i8 };
        ays = ays.rotate_right(5);
        ays = (ays & 0xffff_ff00) | ((ays & 0xff) ^ 0x9a);
        let mut bx = ays as u16;
        ays = ays.rotate_left(2);
        let mut ax = ays as u16;
        bx = bx.wrapping_add(ax);
        ax ^= bx;
        ays = (ays & 0xffff_0000) | u32::from(ax);
        ays = ays.rotate_right(3);
    }
}

/// Fills the 31 low-pass and 31 high-pass banks from the unfiltered bank.
fn gen_filter_waves(waves: &mut [i8]) {
    fn clip(x: f64) -> f64 {
        x.clamp(-128.0, 127.0)
    }
    let mut lentab = [0x7fusize; 45];
    lentab[..12].copy_from_slice(&[3, 7, 0xf, 0x1f, 0x3f, 0x7f, 3, 7, 0xf, 0x1f, 0x3f, 0x7f]);
    lentab[44] = WHITENOISELEN - 1;

    let source: Vec<i8> = waves[WO_TRIANGLE_04..WO_TRIANGLE_04 + BLOCK].to_vec();
    let mut low_at = WO_LOWPASSES;
    let mut high_at = WO_HIGHPASSES;
    let mut freq = 8.0f64;
    for _ in 0..31 {
        let fre = freq * 1.25 / 100.0;
        let mut a0 = 0usize;
        for &last in &lentab {
            let wave = &source[a0..=a0 + last];
            let (mut mid, mut low) = (0.0f64, 0.0f64);
            // One silent pass to settle the filter, then the real one.
            for &s in wave {
                let high = clip(f64::from(s) - mid - low);
                mid = clip(mid + high * fre);
                low = clip(low + mid * fre);
            }
            for &s in wave {
                let high = clip(f64::from(s) - mid - low);
                mid = clip(mid + high * fre);
                low = clip(low + mid * fre);
                waves[low_at] = low as i8;
                waves[high_at] = high as i8;
                low_at += 1;
                high_at += 1;
            }
            a0 += last + 1;
        }
        freq += 3.0;
    }
}

// ---------------------------------------------------------------------------
// Song data
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct Envelope {
    a_frames: i16,
    a_volume: i16,
    d_frames: i16,
    d_volume: i16,
    s_frames: i16,
    r_frames: i16,
    r_volume: i16,
}

#[derive(Clone, Copy, Default)]
struct PlistEntry {
    note: u8,
    waveform: u8,
    fixed: i16,
    fx: [i8; 2],
    fx_param: [i8; 2],
}

#[derive(Clone, Default)]
struct Instrument {
    name: String,
    volume: u8,
    wave_length: u8,
    filter_lower_limit: u8,
    filter_upper_limit: u8,
    filter_speed: u8,
    square_lower_limit: u8,
    square_upper_limit: u8,
    square_speed: u8,
    vibrato_delay: u8,
    vibrato_speed: u8,
    vibrato_depth: u8,
    hard_cut_release: u8,
    hard_cut_release_frames: u8,
    envelope: Envelope,
    plist_speed: i16,
    plist: Vec<PlistEntry>,
}

#[derive(Clone, Copy, Default)]
struct SongPosition {
    track: [u8; MAX_CHANNELS],
    transpose: [i8; MAX_CHANNELS],
}

#[derive(Clone, Copy, Default)]
struct Step {
    note: u8,
    instrument: u8,
    fx: u8,
    fx_param: u8,
    fxb: u8,
    fxb_param: u8,
}

const TRACK_ROWS: usize = 64;

/// Everything read from the file; immutable during playback.
struct Song {
    name: String,
    is_hvl: bool,
    version: u8,
    channels: usize,
    restart: i32,
    speed_multiplier: u32,
    track_length: i32,
    instrument_nr: i32,
    subsongs: Vec<u16>,
    positions: Vec<SongPosition>,
    /// 256 tracks of 64 rows, row-major.
    tracks: Vec<Step>,
    /// Index 0 is an all-zero placeholder ("no instrument").
    instruments: Vec<Instrument>,
    defstereo: usize,
    mixgain: i32,
}

impl Song {
    fn step(&self, track: i32, row: i32) -> Step {
        if !(0..256).contains(&track) || !(0..TRACK_ROWS as i32).contains(&row) {
            return Step::default();
        }
        self.tracks[track as usize * TRACK_ROWS + row as usize]
    }

    fn position_nr(&self) -> i32 {
        self.positions.len() as i32
    }
}

// ---------------------------------------------------------------------------
// Loader
// ---------------------------------------------------------------------------

struct Reader<'a> {
    buf: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.buf.len());
        let Some(end) = end else {
            return Err("file is truncated".to_owned());
        };
        let slice = &self.buf[self.at..end];
        self.at = end;
        Ok(slice)
    }

    fn peek(&self) -> Result<u8, String> {
        self.buf.get(self.at).copied().ok_or_else(|| "file is truncated".to_owned())
    }
}

/// Reads NUL-terminated Latin-1 strings from the name table at the end of
/// the file. Missing names are simply empty.
struct Names<'a> {
    buf: &'a [u8],
    at: usize,
}

impl Names<'_> {
    fn next(&mut self) -> String {
        let Some(rest) = self.buf.get(self.at..) else {
            return String::new();
        };
        let len = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
        self.at += len + 1;
        rest[..len.min(127)]
            .iter()
            .map(|&b| if b < 0x20 { ' ' } else { char::from(b) })
            .collect::<String>()
            .trim_end()
            .to_owned()
    }
}

pub fn is_ahx(buf: &[u8]) -> bool {
    buf.len() >= 4 && &buf[..3] == b"THX" && buf[3] < 3
}

pub fn is_hvl(buf: &[u8]) -> bool {
    buf.len() >= 4 && &buf[..3] == b"HVL" && buf[3] <= 1
}

fn load(buf: &[u8]) -> Result<Song, String> {
    let hvl = is_hvl(buf);
    if !hvl && !is_ahx(buf) {
        return Err("not an AHX or HVL module".to_owned());
    }
    let header_len = if hvl { 16 } else { 14 };
    if buf.len() < header_len {
        return Err("file is truncated".to_owned());
    }

    let position_nr = (usize::from(buf[6] & 0x0f) << 8) | usize::from(buf[7]);
    let track_length = usize::from(buf[10]);
    let track_nr = usize::from(buf[11]);
    let instrument_nr = usize::from(buf[12]);
    let subsong_nr = usize::from(buf[13]);
    let blank_track_zero = buf[6] & 0x80 != 0;
    let channels = if hvl { usize::from(buf[8] >> 2) + 4 } else { 4 };

    if position_nr == 0 || position_nr > 1000 {
        return Err(format!("invalid position count {position_nr}"));
    }
    if track_length == 0 || track_length > TRACK_ROWS {
        return Err(format!("invalid track length {track_length}"));
    }
    if instrument_nr > 64 {
        return Err(format!("invalid instrument count {instrument_nr}"));
    }
    if channels > MAX_CHANNELS {
        return Err(format!("unsupported channel count {channels}"));
    }

    let mut restart = if hvl {
        (i32::from(buf[8] & 3) << 8) | i32::from(buf[9])
    } else {
        (i32::from(buf[8]) << 8) | i32::from(buf[9])
    };
    if restart >= position_nr as i32 {
        restart = position_nr as i32 - 1;
    }

    let (defstereo, mixgain) = if hvl {
        (usize::from(buf[15]).min(4), (i32::from(buf[14]) << 8) / 100)
    } else {
        // AHX has no panning information: use the full Amiga-style
        // left/right split and let the decoder narrow it afterwards.
        (4, (100 * 256) / 100)
    };

    let mut names = Names { buf, at: (usize::from(buf[4]) << 8) | usize::from(buf[5]) };
    let name = names.next();

    let mut r = Reader { buf, at: header_len };

    let mut subsongs = Vec::with_capacity(subsong_nr);
    for _ in 0..subsong_nr {
        let b = r.take(2)?;
        let start = (u16::from(b[0]) << 8) | u16::from(b[1]);
        subsongs.push(if usize::from(start) >= position_nr { 0 } else { start });
    }

    let mut positions = vec![SongPosition::default(); position_nr];
    for pos in &mut positions {
        for ch in 0..channels {
            let b = r.take(2)?;
            pos.track[ch] = b[0];
            pos.transpose[ch] = b[1] as i8;
        }
    }

    let mut tracks = vec![Step::default(); 256 * TRACK_ROWS];
    for track in 0..=track_nr {
        if blank_track_zero && track == 0 {
            continue;
        }
        for row in 0..track_length {
            let step = &mut tracks[track * TRACK_ROWS + row];
            if hvl {
                if r.peek()? == 0x3f {
                    r.take(1)?;
                    continue;
                }
                let b = r.take(5)?;
                *step = Step {
                    note: b[0],
                    instrument: b[1],
                    fx: b[2] >> 4,
                    fx_param: b[3],
                    fxb: b[2] & 0xf,
                    fxb_param: b[4],
                };
            } else {
                let b = r.take(3)?;
                *step = Step {
                    note: (b[0] >> 2) & 0x3f,
                    instrument: ((b[0] & 0x3) << 4) | (b[1] >> 4),
                    fx: b[1] & 0xf,
                    fx_param: b[2],
                    fxb: 0,
                    fxb_param: 0,
                };
            }
        }
    }

    let mut instruments = vec![Instrument::default()];
    for _ in 1..=instrument_nr {
        let b = r.take(22)?;
        let mut ins = Instrument {
            name: names.next(),
            volume: b[0],
            filter_speed: ((b[1] >> 3) & 0x1f) | ((b[12] >> 2) & 0x20),
            // The editors only produce 0..=5; larger values would shift by
            // a negative amount in the replayer.
            wave_length: (b[1] & 0x07).min(5),
            envelope: Envelope {
                a_frames: i16::from(b[2]),
                a_volume: i16::from(b[3]),
                d_frames: i16::from(b[4]),
                d_volume: i16::from(b[5]),
                s_frames: i16::from(b[6]),
                r_frames: i16::from(b[7]),
                r_volume: i16::from(b[8]),
            },
            filter_lower_limit: b[12] & 0x7f,
            vibrato_delay: b[13],
            hard_cut_release_frames: (b[14] >> 4) & 0x07,
            hard_cut_release: u8::from(b[14] & 0x80 != 0),
            vibrato_depth: b[14] & 0x0f,
            vibrato_speed: b[15],
            square_lower_limit: b[16],
            square_upper_limit: b[17],
            square_speed: b[18],
            filter_upper_limit: b[19] & 0x3f,
            plist_speed: i16::from(b[20]),
            plist: Vec::with_capacity(usize::from(b[21])),
        };
        for _ in 0..b[21] {
            let entry = if hvl {
                let e = r.take(5)?;
                PlistEntry {
                    fx: [(e[0] & 0xf) as i8, ((e[1] >> 3) & 0xf) as i8],
                    waveform: e[1] & 7,
                    fixed: i16::from((e[2] >> 6) & 1),
                    note: e[2] & 0x3f,
                    fx_param: [e[3] as i8, e[4] as i8],
                }
            } else {
                let e = r.take(4)?;
                let expand = |fx: u8| match fx {
                    6 => 12,
                    7 => 15,
                    other => other,
                };
                let k = expand((e[0] >> 5) & 7);
                let l = expand((e[0] >> 2) & 7);
                let mut params = [e[2], e[3]];
                // "Toggle filter" did not exist in version 0 modules.
                if buf[3] == 0 && l == 4 && params[0] & 0xf0 != 0 {
                    params[0] &= 0x0f;
                }
                if buf[3] == 0 && k == 4 && params[1] & 0xf0 != 0 {
                    params[1] &= 0x0f;
                }
                PlistEntry {
                    fx: [l as i8, k as i8],
                    waveform: ((e[0] << 1) & 6) | (e[1] >> 7),
                    fixed: i16::from((e[1] >> 6) & 1),
                    note: e[1] & 0x3f,
                    fx_param: [params[0] as i8, params[1] as i8],
                }
            };
            ins.plist.push(entry);
        }
        instruments.push(ins);
    }

    Ok(Song {
        name,
        is_hvl: hvl,
        version: if hvl { buf[3] } else { 0 },
        channels,
        restart,
        speed_multiplier: u32::from((buf[6] >> 5) & 3) + 1,
        track_length: track_length as i32,
        instrument_nr: instrument_nr as i32,
        subsongs,
        positions,
        tracks,
        instruments,
        defstereo,
        mixgain,
    })
}

// ---------------------------------------------------------------------------
// Playback state
// ---------------------------------------------------------------------------

/// Where a voice's looped waveform is copied from.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    /// Nothing valid: plays silence.
    None,
    /// Offset into the global wave table.
    Waves(usize),
    /// The voice's own pulse-width scratch buffer.
    Square,
}

#[derive(Clone)]
struct Voice {
    track: i16,
    next_track: i16,
    transpose: i16,
    next_transpose: i16,
    override_transpose: i16,
    adsr_volume: i32,
    adsr: Envelope,
    /// Index into `Song::instruments`; 0 is the silent placeholder.
    instrument: usize,
    sample_pos: u32,
    delta: u32,
    instr_period: u16,
    track_period: u16,
    vibrato_period: u16,
    wave_length: u16,
    note_max_volume: i16,
    perf_sub_volume: u16,
    new_waveform: bool,
    waveform: u8,
    plant_period: bool,
    voice_volume: u8,
    plant_square: bool,
    ignore_square: bool,
    fixed_note: bool,
    volume_slide_up: i16,
    volume_slide_down: i16,
    hard_cut: i16,
    hard_cut_release: bool,
    hard_cut_release_f: i16,
    period_slide_on: bool,
    period_slide_speed: i16,
    period_slide_period: i16,
    period_slide_limit: i16,
    period_slide_with_limit: bool,
    period_perf_slide_speed: i16,
    period_perf_slide_period: i16,
    period_perf_slide_on: bool,
    vibrato_delay: i16,
    vibrato_speed: i16,
    vibrato_current: i16,
    vibrato_depth: i16,
    square_on: bool,
    square_init: bool,
    square_wait: i16,
    square_lower_limit: i16,
    square_upper_limit: i16,
    square_pos: i16,
    square_sign: i16,
    square_sliding_in: bool,
    filter_on: bool,
    filter_init: bool,
    filter_wait: i16,
    filter_speed: i16,
    filter_upper_limit: i16,
    filter_lower_limit: i16,
    filter_pos: i16,
    filter_sign: i16,
    filter_sliding_in: bool,
    ignore_filter: i16,
    perf_current: i16,
    perf_speed: i16,
    perf_wait: i16,
    has_perf_list: bool,
    audio_source: Source,
    note_delay_on: bool,
    note_cut_on: bool,
    note_delay_wait: i16,
    note_cut_wait: i16,
    audio_period: i16,
    audio_volume: i16,
    wn_random: i32,
    square_temp: [i8; 0x80],
    /// One extra sample so index `VOICE_LEN` is valid, as in the C code.
    voice_buffer: [i8; VOICE_LEN + 1],
    voice_num: usize,
    track_master_volume: u8,
    pan: u32,
    set_pan: u32,
    pan_mult_left: u32,
    pan_mult_right: u32,
    ring_sample_pos: u32,
    ring_delta: u32,
    ring_mix_active: bool,
    ring_plant_period: bool,
    ring_base_period: i16,
    ring_audio_period: i16,
    ring_audio_source: Source,
    ring_new_waveform: bool,
    ring_waveform: u8,
    ring_fixed_period: bool,
    ring_voice_buffer: [i8; VOICE_LEN + 1],
}

impl Voice {
    fn new(voice_num: usize) -> Self {
        Self {
            track: 0,
            next_track: 0,
            transpose: 0,
            next_transpose: 0,
            override_transpose: 1000,
            adsr_volume: 0,
            adsr: Envelope::default(),
            instrument: 0,
            sample_pos: 0,
            delta: 1,
            instr_period: 0,
            track_period: 0,
            vibrato_period: 0,
            wave_length: 0,
            note_max_volume: 0,
            perf_sub_volume: 0,
            new_waveform: false,
            waveform: 0,
            plant_period: false,
            voice_volume: 0,
            plant_square: false,
            ignore_square: false,
            fixed_note: false,
            volume_slide_up: 0,
            volume_slide_down: 0,
            hard_cut: 0,
            hard_cut_release: false,
            hard_cut_release_f: 0,
            period_slide_on: false,
            period_slide_speed: 0,
            period_slide_period: 0,
            period_slide_limit: 0,
            period_slide_with_limit: false,
            period_perf_slide_speed: 0,
            period_perf_slide_period: 0,
            period_perf_slide_on: false,
            vibrato_delay: 0,
            vibrato_speed: 0,
            vibrato_current: 0,
            vibrato_depth: 0,
            square_on: false,
            square_init: false,
            square_wait: 0,
            square_lower_limit: 0,
            square_upper_limit: 0,
            square_pos: 0,
            square_sign: 0,
            square_sliding_in: false,
            filter_on: false,
            filter_init: false,
            filter_wait: 0,
            filter_speed: 0,
            filter_upper_limit: 0,
            filter_lower_limit: 0,
            filter_pos: 0,
            filter_sign: 0,
            filter_sliding_in: false,
            ignore_filter: 0,
            perf_current: 0,
            perf_speed: 0,
            perf_wait: 0,
            has_perf_list: false,
            audio_source: Source::None,
            note_delay_on: false,
            note_cut_on: false,
            note_delay_wait: 0,
            note_cut_wait: 0,
            audio_period: 0,
            audio_volume: 0,
            wn_random: 0x280,
            square_temp: [0; 0x80],
            voice_buffer: [0; VOICE_LEN + 1],
            voice_num,
            track_master_volume: 0x40,
            pan: 0,
            set_pan: 0,
            pan_mult_left: 0,
            pan_mult_right: 0,
            ring_sample_pos: 0,
            ring_delta: 0,
            ring_mix_active: false,
            ring_plant_period: false,
            ring_base_period: 0,
            ring_audio_period: 0,
            ring_audio_source: Source::None,
            ring_new_waveform: false,
            ring_waveform: 0,
            ring_fixed_period: false,
            ring_voice_buffer: [0; VOICE_LEN + 1],
        }
    }

    fn set_pan(&mut self, pan: u32) {
        let t = tables();
        self.pan = pan & 0xff;
        self.pan_mult_left = t.panning_left[self.pan as usize];
        self.pan_mult_right = t.panning_right[self.pan as usize];
    }

    /// `value >> (5 - wave_length)` for pulse-width parameters.
    fn square_shift(&self) -> u32 {
        5u32.saturating_sub(u32::from(self.wave_length))
    }
}

/// Song-level playback state (the mutable scalar half of `hvl_tune`).
#[derive(Clone)]
struct State {
    pos_jump: u16,
    tempo: i16,
    pos_nr: i16,
    step_wait_frames: i16,
    note_nr: i16,
    pos_jump_note: u16,
    get_new_position: bool,
    pattern_break: bool,
    song_end_reached: bool,
}

/// A loaded tune plus its replay state.
pub struct Tune {
    song: Song,
    state: State,
    voices: Vec<Voice>,
    frequency: u32,
    subsong: usize,
}

/// Snapshot of the replay state, used as a seek keyframe.
#[derive(Clone)]
pub struct Cursor {
    state: State,
    voices: Vec<Voice>,
}

impl Tune {
    pub fn load(buf: &[u8], frequency: u32) -> Result<Self, String> {
        let song = load(buf)?;
        let mut tune = Self {
            song,
            state: State {
                pos_jump: 0,
                tempo: 6,
                pos_nr: 0,
                step_wait_frames: 0,
                note_nr: 0,
                pos_jump_note: 0,
                get_new_position: true,
                pattern_break: false,
                song_end_reached: false,
            },
            voices: Vec::new(),
            frequency: frequency.max(1),
            subsong: 0,
        };
        tune.init_subsong(0);
        Ok(tune)
    }

    pub fn name(&self) -> &str {
        &self.song.name
    }

    pub fn is_hvl(&self) -> bool {
        self.song.is_hvl
    }

    pub fn channels(&self) -> usize {
        self.song.channels
    }

    /// Number of selectable songs: the main song plus the subsongs.
    pub fn song_count(&self) -> usize {
        self.song.subsongs.len() + 1
    }

    pub fn subsong(&self) -> usize {
        self.subsong
    }

    pub fn instrument_names(&self) -> impl Iterator<Item = &str> {
        self.song.instruments.iter().skip(1).map(|i| i.name.as_str())
    }

    pub fn position_count(&self) -> u32 {
        self.song.positions.len() as u32
    }

    pub fn track_length(&self) -> u32 {
        self.song.track_length as u32
    }

    pub fn position(&self) -> u32 {
        self.state.pos_nr.max(0) as u32
    }

    pub fn row(&self) -> u32 {
        self.state.note_nr.max(0) as u32
    }

    pub fn tempo(&self) -> i16 {
        self.state.tempo
    }

    /// True right after a tick that moved to another song position (or
    /// re-entered the current one through a jump).
    pub fn position_changed(&self) -> bool {
        self.state.get_new_position
    }

    pub fn song_end_reached(&self) -> bool {
        self.state.song_end_reached
    }

    pub fn clear_song_end(&mut self) {
        self.state.song_end_reached = false;
    }

    /// Current output volume of a voice, 0..=64.
    pub fn voice_volume(&self, channel: usize) -> u8 {
        self.voices.get(channel).map_or(0, |v| v.voice_volume)
    }

    /// Replayer ticks per second (50 Hz times the speed multiplier).
    pub fn ticks_per_second(&self) -> u32 {
        50 * self.song.speed_multiplier
    }

    /// Output frames produced per replayer tick.
    pub fn frames_per_tick(&self) -> usize {
        ((self.frequency / 50 / self.song.speed_multiplier) as usize).max(1)
    }

    /// Restarts playback at the beginning of song `nr` (0 = main song).
    pub fn init_subsong(&mut self, nr: usize) -> bool {
        if nr > self.song.subsongs.len() {
            return false;
        }
        self.subsong = nr;
        let pos_nr = if nr == 0 { 0 } else { self.song.subsongs[nr - 1] };
        self.state = State {
            pos_jump: 0,
            tempo: 6,
            pos_nr: pos_nr as i16,
            step_wait_frames: 0,
            note_nr: 0,
            pos_jump_note: 0,
            get_new_position: true,
            pattern_break: false,
            song_end_reached: false,
        };
        let left = STEREOPAN_LEFT[self.song.defstereo];
        let right = STEREOPAN_RIGHT[self.song.defstereo];
        self.voices = (0..MAX_CHANNELS)
            .map(|i| {
                let mut voice = Voice::new(i);
                // Amiga layout: channels 0 and 3 left, 1 and 2 right.
                let pan = if matches!(i % 4, 0 | 3) { left } else { right };
                voice.set_pan(pan);
                voice.set_pan = pan;
                voice
            })
            .collect();
        true
    }

    pub fn cursor(&self) -> Cursor {
        Cursor { state: self.state.clone(), voices: self.voices.clone() }
    }

    pub fn restore(&mut self, cursor: Cursor) {
        self.state = cursor.state;
        self.voices = cursor.voices;
    }

    /// Advances the song by one replayer tick without producing audio.
    pub fn tick(&mut self) {
        play_irq(&self.song, &mut self.state, &mut self.voices, self.frequency);
    }

    /// Advances one tick and appends its audio (interleaved stereo `i16`)
    /// to `out`.
    pub fn tick_and_mix(&mut self, out: &mut Vec<i16>) {
        self.tick();
        let frames = self.frames_per_tick();
        mix(&self.song, &mut self.voices, frames, out);
    }
}

// ---------------------------------------------------------------------------
// Replayer
// ---------------------------------------------------------------------------

fn process_stepfx_1(song: &Song, st: &mut State, voice: &mut Voice, fx: u8, fx_param: u8) {
    let mut param = i32::from(fx_param);
    match fx {
        // Position jump HI
        0x0 => {
            if (param & 0x0f) > 0 && (param & 0x0f) <= 9 {
                st.pos_jump = (param & 0xf) as u16;
            }
        }
        // Volume slide (+ tone portamento)
        0x5 | 0xa => {
            voice.volume_slide_down = (param & 0x0f) as i16;
            voice.volume_slide_up = (param >> 4) as i16;
        }
        // Panning
        0x7 => {
            if param > 127 {
                param -= 256;
            }
            voice.set_pan((param + 128) as u32);
            voice.set_pan = voice.pan;
        }
        // Position jump
        0xb => {
            st.pos_jump = (i32::from(st.pos_jump) * 100 + (param & 0x0f) + (param >> 4) * 10) as u16;
            st.pattern_break = true;
            if i32::from(st.pos_jump) <= i32::from(st.pos_nr) {
                st.song_end_reached = true;
            }
        }
        // Pattern break
        0xd => {
            st.pos_jump = (i32::from(st.pos_nr) + 1) as u16;
            st.pos_jump_note = ((param & 0x0f) + (param >> 4) * 10) as u16;
            st.pattern_break = true;
            if i32::from(st.pos_jump_note) > song.track_length {
                st.pos_jump_note = 0;
            }
        }
        // Extended commands: note cut
        0xe => {
            if param >> 4 == 0xc && (param & 0x0f) < i32::from(st.tempo) {
                voice.note_cut_wait = (param & 0x0f) as i16;
                if voice.note_cut_wait != 0 {
                    voice.note_cut_on = true;
                    voice.hard_cut_release = false;
                }
            }
        }
        // Speed
        0xf => {
            st.tempo = param as i16;
            if param == 0 {
                st.song_end_reached = true;
            }
        }
        _ => {}
    }
}

fn process_stepfx_2(voice: &mut Voice, fx: u8, fx_param: u8, note: &mut i32) {
    match fx {
        // Set squarewave offset
        0x9 => {
            voice.square_pos = (i32::from(fx_param) >> voice.square_shift()) as i16;
            voice.ignore_square = true;
        }
        // Tone portamento (0x3 falls through into 0x5 in the original)
        0x3 | 0x5 => {
            if fx == 0x3 && fx_param != 0 {
                voice.period_slide_speed = i16::from(fx_param);
            }
            if *note != 0 {
                let diff = period(i32::from(voice.track_period)) - period(*note);
                if diff + i32::from(voice.period_slide_period) != 0 {
                    voice.period_slide_limit = (-diff) as i16;
                }
            }
            voice.period_slide_on = true;
            voice.period_slide_with_limit = true;
            *note = 0;
        }
        _ => {}
    }
}

fn process_stepfx_3(song: &Song, voices: &mut [Voice], v: usize, fx: u8, fx_param: u8) {
    let mut param = i32::from(fx_param);
    let voice = &mut voices[v];
    match fx {
        // Portamento up (period slide down)
        0x1 => {
            voice.period_slide_speed = (-param) as i16;
            voice.period_slide_on = true;
            voice.period_slide_with_limit = false;
        }
        // Portamento down
        0x2 => {
            voice.period_slide_speed = param as i16;
            voice.period_slide_on = true;
            voice.period_slide_with_limit = false;
        }
        // Filter override
        0x4 => {
            if param == 0 || param == 0x40 {
                return;
            }
            if param < 0x40 {
                voice.ignore_filter = param as i16;
                return;
            }
            if param > 0x7f {
                return;
            }
            voice.filter_pos = (param - 0x40) as i16;
        }
        // Volume
        0xc => {
            if param <= 0x40 {
                voice.note_max_volume = param as i16;
                return;
            }
            param -= 0x50;
            if param < 0 {
                return;
            }
            if param <= 0x40 {
                for other in voices.iter_mut().take(song.channels) {
                    other.track_master_volume = param as u8;
                }
                return;
            }
            param -= 0xa0 - 0x50;
            if param < 0 {
                return;
            }
            if param <= 0x40 {
                voice.track_master_volume = param as u8;
            }
        }
        // Extended commands
        0xe => match param >> 4 {
            // Fineslide up / down
            0x1 => {
                voice.period_slide_period =
                    voice.period_slide_period.wrapping_sub((param & 0x0f) as i16);
                voice.plant_period = true;
            }
            0x2 => {
                voice.period_slide_period =
                    voice.period_slide_period.wrapping_add((param & 0x0f) as i16);
                voice.plant_period = true;
            }
            // Vibrato control
            0x4 => voice.vibrato_depth = (param & 0x0f) as i16,
            // Fine volume up / down
            0xa => {
                voice.note_max_volume = (voice.note_max_volume + (param & 0x0f) as i16).min(0x40);
            }
            0xb => {
                voice.note_max_volume = (voice.note_max_volume - (param & 0x0f) as i16).max(0);
            }
            // Misc flags (HVL 1.5+)
            0xf if song.version >= 1 && param & 0xf == 1 => {
                voice.override_transpose = voice.transpose;
            }
            _ => {}
        },
        _ => {}
    }
}

fn process_step(song: &Song, st: &mut State, voices: &mut [Voice], v: usize) {
    let voice = &mut voices[v];
    voice.volume_slide_up = 0;
    voice.volume_slide_down = 0;

    let track = usize::try_from(st.pos_nr)
        .ok()
        .and_then(|p| song.positions.get(p))
        .map_or(0, |p| i32::from(p.track[voice.voice_num]));
    let step = song.step(track, i32::from(st.note_nr));
    let mut note = i32::from(step.note);
    let instr = i32::from(step.instrument);

    // Note delay (1.6)
    let mut done_note_delay = false;
    if step.fx & 0xf == 0xe && step.fx_param & 0xf0 == 0xd0 {
        if voice.note_delay_on {
            voice.note_delay_on = false;
            done_note_delay = true;
        } else if i16::from(step.fx_param & 0x0f) < st.tempo {
            voice.note_delay_wait = i16::from(step.fx_param & 0x0f);
            if voice.note_delay_wait != 0 {
                voice.note_delay_on = true;
                return;
            }
        }
    }
    if !done_note_delay && step.fxb & 0xf == 0xe && step.fxb_param & 0xf0 == 0xd0 {
        if voice.note_delay_on {
            voice.note_delay_on = false;
        } else if i16::from(step.fxb_param & 0x0f) < st.tempo {
            voice.note_delay_wait = i16::from(step.fxb_param & 0x0f);
            if voice.note_delay_wait != 0 {
                voice.note_delay_on = true;
                return;
            }
        }
    }

    if note != 0 {
        voice.override_transpose = 1000;
    }

    process_stepfx_1(song, st, voice, step.fx & 0xf, step.fx_param);
    process_stepfx_1(song, st, voice, step.fxb & 0xf, step.fxb_param);

    if instr != 0 && instr <= song.instrument_nr {
        let ins = &song.instruments[instr as usize];
        let env = ins.envelope;

        // 1.4: reset panning to last set position
        voice.set_pan(voice.set_pan);

        voice.period_slide_speed = 0;
        voice.period_slide_period = 0;
        voice.period_slide_limit = 0;

        voice.perf_sub_volume = 0x40;
        voice.adsr_volume = 0;
        voice.instrument = instr as usize;
        voice.sample_pos = 0;

        let a = i32::from(env.a_volume);
        let d = i32::from(env.d_volume);
        let r = i32::from(env.r_volume);
        voice.adsr.a_frames = env.a_frames;
        voice.adsr.a_volume =
            (if env.a_frames != 0 { a * 256 / i32::from(env.a_frames) } else { a * 256 }) as i16;
        voice.adsr.d_frames = env.d_frames;
        voice.adsr.d_volume =
            (if env.d_frames != 0 { (d - a) * 256 / i32::from(env.d_frames) } else { d * 256 }) as i16;
        voice.adsr.s_frames = env.s_frames;
        voice.adsr.r_frames = env.r_frames;
        voice.adsr.r_volume =
            (if env.r_frames != 0 { (r - d) * 256 / i32::from(env.r_frames) } else { r * 256 }) as i16;

        voice.wave_length = u16::from(ins.wave_length);
        voice.note_max_volume = i16::from(ins.volume);

        voice.vibrato_current = 0;
        voice.vibrato_delay = i16::from(ins.vibrato_delay);
        voice.vibrato_depth = i16::from(ins.vibrato_depth);
        voice.vibrato_speed = i16::from(ins.vibrato_speed);
        voice.vibrato_period = 0;

        voice.hard_cut_release = ins.hard_cut_release != 0;
        voice.hard_cut = i16::from(ins.hard_cut_release_frames);

        voice.ignore_square = false;
        voice.square_sliding_in = false;
        voice.square_wait = 0;
        voice.square_on = false;

        let shift = voice.square_shift();
        let mut square_lower = i16::from(ins.square_lower_limit) >> shift;
        let mut square_upper = i16::from(ins.square_upper_limit) >> shift;
        if square_upper < square_lower {
            std::mem::swap(&mut square_upper, &mut square_lower);
        }
        voice.square_upper_limit = square_upper;
        voice.square_lower_limit = square_lower;

        voice.ignore_filter = 0;
        voice.filter_wait = 0;
        voice.filter_on = false;
        voice.filter_sliding_in = false;

        let mut d6 = i16::from(ins.filter_speed);
        let mut d3 = i16::from(ins.filter_lower_limit);
        let mut d4 = i16::from(ins.filter_upper_limit);
        if d3 & 0x80 != 0 {
            d6 |= 0x20;
        }
        if d4 & 0x80 != 0 {
            d6 |= 0x40;
        }
        voice.filter_speed = d6;
        d3 &= !0x80;
        d4 &= !0x80;
        if d3 > d4 {
            std::mem::swap(&mut d3, &mut d4);
        }
        voice.filter_upper_limit = d4;
        voice.filter_lower_limit = d3;
        voice.filter_pos = 32;

        voice.perf_wait = 0;
        voice.perf_current = 0;
        voice.perf_speed = ins.plist_speed;
        voice.has_perf_list = true;

        // No ring modulation
        voice.ring_mix_active = false;
        voice.ring_sample_pos = 0;
        voice.ring_plant_period = false;
        voice.ring_new_waveform = false;
    }

    voice.period_slide_on = false;

    process_stepfx_2(voice, step.fx & 0xf, step.fx_param, &mut note);
    process_stepfx_2(voice, step.fxb & 0xf, step.fxb_param, &mut note);

    if note != 0 {
        voice.track_period = note as u16;
        voice.plant_period = true;
    }

    process_stepfx_3(song, voices, v, step.fx & 0xf, step.fx_param);
    process_stepfx_3(song, voices, v, step.fxb & 0xf, step.fxb_param);
}

fn plist_command_parse(voice: &mut Voice, fx: u8, fx_param: u8) {
    let mut param = i32::from(fx_param);
    match fx {
        // Set filter
        0 => {
            if param > 0 && param < 0x40 {
                if voice.ignore_filter != 0 {
                    voice.filter_pos = voice.ignore_filter;
                    voice.ignore_filter = 0;
                } else {
                    voice.filter_pos = param as i16;
                }
                voice.new_waveform = true;
            }
        }
        // Slide up / down
        1 => {
            voice.period_perf_slide_speed = param as i16;
            voice.period_perf_slide_on = true;
        }
        2 => {
            voice.period_perf_slide_speed = (-param) as i16;
            voice.period_perf_slide_on = true;
        }
        // Init square modulation
        3 => {
            if voice.ignore_square {
                voice.ignore_square = false;
            } else {
                voice.square_pos = (param >> voice.square_shift()) as i16;
            }
        }
        // Start/stop modulation
        4 => {
            if param == 0 {
                voice.square_on = !voice.square_on;
                voice.square_init = voice.square_on;
                voice.square_sign = 1;
            } else {
                if param & 0x0f != 0 {
                    voice.square_on = !voice.square_on;
                    voice.square_init = voice.square_on;
                    voice.square_sign = if param & 0x0f == 0x0f { -1 } else { 1 };
                }
                if param & 0xf0 != 0 {
                    voice.filter_on = !voice.filter_on;
                    voice.filter_init = voice.filter_on;
                    voice.filter_sign = if param & 0xf0 == 0xf0 { -1 } else { 1 };
                }
            }
        }
        // Jump to step
        5 => voice.perf_current = param as i16,
        // Ring modulate with triangle (7) / sawtooth (8)
        7 | 8 => {
            if (1..=0x3c).contains(&param) {
                voice.ring_base_period = param as i16;
                voice.ring_fixed_period = true;
            } else if (0x81..=0xbc).contains(&param) {
                voice.ring_base_period = (param - 0x80) as i16;
                voice.ring_fixed_period = false;
            } else {
                voice.ring_base_period = 0;
                voice.ring_fixed_period = false;
                voice.ring_new_waveform = false;
                voice.ring_audio_source = Source::None;
                voice.ring_mix_active = false;
                return;
            }
            voice.ring_waveform = fx - 7;
            voice.ring_new_waveform = true;
            voice.ring_plant_period = true;
        }
        // Panning (HivelyTracker 1.4)
        9 => {
            if param > 127 {
                param -= 256;
            }
            voice.set_pan((param + 128) as u32);
        }
        // Volume
        12 => {
            if param <= 0x40 {
                voice.note_max_volume = param as i16;
                return;
            }
            param -= 0x50;
            if param < 0 {
                return;
            }
            if param <= 0x40 {
                voice.perf_sub_volume = param as u16;
                return;
            }
            param -= 0xa0 - 0x50;
            if param < 0 {
                return;
            }
            if param <= 0x40 {
                voice.track_master_volume = param as u8;
            }
        }
        // Set speed
        15 => {
            voice.perf_speed = param as i16;
            voice.perf_wait = param as i16;
        }
        _ => {}
    }
}

/// Offset of a waveform inside the wave table, or `Source::None` if the
/// (file-controlled) parameters point outside it.
fn waves_source(base: usize, filter_pos: i16, extra: usize, len: usize) -> Source {
    let offset = base as i64 + (i64::from(filter_pos) - 0x20) * BLOCK as i64 + extra as i64;
    match usize::try_from(offset) {
        Ok(offset) if offset + len <= WAVES_SIZE => Source::Waves(offset),
        _ => Source::None,
    }
}

fn process_frame(song: &Song, st: &mut State, voices: &mut [Voice], v: usize) {
    if voices[v].note_delay_on {
        if voices[v].note_delay_wait <= 0 {
            process_step(song, st, voices, v);
        } else {
            voices[v].note_delay_wait -= 1;
        }
    }

    let voice = &mut voices[v];
    let ins = &song.instruments[voice.instrument];
    let tempo = i32::from(st.tempo);

    if voice.hard_cut != 0 {
        let next_instrument = if i32::from(st.note_nr) + 1 < song.track_length {
            song.step(i32::from(voice.track), i32::from(st.note_nr) + 1).instrument
        } else {
            song.step(i32::from(voice.next_track), 0).instrument
        };
        if next_instrument != 0 {
            let d1 = (tempo - i32::from(voice.hard_cut)).max(0);
            if !voice.note_cut_on {
                voice.note_cut_on = true;
                voice.note_cut_wait = d1 as i16;
                voice.hard_cut_release_f = (-(d1 - tempo)) as i16;
            } else {
                voice.hard_cut = 0;
            }
        }
    }

    if voice.note_cut_on {
        if voice.note_cut_wait <= 0 {
            voice.note_cut_on = false;
            if voice.hard_cut_release {
                let target = i32::from(ins.envelope.r_volume) << 8;
                // (The C code divides by zero here for a zero tempo.)
                voice.adsr.r_volume = (-(voice.adsr_volume - target))
                    .checked_div(i32::from(voice.hard_cut_release_f))
                    .unwrap_or(0) as i16;
                voice.adsr.r_frames = voice.hard_cut_release_f;
                voice.adsr.a_frames = 0;
                voice.adsr.d_frames = 0;
                voice.adsr.s_frames = 0;
            } else {
                voice.note_max_volume = 0;
            }
        } else {
            voice.note_cut_wait -= 1;
        }
    }

    // ADSR envelope
    if voice.adsr.a_frames != 0 {
        voice.adsr_volume = voice.adsr_volume.wrapping_add(i32::from(voice.adsr.a_volume));
        voice.adsr.a_frames -= 1;
        if voice.adsr.a_frames <= 0 {
            voice.adsr_volume = i32::from(ins.envelope.a_volume) << 8;
        }
    } else if voice.adsr.d_frames != 0 {
        voice.adsr_volume = voice.adsr_volume.wrapping_add(i32::from(voice.adsr.d_volume));
        voice.adsr.d_frames -= 1;
        if voice.adsr.d_frames <= 0 {
            voice.adsr_volume = i32::from(ins.envelope.d_volume) << 8;
        }
    } else if voice.adsr.s_frames != 0 {
        voice.adsr.s_frames -= 1;
    } else if voice.adsr.r_frames != 0 {
        voice.adsr_volume = voice.adsr_volume.wrapping_add(i32::from(voice.adsr.r_volume));
        voice.adsr.r_frames -= 1;
        if voice.adsr.r_frames <= 0 {
            voice.adsr_volume = i32::from(ins.envelope.r_volume) << 8;
        }
    }

    // Volume slide
    voice.note_max_volume =
        (voice.note_max_volume + voice.volume_slide_up - voice.volume_slide_down).clamp(0, 0x40);

    // Portamento
    if voice.period_slide_on {
        if voice.period_slide_with_limit {
            let mut d0 = i32::from(voice.period_slide_period) - i32::from(voice.period_slide_limit);
            let mut d2 = i32::from(voice.period_slide_speed);
            if d0 > 0 {
                d2 = -d2;
            }
            if d0 != 0 {
                let d3 = (d0 + d2) ^ d0;
                d0 = if d3 >= 0 {
                    i32::from(voice.period_slide_period) + d2
                } else {
                    i32::from(voice.period_slide_limit)
                };
                voice.period_slide_period = d0 as i16;
                voice.plant_period = true;
            }
        } else {
            voice.period_slide_period = voice.period_slide_period.wrapping_add(voice.period_slide_speed);
            voice.plant_period = true;
        }
    }

    // Vibrato
    if voice.vibrato_depth != 0 {
        if voice.vibrato_delay <= 0 {
            let wave = i32::from(VIB_TAB[(voice.vibrato_current & 0x3f) as usize]);
            voice.vibrato_period = ((wave * i32::from(voice.vibrato_depth)) >> 7) as u16;
            voice.plant_period = true;
            voice.vibrato_current = (voice.vibrato_current.wrapping_add(voice.vibrato_speed)) & 0x3f;
        } else {
            voice.vibrato_delay -= 1;
        }
    }

    // Performance list
    if voice.has_perf_list {
        let entry = usize::try_from(voice.perf_current).ok().and_then(|i| ins.plist.get(i)).copied();
        if let Some(entry) = entry {
            let signed_overflow = voice.perf_wait == 128;
            voice.perf_wait = voice.perf_wait.wrapping_sub(1);
            if signed_overflow || (voice.perf_wait as i8) <= 0 {
                voice.perf_current += 1;
                voice.perf_wait = voice.perf_speed;
                if entry.waveform != 0 {
                    voice.waveform = entry.waveform - 1;
                    voice.new_waveform = true;
                    voice.period_perf_slide_speed = 0;
                    voice.period_perf_slide_period = 0;
                }
                // Holdwave
                voice.period_perf_slide_on = false;
                for i in 0..2 {
                    plist_command_parse(voice, entry.fx[i] as u8, entry.fx_param[i] as u8);
                }
                // GetNote
                if entry.note != 0 {
                    voice.instr_period = u16::from(entry.note);
                    voice.plant_period = true;
                    voice.fixed_note = entry.fixed != 0;
                }
            }
        } else if voice.perf_wait != 0 {
            voice.perf_wait = voice.perf_wait.wrapping_sub(1);
        } else {
            voice.period_perf_slide_speed = 0;
        }
    }

    // Performance portamento
    if voice.period_perf_slide_on {
        voice.period_perf_slide_period =
            voice.period_perf_slide_period.wrapping_sub(voice.period_perf_slide_speed);
        if voice.period_perf_slide_period != 0 {
            voice.plant_period = true;
        }
    }

    // Pulse-width modulation
    if voice.waveform == 2 && voice.square_on {
        voice.square_wait = voice.square_wait.wrapping_sub(1);
        if voice.square_wait <= 0 {
            let d1 = voice.square_lower_limit;
            let d2 = voice.square_upper_limit;
            let mut d3 = voice.square_pos;
            if voice.square_init {
                voice.square_init = false;
                if d3 <= d1 {
                    voice.square_sliding_in = true;
                    voice.square_sign = 1;
                } else if d3 >= d2 {
                    voice.square_sliding_in = true;
                    voice.square_sign = -1;
                }
            }
            if d1 == d3 || d2 == d3 {
                if voice.square_sliding_in {
                    voice.square_sliding_in = false;
                } else {
                    voice.square_sign = -voice.square_sign;
                }
            }
            d3 = d3.wrapping_add(voice.square_sign);
            voice.square_pos = d3;
            voice.plant_square = true;
            voice.square_wait = i16::from(ins.square_speed);
        }
    }

    // Filter modulation
    if voice.filter_on {
        voice.filter_wait = voice.filter_wait.wrapping_sub(1);
        if voice.filter_wait <= 0 {
            let d1 = voice.filter_lower_limit;
            let d2 = voice.filter_upper_limit;
            let mut d3 = voice.filter_pos;
            if voice.filter_init {
                voice.filter_init = false;
                if d3 <= d1 {
                    voice.filter_sliding_in = true;
                    voice.filter_sign = 1;
                } else if d3 >= d2 {
                    voice.filter_sliding_in = true;
                    voice.filter_sign = -1;
                }
            }
            let f_max = if voice.filter_speed < 4 { 5 - voice.filter_speed } else { 1 };
            for _ in 0..f_max {
                if d1 == d3 || d2 == d3 {
                    if voice.filter_sliding_in {
                        voice.filter_sliding_in = false;
                    } else {
                        voice.filter_sign = -voice.filter_sign;
                    }
                }
                d3 = d3.wrapping_add(voice.filter_sign);
            }
            voice.filter_pos = d3.clamp(1, 63);
            voice.new_waveform = true;
            voice.filter_wait = (voice.filter_speed - 3).max(1);
        }
    }

    let wave_length = usize::from(voice.wave_length).min(5);
    let waves = &tables().waves;

    if voice.waveform == 2 || voice.plant_square {
        // Build the pulse wave for the current width from the square bank.
        let mut x = i32::from(voice.square_pos) << voice.square_shift();
        if x > 0x20 {
            x = 0x40 - x;
        }
        let row = if x > 0 { ((x - 1) as usize) << 7 } else { 0 };
        let delta = 32usize >> wave_length;
        let count = (1usize << wave_length) * 4;
        let start = match waves_source(WO_SQUARES, voice.filter_pos, row, (count - 1) * delta + 1) {
            Source::Waves(start) => Some(start),
            _ => None,
        };
        for i in 0..count {
            voice.square_temp[i] = start.map_or(0, |start| waves[start + i * delta]);
        }
        voice.new_waveform = true;
        voice.waveform = 2;
        voice.plant_square = false;
    }

    if voice.waveform == 3 {
        voice.new_waveform = true;
    }

    if voice.ring_new_waveform {
        if voice.ring_waveform > 1 {
            voice.ring_waveform = 1;
        }
        let base = if voice.ring_waveform == 0 { WO_TRIANGLE_04 } else { WO_SAWTOOTH_04 };
        voice.ring_audio_source = Source::Waves(base + WAVE_OFFSETS[wave_length]);
    }

    if voice.new_waveform {
        let loop_len = 4usize << wave_length;
        voice.audio_source = match voice.waveform {
            0 => waves_source(WO_TRIANGLE_04, voice.filter_pos, WAVE_OFFSETS[wave_length], loop_len),
            1 => waves_source(WO_SAWTOOTH_04, voice.filter_pos, WAVE_OFFSETS[wave_length], loop_len),
            2 => Source::Square,
            3 => {
                // Pick a random window of the noise and advance the RNG.
                let random = (voice.wn_random & (2 * 0x280 - 1) & !1) as usize;
                let source = waves_source(WO_WHITENOISE, voice.filter_pos, random, VOICE_LEN);
                let x = voice.wn_random.wrapping_add(2_239_384);
                voice.wn_random =
                    ((((x >> 8) | (x.wrapping_shl(24))).wrapping_add(782_323)) ^ 75).wrapping_sub(6735);
                source
            }
            _ => Source::None,
        };
    }

    // Ring modulation period
    if voice.ring_audio_source != Source::None {
        let mut p = i32::from(voice.ring_base_period);
        if !voice.ring_fixed_period {
            let transpose = if voice.override_transpose != 1000 {
                voice.override_transpose
            } else {
                voice.transpose
            };
            p = i32::from((p + i32::from(transpose) + i32::from(voice.track_period) - 1) as i16);
        }
        p = period(p.clamp(0, 5 * 12));
        if !voice.ring_fixed_period {
            p = i32::from((p + i32::from(voice.period_slide_period)) as i16);
        }
        p = i32::from(
            (p + i32::from(voice.period_perf_slide_period) + i32::from(voice.vibrato_period)) as i16,
        );
        voice.ring_audio_period = p.clamp(0x0071, 0x0d60) as i16;
    }

    // Normal period
    let mut p = i32::from(voice.instr_period as i16);
    if !voice.fixed_note {
        let transpose =
            if voice.override_transpose != 1000 { voice.override_transpose } else { voice.transpose };
        p = i32::from((p + i32::from(transpose) + i32::from(voice.track_period) - 1) as i16);
    }
    p = period(p.clamp(0, 5 * 12));
    if !voice.fixed_note {
        p = i32::from((p + i32::from(voice.period_slide_period)) as i16);
    }
    p = i32::from(
        (p + i32::from(voice.period_perf_slide_period) + i32::from(voice.vibrato_period)) as i16,
    );
    voice.audio_period = p.clamp(0x0071, 0x0d60) as i16;

    let volume = (voice.adsr_volume >> 8).wrapping_mul(i32::from(voice.note_max_volume)) >> 6;
    let volume = volume.wrapping_mul(i32::from(voice.perf_sub_volume)) >> 6;
    let volume = volume.wrapping_mul(i32::from(voice.track_master_volume)) >> 6;
    voice.audio_volume = volume as i16;
}

/// 16.16 fixed-point step through the voice buffer for an Amiga period.
fn period_to_delta(period: i16, frequency: u32) -> u32 {
    // Single-precision division, as in the C macro `Period2Freq`.
    let freq2 = f64::from((3_546_897.0f32 * 65_536.0f32) / f32::from(period.max(1)));
    let mut delta = (freq2 / f64::from(frequency)) as u32;
    if delta > VOICE_LIMIT {
        delta -= VOICE_LIMIT;
    }
    delta.max(1)
}

fn fill_loop(buffer: &mut [i8; VOICE_LEN + 1], source: &[i8]) {
    if source.is_empty() {
        buffer.fill(0);
        return;
    }
    for chunk in buffer[..VOICE_LEN].chunks_mut(source.len()) {
        chunk.copy_from_slice(&source[..chunk.len()]);
    }
    buffer[VOICE_LEN] = buffer[0];
}

fn set_audio(voice: &mut Voice, frequency: u32) {
    voice.voice_volume = voice.audio_volume as u8;

    if voice.plant_period {
        voice.plant_period = false;
        voice.delta = period_to_delta(voice.audio_period, frequency);
    }

    let waves = &tables().waves;
    let loop_len = 4usize << usize::from(voice.wave_length).min(5);

    if voice.new_waveform {
        match voice.audio_source {
            Source::None => voice.voice_buffer.fill(0),
            Source::Square => {
                let square = voice.square_temp;
                fill_loop(&mut voice.voice_buffer, &square[..loop_len]);
            }
            Source::Waves(offset) => {
                let len = if voice.waveform == 3 { VOICE_LEN } else { loop_len };
                match waves.get(offset..offset + len) {
                    Some(source) => fill_loop(&mut voice.voice_buffer, source),
                    None => voice.voice_buffer.fill(0),
                }
            }
        }
    }

    // Ring modulation
    if voice.ring_plant_period {
        voice.ring_plant_period = false;
        voice.ring_delta = period_to_delta(voice.ring_audio_period, frequency);
    }
    if voice.ring_new_waveform {
        let source = match voice.ring_audio_source {
            Source::Waves(offset) => waves.get(offset..offset + loop_len),
            _ => None,
        };
        match source {
            Some(source) => fill_loop(&mut voice.ring_voice_buffer, source),
            None => voice.ring_voice_buffer.fill(0),
        }
        voice.ring_mix_active = true;
    }
}

fn play_irq(song: &Song, st: &mut State, voices: &mut [Voice], frequency: u32) {
    let channels = song.channels;
    let position_nr = song.position_nr();

    // A jump outside the position list is undefined in the original; treat
    // it like running off the end of the song.
    if !(0..position_nr).contains(&i32::from(st.pos_nr)) {
        st.song_end_reached = true;
        st.pos_nr = song.restart as i16;
    }

    if st.step_wait_frames == 0 {
        if st.get_new_position {
            let pos = st.pos_nr as usize;
            let next = if pos + 1 == song.positions.len() { 0 } else { pos + 1 };
            for (i, voice) in voices.iter_mut().enumerate().take(channels) {
                voice.track = i16::from(song.positions[pos].track[i]);
                voice.transpose = i16::from(song.positions[pos].transpose[i]);
                voice.next_track = i16::from(song.positions[next].track[i]);
                voice.next_transpose = i16::from(song.positions[next].transpose[i]);
            }
            st.get_new_position = false;
        }
        for v in 0..channels {
            process_step(song, st, voices, v);
        }
        st.step_wait_frames = st.tempo;
    }

    for v in 0..channels {
        process_frame(song, st, voices, v);
    }

    st.step_wait_frames = st.step_wait_frames.wrapping_sub(1);
    if st.step_wait_frames == 0 {
        if !st.pattern_break {
            st.note_nr += 1;
            if i32::from(st.note_nr) >= song.track_length {
                st.pos_jump = (i32::from(st.pos_nr) + 1) as u16;
                st.pos_jump_note = 0;
                st.pattern_break = true;
            }
        }
        if st.pattern_break {
            st.pattern_break = false;
            st.pos_nr = st.pos_jump as i16;
            st.note_nr = st.pos_jump_note as i16;
            if !(0..position_nr).contains(&i32::from(st.pos_nr)) {
                st.song_end_reached = true;
                st.pos_nr = song.restart as i16;
            }
            st.pos_jump_note = 0;
            st.pos_jump = 0;
            st.get_new_position = true;
        }
    }

    for voice in voices.iter_mut().take(channels) {
        set_audio(voice, frequency);
    }
}

fn mix(song: &Song, voices: &mut [Voice], frames: usize, out: &mut Vec<i16>) {
    let voices = &mut voices[..song.channels];
    out.reserve(frames * 2);
    for _ in 0..frames {
        let mut a = 0i32;
        let mut b = 0i32;
        for voice in voices.iter_mut() {
            if voice.sample_pos >= VOICE_LIMIT {
                voice.sample_pos -= VOICE_LIMIT;
            }
            let sample =
                i32::from(voice.voice_buffer[((voice.sample_pos >> 16) as usize).min(VOICE_LEN)]);
            let volume = i32::from(voice.voice_volume);
            let j = if voice.ring_mix_active {
                if voice.ring_sample_pos >= VOICE_LIMIT {
                    voice.ring_sample_pos -= VOICE_LIMIT;
                }
                let ring = i32::from(
                    voice.ring_voice_buffer[((voice.ring_sample_pos >> 16) as usize).min(VOICE_LEN)],
                );
                voice.ring_sample_pos = voice.ring_sample_pos.wrapping_add(voice.ring_delta.max(1));
                ((sample * ring) >> 7) * volume
            } else {
                sample * volume
            };
            a = a.wrapping_add(j.wrapping_mul(voice.pan_mult_left as i32) >> 7);
            b = b.wrapping_add(j.wrapping_mul(voice.pan_mult_right as i32) >> 7);
            voice.sample_pos = voice.sample_pos.wrapping_add(voice.delta);
        }
        a = a.wrapping_mul(song.mixgain) >> 8;
        b = b.wrapping_mul(song.mixgain) >> 8;
        out.push(a.clamp(-0x8000, 0x7fff) as i16);
        out.push(b.clamp(-0x8000, 0x7fff) as i16);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fnv1a(bytes: impl Iterator<Item = u8>) -> u64 {
        bytes.fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
        })
    }

    /// The wave table was verified sample-for-sample against the C
    /// reference; this pins it so a refactor cannot silently change the
    /// sound. It only uses basic IEEE arithmetic, so the value is the same
    /// on every platform.
    #[test]
    fn wave_table_is_pinned() {
        let waves = &tables().waves;
        assert_eq!(waves.len(), WAVES_SIZE);
        assert_eq!(fnv1a(waves.iter().map(|&s| s as u8)), WAVE_TABLE_HASH);
    }

    const WAVE_TABLE_HASH: u64 = 1_432_299_088_669_679_921;

    #[test]
    fn unfiltered_waveforms_have_expected_shape() {
        let waves = &tables().waves;
        assert_eq!(&waves[WO_SAWTOOTH_04..WO_SAWTOOTH_04 + 4], &[-128, -43, 42, 127]);
        assert_eq!(&waves[WO_TRIANGLE_04..WO_TRIANGLE_04 + 4], &[0, 127, 0, -128]);
        // Narrowest pulse: 126 low samples, 2 high.
        let square = &waves[WO_SQUARES..WO_SQUARES + 0x80];
        assert_eq!(square.iter().filter(|&&s| s == 127).count(), 2);
        assert_eq!(square.iter().filter(|&&s| s == -128).count(), 126);
    }

    #[test]
    fn panning_is_symmetric_at_the_extremes() {
        let t = tables();
        assert_eq!(t.panning_left[255], 0);
        assert_eq!(t.panning_right[0], 0);
        assert!(t.panning_left[0] >= 254);
        assert!(t.panning_right[255] >= 254);
    }

    #[test]
    fn period_lookup_is_bounds_checked() {
        assert_eq!(period(1), 0x0d60);
        assert_eq!(period(60), 0x0071);
        assert_eq!(period(61), 0);
        assert_eq!(period(-1), 0);
        assert_eq!(period(255), 0);
    }
}
