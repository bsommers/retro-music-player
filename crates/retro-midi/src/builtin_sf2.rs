//! Generates the built-in "Retro Chip GM" SoundFont entirely in code.
//!
//! The result is a complete SoundFont 2.01 file: 128 General MIDI melodic
//! presets in bank 0 and a standard drum kit in bank 128. Melodic voices are
//! band-limited single-cycle waveforms (pulse, saw, triangle, sine, drawbar
//! organ) shaped with SF2 envelope, filter and vibrato generators; drums are
//! short synthesised one-shots. Nothing is read from disk or the network, and
//! the output is byte-for-byte deterministic.

use std::f64::consts::PI;
use std::io::Cursor;
use std::sync::{Arc, OnceLock};

use rustysynth::SoundFont;

// ---------------------------------------------------------------------------
// SF2 generator operators used here (SoundFont 2.01 spec, section 8.1.2).
// ---------------------------------------------------------------------------
const GEN_VIB_LFO_TO_PITCH: u16 = 6;
const GEN_INITIAL_FILTER_FC: u16 = 8;
const GEN_MOD_ENV_TO_FILTER_FC: u16 = 11;
const GEN_CHORUS_SEND: u16 = 15;
const GEN_REVERB_SEND: u16 = 16;
const GEN_PAN: u16 = 17;
const GEN_DELAY_VIB_LFO: u16 = 23;
const GEN_FREQ_VIB_LFO: u16 = 24;
const GEN_DECAY_MOD_ENV: u16 = 28;
const GEN_SUSTAIN_MOD_ENV: u16 = 29;
const GEN_RELEASE_MOD_ENV: u16 = 30;
const GEN_ATTACK_VOL_ENV: u16 = 34;
const GEN_DECAY_VOL_ENV: u16 = 36;
const GEN_SUSTAIN_VOL_ENV: u16 = 37;
const GEN_RELEASE_VOL_ENV: u16 = 38;
const GEN_INSTRUMENT: u16 = 41;
const GEN_KEY_RANGE: u16 = 43;
const GEN_INITIAL_ATTENUATION: u16 = 48;
const GEN_COARSE_TUNE: u16 = 51;
const GEN_FINE_TUNE: u16 = 52;
const GEN_SAMPLE_ID: u16 = 53;
const GEN_SAMPLE_MODES: u16 = 54;
const GEN_EXCLUSIVE_CLASS: u16 = 57;
const GEN_OVERRIDING_ROOT_KEY: u16 = 58;

/// Zero samples the spec requires after every sample.
const SAMPLE_PADDING: usize = 46;
const DRUM_RATE: u32 = 32_000;

// ---------------------------------------------------------------------------
// Voice definitions
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Wave {
    /// Square wave (50% pulse).
    P50,
    /// 25% pulse.
    P25,
    /// 12.5% pulse: thin and nasal.
    P12,
    Saw,
    Tri,
    Sine,
    /// Additive drawbar-organ spectrum.
    Organ,
    /// Looped white noise (unpitched effects).
    Noise,
}

const PITCHED_WAVES: [Wave; 7] =
    [Wave::P50, Wave::P25, Wave::P12, Wave::Saw, Wave::Tri, Wave::Sine, Wave::Organ];

/// Root keys of the multisampled wavetables: one per octave so that each
/// table can carry as many harmonics as fit below the aliasing limit.
const ROOT_KEYS: [u8; 9] = [24, 36, 48, 60, 72, 84, 96, 108, 120];

/// Volume envelope: attack seconds, decay seconds (time to fall 100 dB),
/// sustain attenuation in centibels, release seconds.
#[derive(Clone, Copy)]
struct Env {
    a: f32,
    d: f32,
    s: i16,
    r: f32,
}

const fn env(a: f32, d: f32, s: i16, r: f32) -> Env {
    Env { a, d, s, r }
}

const PIANO: Env = env(0.002, 4.0, 1000, 0.35);
const EPIANO: Env = env(0.002, 5.0, 1000, 0.40);
const BELL: Env = env(0.001, 3.0, 1000, 1.20);
const MALLET: Env = env(0.001, 1.2, 1000, 0.50);
const ORGAN: Env = env(0.006, 0.1, 0, 0.07);
const PLUCK: Env = env(0.002, 2.5, 1000, 0.25);
const MUTED: Env = env(0.001, 0.6, 1000, 0.10);
const BASS: Env = env(0.003, 3.5, 1000, 0.12);
const SYNBASS: Env = env(0.003, 1.5, 250, 0.10);
const BOWED: Env = env(0.07, 0.5, 30, 0.25);
const ENSEMBLE: Env = env(0.18, 0.5, 20, 0.50);
const PIZZ: Env = env(0.001, 0.5, 1000, 0.20);
const BRASS: Env = env(0.035, 0.4, 60, 0.12);
const REED: Env = env(0.025, 0.3, 40, 0.10);
const PIPE: Env = env(0.04, 0.3, 30, 0.12);
const LEAD: Env = env(0.004, 0.3, 40, 0.09);
const PAD: Env = env(0.45, 1.0, 30, 1.20);
const FX: Env = env(0.05, 3.0, 200, 1.50);
const PERC: Env = env(0.001, 0.35, 1000, 0.20);
const SWELL: Env = env(0.9, 0.3, 0, 0.30);

struct Patch {
    name: &'static str,
    wave: Wave,
    env: Env,
    /// Low-pass cutoff in Hz; 0 leaves the filter fully open.
    fc: u32,
    /// Filter-envelope depth in cents (decays back to `fc`); 0 disables.
    fenv: i16,
    /// Optional second layer: waveform and detune in cents.
    layer: Option<(Wave, i16)>,
    /// Delayed vibrato depth in cents.
    vib: i16,
    /// Octave transposition.
    oct: i8,
}

#[allow(clippy::too_many_arguments)]
const fn p(
    name: &'static str,
    wave: Wave,
    env: Env,
    fc: u32,
    fenv: i16,
    layer: Option<(Wave, i16)>,
    vib: i16,
    oct: i8,
) -> Patch {
    Patch { name, wave, env, fc, fenv, layer, vib, oct }
}

use Wave::*;

/// The 128 General MIDI programs, in program-number order.
#[rustfmt::skip]
const GM_PATCHES: [Patch; 128] = [
    // Piano
    p("Acoustic Grand",   Tri,   PIANO,   5000, 2400, Some((P25, 3)),   0, 0),
    p("Bright Acoustic",  P25,   PIANO,   6500, 2400, Some((Tri, 4)),   0, 0),
    p("Electric Grand",   P25,   PIANO,   4500, 1800, Some((Saw, 6)),   0, 0),
    p("Honky-Tonk",       P25,   PIANO,   6000, 1800, Some((P25, 18)),  0, 0),
    p("Electric Piano 1", Tri,   EPIANO,  3500, 1200, Some((Sine, 5)),  0, 0),
    p("Electric Piano 2", Sine,  EPIANO,  5000, 1200, Some((P12, 4)),   0, 0),
    p("Harpsichord",      P12,   PLUCK,   9000, 1200, Some((Saw, 3)),   0, 0),
    p("Clavinet",         P12,   MUTED,   7000, 2400, None,             0, 0),
    // Chromatic percussion
    p("Celesta",          Sine,  MALLET,  0,    0,    Some((Tri, 1200)),0, 0),
    p("Glockenspiel",     Sine,  BELL,    0,    0,    Some((Sine, 1902)),0, 1),
    p("Music Box",        Tri,   BELL,    0,    0,    Some((Sine, 1200)),0, 1),
    p("Vibraphone",       Sine,  BELL,    0,    0,    Some((Tri, 4)),   12, 0),
    p("Marimba",          Tri,   env(0.001, 0.8, 1000, 0.3), 3000, 1800, None, 0, 0),
    p("Xylophone",        Tri,   env(0.001, 0.5, 1000, 0.25), 0, 0, Some((P25, 1200)), 0, 0),
    p("Tubular Bells",    Organ, BELL,    6000, 0,    Some((Sine, 702)),0, 0),
    p("Dulcimer",         Saw,   PLUCK,   5000, 1800, Some((P25, 9)),   0, 0),
    // Organ
    p("Drawbar Organ",    Organ, ORGAN,   0,    0,    None,             0, 0),
    p("Percussive Organ", Organ, ORGAN,   0,    3600, Some((Sine, 1200)),0, 0),
    p("Rock Organ",       Organ, ORGAN,   7000, 0,    Some((P50, 6)),   8, 0),
    p("Church Organ",     Organ, env(0.03, 0.1, 0, 0.35), 0, 0, Some((Organ, -1200)), 0, 0),
    p("Reed Organ",       P25,   env(0.03, 0.1, 0, 0.12), 4000, 0, None, 0, 0),
    p("Accordion",        P25,   env(0.04, 0.1, 0, 0.10), 5000, 0, Some((P25, 14)), 0, 0),
    p("Harmonica",        P12,   env(0.04, 0.1, 0, 0.10), 4500, 0, None, 10, 0),
    p("Tango Accordion",  P12,   env(0.04, 0.1, 0, 0.10), 5500, 0, Some((P25, -12)), 0, 0),
    // Guitar
    p("Nylon Guitar",     Tri,   PLUCK,   3500, 2400, Some((P25, 2)),   0, 0),
    p("Steel Guitar",     P25,   PLUCK,   5500, 2400, Some((Saw, 4)),   0, 0),
    p("Jazz Guitar",      Tri,   PLUCK,   2200, 1200, None,             0, 0),
    p("Clean Guitar",     P25,   PLUCK,   4500, 1800, Some((Tri, 6)),   0, 0),
    p("Muted Guitar",     P25,   MUTED,   2500, 2400, None,             0, 0),
    p("Overdriven Guitar",P50,   env(0.004, 6.0, 300, 0.15), 3800, 600, Some((Saw, 7)), 0, 0),
    p("Distortion Guitar",P50,   env(0.004, 8.0, 150, 0.15), 4500, 600, Some((P50, 9)), 0, 0),
    p("Guitar Harmonics", Sine,  PLUCK,   0,    0,    Some((Tri, 1200)),0, 1),
    // Bass
    p("Acoustic Bass",    Tri,   BASS,    1800, 1200, None,             0, 0),
    p("Finger Bass",      Tri,   BASS,    2200, 1800, Some((P50, 0)),   0, 0),
    p("Pick Bass",        P25,   BASS,    2800, 2400, None,             0, 0),
    p("Fretless Bass",    Tri,   env(0.02, 4.0, 400, 0.15), 1600, 600, Some((Sine, 3)), 0, 0),
    p("Slap Bass 1",      P25,   BASS,    3000, 3600, None,             0, 0),
    p("Slap Bass 2",      P12,   BASS,    3200, 3600, None,             0, 0),
    p("Synth Bass 1",     Saw,   SYNBASS, 1400, 3600, None,             0, 0),
    p("Synth Bass 2",     P50,   SYNBASS, 1200, 3000, Some((Saw, 8)),   0, 0),
    // Strings
    p("Violin",           Saw,   BOWED,   5000, 0,    None,             14, 0),
    p("Viola",            Saw,   BOWED,   4000, 0,    None,             12, 0),
    p("Cello",            Saw,   BOWED,   3000, 0,    None,             10, 0),
    p("Contrabass",       Saw,   BOWED,   2000, 0,    None,             8, 0),
    p("Tremolo Strings",  Saw,   ENSEMBLE,4500, 0,    Some((Saw, 10)),  20, 0),
    p("Pizzicato Strings",Saw,   PIZZ,    3500, 1800, None,             0, 0),
    p("Orchestral Harp",  Tri,   PLUCK,   4500, 1800, Some((Sine, 2)),  0, 0),
    p("Timpani",          Sine,  env(0.002, 1.5, 1000, 0.6), 1500, 1200, Some((Tri, 5)), 0, -1),
    // Ensemble
    p("String Ensemble 1",Saw,   ENSEMBLE,4500, 0,    Some((Saw, 9)),   8, 0),
    p("String Ensemble 2",Saw,   env(0.3, 0.5, 20, 0.7), 3500, 0, Some((Saw, -8)), 8, 0),
    p("Synth Strings 1",  Saw,   ENSEMBLE,5500, 0,    Some((P25, 11)),  6, 0),
    p("Synth Strings 2",  P25,   ENSEMBLE,4000, 0,    Some((P25, -10)), 6, 0),
    p("Choir Aahs",       Tri,   env(0.15, 0.5, 20, 0.45), 2400, 0, Some((P25, 7)), 8, 0),
    p("Voice Oohs",       Sine,  env(0.12, 0.5, 20, 0.40), 2000, 0, Some((Tri, 6)), 10, 0),
    p("Synth Voice",      P25,   env(0.10, 0.5, 30, 0.40), 2200, 0, Some((Sine, 5)), 8, 0),
    p("Orchestra Hit",    Saw,   env(0.002, 0.9, 1000, 0.3), 5000, 1200, Some((P50, 1200)), 0, 0),
    // Brass
    p("Trumpet",          P25,   BRASS,   3800, 1800, None,             8, 0),
    p("Trombone",         Saw,   BRASS,   2400, 1500, None,             6, 0),
    p("Tuba",             Saw,   BRASS,   1400, 1200, None,             0, 0),
    p("Muted Trumpet",    P12,   BRASS,   3200, 900,  None,             8, 0),
    p("French Horn",      Tri,   env(0.06, 0.4, 40, 0.18), 1800, 900, Some((Saw, 3)), 5, 0),
    p("Brass Section",    Saw,   BRASS,   3500, 1800, Some((Saw, 9)),   0, 0),
    p("Synth Brass 1",    Saw,   BRASS,   3000, 2400, Some((P50, 7)),   0, 0),
    p("Synth Brass 2",    P50,   BRASS,   2600, 2400, Some((Saw, -7)),  0, 0),
    // Reed
    p("Soprano Sax",      P25,   REED,    3800, 600,  None,             10, 0),
    p("Alto Sax",         P25,   REED,    3200, 600,  None,             10, 0),
    p("Tenor Sax",        P25,   REED,    2600, 600,  None,             9, 0),
    p("Baritone Sax",     P25,   REED,    2000, 600,  None,             8, 0),
    p("Oboe",             P12,   REED,    4200, 0,    None,             10, 0),
    p("English Horn",     P12,   REED,    3000, 0,    None,             8, 0),
    p("Bassoon",          P12,   REED,    2000, 0,    None,             6, 0),
    p("Clarinet",         P50,   REED,    3000, 0,    None,             8, 0),
    // Pipe
    p("Piccolo",          Sine,  PIPE,    0,    0,    Some((Tri, 0)),   10, 1),
    p("Flute",            Tri,   PIPE,    5000, 0,    Some((Sine, 0)),  12, 0),
    p("Recorder",         Tri,   PIPE,    4000, 0,    None,             6, 0),
    p("Pan Flute",        Sine,  env(0.06, 0.3, 30, 0.2), 0, 0, Some((Tri, 5)), 10, 0),
    p("Blown Bottle",     Sine,  env(0.08, 0.3, 40, 0.25), 0, 0, None,  6, 0),
    p("Shakuhachi",       Tri,   env(0.09, 0.3, 40, 0.25), 3500, 0, None, 16, 0),
    p("Whistle",          Sine,  PIPE,    0,    0,    None,             14, 0),
    p("Ocarina",          Sine,  PIPE,    0,    0,    Some((Tri, 0)),   6, 0),
    // Synth lead
    p("Lead 1 (square)",  P50,   LEAD,    0,    0,    None,             10, 0),
    p("Lead 2 (sawtooth)",Saw,   LEAD,    0,    0,    None,             10, 0),
    p("Lead 3 (calliope)",Tri,   LEAD,    0,    0,    Some((Sine, 1200)),8, 0),
    p("Lead 4 (chiff)",   P25,   LEAD,    5000, 3600, None,             8, 0),
    p("Lead 5 (charang)", Saw,   LEAD,    6000, 1200, Some((P12, 9)),   8, 0),
    p("Lead 6 (voice)",   P25,   env(0.05, 0.3, 30, 0.2), 2600, 0, Some((Tri, 6)), 12, 0),
    p("Lead 7 (fifths)",  Saw,   LEAD,    7000, 0,    Some((Saw, 702)), 0, 0),
    p("Lead 8 (bass+lead)",Saw,  LEAD,    4500, 1800, Some((P50, -1200)),0, 0),
    // Synth pad
    p("Pad 1 (new age)",  Tri,   PAD,     4000, 0,    Some((Sine, 1200)),6, 0),
    p("Pad 2 (warm)",     Saw,   PAD,     1800, 0,    Some((Saw, 8)),   0, 0),
    p("Pad 3 (polysynth)",Saw,   env(0.08, 1.0, 60, 0.6), 3500, 1200, Some((P25, 10)), 0, 0),
    p("Pad 4 (choir)",    Tri,   PAD,     2200, 0,    Some((P25, 9)),   8, 0),
    p("Pad 5 (bowed)",    Saw,   PAD,     2600, 0,    Some((Tri, 5)),   6, 0),
    p("Pad 6 (metallic)", P12,   PAD,     5000, 0,    Some((Organ, 7)), 0, 0),
    p("Pad 7 (halo)",     Sine,  PAD,     0,    0,    Some((P25, 12)),  8, 0),
    p("Pad 8 (sweep)",    Saw,   env(0.8, 2.0, 60, 1.5), 1200, 4800, Some((Saw, 11)), 0, 0),
    // Synth effects
    p("FX 1 (rain)",      P12,   FX,      6000, 0,    Some((Sine, 1200)),0, 1),
    p("FX 2 (soundtrack)",Saw,   PAD,     2400, 0,    Some((Saw, 702)), 0, 0),
    p("FX 3 (crystal)",   Sine,  BELL,    0,    0,    Some((P12, 1200)),0, 1),
    p("FX 4 (atmosphere)",Tri,   FX,      3500, 1200, Some((Saw, 8)),   0, 0),
    p("FX 5 (brightness)",Saw,   FX,      9000, 0,    Some((P25, 1200)),0, 0),
    p("FX 6 (goblins)",   P25,   SWELL,   1500, 2400, Some((Saw, -15)), 20, 0),
    p("FX 7 (echoes)",    Tri,   FX,      4500, 0,    Some((Sine, 1200)),0, 0),
    p("FX 8 (sci-fi)",    P12,   FX,      5500, 2400, Some((Saw, 20)),  16, 0),
    // Ethnic
    p("Sitar",            P12,   PLUCK,   7000, 2400, Some((Saw, 12)),  0, 0),
    p("Banjo",            P12,   env(0.001, 1.0, 1000, 0.15), 6500, 1800, None, 0, 0),
    p("Shamisen",         P25,   env(0.001, 1.2, 1000, 0.15), 5000, 2400, None, 0, 0),
    p("Koto",             P25,   PLUCK,   5500, 2400, Some((Tri, 4)),   0, 0),
    p("Kalimba",          Sine,  MALLET,  0,    0,    Some((Tri, 1200)),0, 0),
    p("Bagpipe",          P12,   ORGAN,   5000, 0,    Some((Saw, 5)),   0, 0),
    p("Fiddle",           Saw,   BOWED,   5500, 0,    None,             16, 0),
    p("Shanai",           P12,   REED,    5500, 0,    None,             14, 0),
    // Percussive
    p("Tinkle Bell",      Sine,  MALLET,  0,    0,    Some((Sine, 1902)),0, 2),
    p("Agogo",            P50,   PERC,    6000, 0,    Some((P50, 702)), 0, 1),
    p("Steel Drums",      Tri,   env(0.001, 1.5, 1000, 0.4), 5000, 1200, Some((Sine, 1200)), 0, 0),
    p("Woodblock",        Tri,   env(0.001, 0.15, 1000, 0.1), 0, 0, None, 0, 1),
    p("Taiko Drum",       Sine,  env(0.001, 0.9, 1000, 0.4), 900, 2400, Some((Tri, 10)), 0, -2),
    p("Melodic Tom",      Sine,  env(0.001, 0.7, 1000, 0.3), 1500, 1800, Some((Tri, 6)), 0, -1),
    p("Synth Drum",       Tri,   env(0.001, 0.5, 1000, 0.25), 2500, 3600, None, 0, -1),
    p("Reverse Cymbal",   Noise, SWELL,   9000, 0,    None,             0, 0),
    // Sound effects
    p("Guitar Fret Noise",Noise, env(0.001, 0.12, 1000, 0.08), 4000, 0, None, 0, 0),
    p("Breath Noise",     Noise, env(0.03, 0.4, 1000, 0.15), 2500, 0, None, 0, 0),
    p("Seashore",         Noise, env(1.2, 1.0, 0, 1.8), 1800, 0, None,  0, 0),
    p("Bird Tweet",       Sine,  env(0.005, 0.25, 1000, 0.1), 0, 0, None, 60, 2),
    p("Telephone Ring",   P50,   env(0.002, 0.1, 0, 0.05), 5000, 0, Some((P50, 386)), 40, 1),
    p("Helicopter",       Noise, env(0.3, 1.0, 0, 0.6), 700, 0, None,   0, 0),
    p("Applause",         Noise, env(0.5, 1.0, 0, 1.0), 5000, 0, None,  0, 0),
    p("Gunshot",          Noise, env(0.001, 0.7, 1000, 0.4), 3000, 2400, None, 0, 0),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Drum {
    Kick,
    Snare,
    HatClosed,
    HatOpen,
    Crash,
    Ride,
    Tom,
    Clap,
    Click,
    Cowbell,
    Ping,
}

const DRUM_SAMPLES: [Drum; 11] = [
    Drum::Kick,
    Drum::Snare,
    Drum::HatClosed,
    Drum::HatOpen,
    Drum::Crash,
    Drum::Ride,
    Drum::Tom,
    Drum::Clap,
    Drum::Click,
    Drum::Cowbell,
    Drum::Ping,
];

/// One key of the drum kit: MIDI key, source sample, transposition in
/// semitones, pan (-500 left .. 500 right), attenuation in centibels and
/// exclusive class (0 = none).
struct DrumKey(u8, Drum, i8, i16, i16, u8);

/// General MIDI percussion map (keys 35..=81) plus the common GS extras
/// below and above it, so stray notes still make a sensible sound.
#[rustfmt::skip]
const DRUM_KIT: [DrumKey; 61] = [
    DrumKey(27, Drum::Click,     12,    0,  40, 0), // High Q
    DrumKey(28, Drum::Clap,      -5,    0,  40, 0), // Slap
    DrumKey(29, Drum::HatClosed, -7,    0,  60, 0), // Scratch push
    DrumKey(30, Drum::HatClosed, -12,   0,  60, 0), // Scratch pull
    DrumKey(31, Drum::Click,      5,    0,  20, 0), // Sticks
    DrumKey(32, Drum::Click,      9,    0,  40, 0), // Square click
    DrumKey(33, Drum::Click,      7,    0,  40, 0), // Metronome click
    DrumKey(34, Drum::Ping,       5,    0,  60, 0), // Metronome bell
    DrumKey(35, Drum::Kick,      -2,    0,   0, 0), // Acoustic bass drum
    DrumKey(36, Drum::Kick,       0,    0,   0, 0), // Bass drum 1
    DrumKey(37, Drum::Click,      0,    0,  20, 0), // Side stick
    DrumKey(38, Drum::Snare,      0,    0,   0, 0), // Acoustic snare
    DrumKey(39, Drum::Clap,       0,    0,  20, 0), // Hand clap
    DrumKey(40, Drum::Snare,      3,    0,   0, 0), // Electric snare
    DrumKey(41, Drum::Tom,       -8, -250,  10, 0), // Low floor tom
    DrumKey(42, Drum::HatClosed,  0,  150,  40, 1), // Closed hi-hat
    DrumKey(43, Drum::Tom,       -6, -200,  10, 0), // High floor tom
    DrumKey(44, Drum::HatClosed, -2,  150,  70, 1), // Pedal hi-hat
    DrumKey(45, Drum::Tom,       -3, -100,  10, 0), // Low tom
    DrumKey(46, Drum::HatOpen,    0,  150,  50, 1), // Open hi-hat
    DrumKey(47, Drum::Tom,        0,    0,  10, 0), // Low-mid tom
    DrumKey(48, Drum::Tom,        3,  100,  10, 0), // Hi-mid tom
    DrumKey(49, Drum::Crash,      0, -200,  40, 0), // Crash cymbal 1
    DrumKey(50, Drum::Tom,        6,  200,  10, 0), // High tom
    DrumKey(51, Drum::Ride,       0,  200,  60, 0), // Ride cymbal 1
    DrumKey(52, Drum::Crash,      4,  250,  50, 0), // Chinese cymbal
    DrumKey(53, Drum::Ping,       7,  200,  60, 0), // Ride bell
    DrumKey(54, Drum::HatClosed,  3, -150,  50, 0), // Tambourine
    DrumKey(55, Drum::Crash,      7,  100,  60, 0), // Splash cymbal
    DrumKey(56, Drum::Cowbell,    0,  100,  40, 0), // Cowbell
    DrumKey(57, Drum::Crash,      2,  200,  40, 0), // Crash cymbal 2
    DrumKey(58, Drum::Clap,     -12, -200,  40, 0), // Vibraslap
    DrumKey(59, Drum::Ride,       3, -200,  60, 0), // Ride cymbal 2
    DrumKey(60, Drum::Tom,       14,  250,  30, 0), // Hi bongo
    DrumKey(61, Drum::Tom,       11,  250,  30, 0), // Low bongo
    DrumKey(62, Drum::Click,     -9, -250,  20, 0), // Mute hi conga
    DrumKey(63, Drum::Tom,        9, -250,  30, 0), // Open hi conga
    DrumKey(64, Drum::Tom,        5, -250,  30, 0), // Low conga
    DrumKey(65, Drum::Tom,       12,  150,  30, 0), // High timbale
    DrumKey(66, Drum::Tom,        8,  150,  30, 0), // Low timbale
    DrumKey(67, Drum::Cowbell,    9, -150,  50, 0), // High agogo
    DrumKey(68, Drum::Cowbell,    5, -150,  50, 0), // Low agogo
    DrumKey(69, Drum::HatClosed,  5, -250,  50, 0), // Cabasa
    DrumKey(70, Drum::HatClosed,  8,  250,  50, 0), // Maracas
    DrumKey(71, Drum::Ping,       2,  300,  60, 2), // Short whistle
    DrumKey(72, Drum::Ping,       0,  300,  60, 2), // Long whistle
    DrumKey(73, Drum::HatClosed, -5,  300,  50, 3), // Short guiro
    DrumKey(74, Drum::HatOpen,   -5,  300,  60, 3), // Long guiro
    DrumKey(75, Drum::Click,      6,  250,  20, 0), // Claves
    DrumKey(76, Drum::Click,      2, -300,  20, 0), // Hi wood block
    DrumKey(77, Drum::Click,     -3, -300,  20, 0), // Low wood block
    DrumKey(78, Drum::Tom,       19,  200,  50, 4), // Mute cuica
    DrumKey(79, Drum::Tom,       16,  200,  50, 4), // Open cuica
    DrumKey(80, Drum::Ping,      14, -350,  70, 5), // Mute triangle
    DrumKey(81, Drum::Ping,      12, -350,  60, 5), // Open triangle
    DrumKey(82, Drum::HatClosed, 10,  200,  50, 0), // Shaker
    DrumKey(83, Drum::Ping,      17,  200,  70, 0), // Jingle bell
    DrumKey(84, Drum::Ping,      10, -200,  70, 0), // Belltree
    DrumKey(85, Drum::Click,     10,  200,  20, 0), // Castanets
    DrumKey(86, Drum::Tom,       -5, -150,  30, 6), // Mute surdo
    DrumKey(87, Drum::Tom,       -8, -150,  20, 6), // Open surdo
];

// ---------------------------------------------------------------------------
// Sample synthesis
// ---------------------------------------------------------------------------

/// Deterministic white noise in -1.0..1.0 (64-bit LCG, PCG constants).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) as f64 / (1u64 << 30) as f64) - 1.0
    }
}

struct SampleDef {
    name: String,
    start: u32,
    end: u32,
    loop_start: u32,
    loop_end: u32,
    rate: u32,
    root: u8,
}

fn key_freq(key: u8) -> f64 {
    440.0 * 2f64.powf((key as f64 - 69.0) / 12.0)
}

/// Amplitude and phase offset (0 = sine, 1 = cosine) of harmonic `h`.
fn harmonic(wave: Wave, h: usize) -> (f64, bool) {
    let hf = h as f64;
    match wave {
        Wave::P50 => ((PI * hf * 0.5).sin() / hf, true),
        Wave::P25 => ((PI * hf * 0.25).sin() / hf, true),
        Wave::P12 => ((PI * hf * 0.125).sin() / hf, true),
        Wave::Saw => (1.0 / hf, false),
        Wave::Tri => {
            if h % 2 == 1 {
                let sign = if (h / 2) & 1 == 0 { 1.0 } else { -1.0 };
                (sign / (hf * hf), false)
            } else {
                (0.0, false)
            }
        }
        Wave::Sine => (if h == 1 { 1.0 } else { 0.0 }, false),
        Wave::Organ => {
            let a = match h {
                1 => 1.0,
                2 => 0.6,
                3 => 0.3,
                4 => 0.4,
                6 => 0.15,
                8 => 0.15,
                _ => 0.0,
            };
            (a, false)
        }
        Wave::Noise => (0.0, false),
    }
}

/// One band-limited cycle of `wave` for the octave rooted at `root`.
/// Returns the cycle and the sample rate at which it plays at `root`.
fn wave_cycle(wave: Wave, root: u8) -> (Vec<f64>, u32) {
    let freq = key_freq(root);
    let period = ((44_100.0 / freq).round() as usize).max(32);
    let rate = (freq * period as f64).round() as u32;

    // Each table serves keys up to half an octave above its root (more for
    // the top table); keep every harmonic below ~15 kHz there.
    let top = freq * 2f64.powf(6.0 / 12.0);
    let max_h = ((15_000.0 / top) as usize).clamp(1, 80).min(period / 2 - 1);

    let mut cycle = vec![0.0; period];
    for h in 1..=max_h {
        let (amp, cosine) = harmonic(wave, h);
        if amp == 0.0 {
            continue;
        }
        // Lanczos sigma factor tames the Gibbs ringing of the truncated series.
        let x = PI * h as f64 / (max_h + 1) as f64;
        let sigma = if max_h > 1 { x.sin() / x } else { 1.0 };
        for (i, s) in cycle.iter_mut().enumerate() {
            let ph = 2.0 * PI * h as f64 * i as f64 / period as f64;
            *s += amp * sigma * if cosine { ph.cos() } else { ph.sin() };
        }
    }

    // Equal loudness across waveforms: fixed RMS, with a peak ceiling.
    let rms = (cycle.iter().map(|s| s * s).sum::<f64>() / period as f64).sqrt();
    let peak = cycle.iter().fold(0.0f64, |m, s| m.max(s.abs()));
    let gain = (0.40 / rms).min(0.90 / peak);
    for s in &mut cycle {
        *s *= gain;
    }
    (cycle, rate)
}

fn render_drum(drum: Drum) -> Vec<f64> {
    let sr = DRUM_RATE as f64;
    let mut noise = Lcg(0x5EED_0000 + drum as u64);
    let secs = match drum {
        Drum::Kick => 0.32,
        Drum::Snare => 0.24,
        Drum::HatClosed => 0.07,
        Drum::HatOpen => 0.38,
        Drum::Crash => 1.30,
        Drum::Ride => 0.85,
        Drum::Tom => 0.38,
        Drum::Clap => 0.22,
        Drum::Click => 0.045,
        Drum::Cowbell => 0.28,
        Drum::Ping => 0.55,
    };
    let n = (secs * sr) as usize;
    let mut out = Vec::with_capacity(n);
    let mut phase = 0.0f64;
    let mut prev = 0.0f64;
    let square = |t: f64, f: f64| if (t * f).fract() < 0.5 { 1.0 } else { -1.0 };

    for i in 0..n {
        let t = i as f64 / sr;
        let white = noise.next();
        // First difference = crude 6 dB/oct high-pass for cymbal-like hiss.
        let hiss = (white - prev) * 0.5;
        prev = white;

        let s = match drum {
            Drum::Kick => {
                phase += 2.0 * PI * (46.0 + 130.0 * (-t * 32.0).exp()) / sr;
                phase.sin() * (-t * 11.0).exp() + white * 0.25 * (-t * 220.0).exp()
            }
            Drum::Snare => {
                phase += 2.0 * PI * (175.0 + 60.0 * (-t * 40.0).exp()) / sr;
                0.55 * phase.sin() * (-t * 24.0).exp() + 0.75 * white * (-t * 17.0).exp()
            }
            Drum::HatClosed => hiss * (-t * 75.0).exp(),
            Drum::HatOpen => hiss * (-t * 9.5).exp(),
            Drum::Crash => (0.7 * hiss + 0.3 * white) * (-t * 3.6).exp(),
            Drum::Ride => {
                let metal = square(t, 5231.0) + square(t, 6703.0) + square(t, 8117.0);
                (0.22 * metal + 0.35 * hiss) * (-t * 5.5).exp()
            }
            Drum::Tom => {
                phase += 2.0 * PI * (118.0 + 70.0 * (-t * 22.0).exp()) / sr;
                phase.sin() * (-t * 9.5).exp() + white * 0.15 * (-t * 150.0).exp()
            }
            Drum::Clap => {
                // Three quick bursts, then a longer tail.
                let burst = |t0: f64| if t >= t0 { (-(t - t0) * 160.0).exp() } else { 0.0 };
                let tail = if t >= 0.03 { (-(t - 0.03) * 24.0).exp() } else { 0.0 };
                hiss * (burst(0.0) + burst(0.011) + burst(0.022)).max(tail) * 1.2
            }
            Drum::Click => {
                (2.0 * PI * 1800.0 * t).sin() * (-t * 95.0).exp()
                    + white * 0.3 * (-t * 400.0).exp()
            }
            Drum::Cowbell => (0.5 * square(t, 540.0) + 0.5 * square(t, 800.0)) * (-t * 13.0).exp(),
            Drum::Ping => {
                ((2.0 * PI * 2000.0 * t).sin() + 0.4 * (2.0 * PI * 5400.0 * t).sin())
                    * (-t * 8.0).exp()
            }
        };
        out.push(s);
    }

    // Normalise, then fade the last few milliseconds to exact silence.
    let peak = out.iter().fold(0.0f64, |m, s| m.max(s.abs())).max(1e-9);
    let fade = (0.004 * sr) as usize;
    for (i, s) in out.iter_mut().enumerate() {
        *s *= 0.8 / peak;
        let remaining = n - 1 - i;
        if remaining < fade {
            *s *= remaining as f64 / fade as f64;
        }
    }
    out
}

/// Accumulates sample data and headers.
#[derive(Default)]
struct SampleBank {
    pcm: Vec<i16>,
    defs: Vec<SampleDef>,
}

impl SampleBank {
    fn push_pcm(&mut self, data: impl Iterator<Item = f64>) {
        self.pcm.extend(data.map(|s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16));
    }

    /// A sustaining wavetable: lead-in cycle, looped cycle, then a few
    /// samples past the loop end for interpolating readers.
    fn add_looped(&mut self, name: String, cycle: &[f64], rate: u32, root: u8) -> u16 {
        let start = self.pcm.len() as u32;
        let n = cycle.len() as u32;
        self.push_pcm(cycle.iter().chain(cycle).chain(cycle.iter().take(8)).copied());
        self.defs.push(SampleDef {
            name,
            start,
            end: start + 2 * n + 8,
            loop_start: start + n,
            loop_end: start + 2 * n,
            rate,
            root,
        });
        self.pad();
        (self.defs.len() - 1) as u16
    }

    fn add_one_shot(&mut self, name: String, data: &[f64], rate: u32, root: u8) -> u16 {
        let start = self.pcm.len() as u32;
        let end = start + data.len() as u32;
        self.push_pcm(data.iter().copied());
        self.defs.push(SampleDef {
            name,
            start,
            end,
            // The spec wants loop points inside the sample even when unused.
            loop_start: start + 8,
            loop_end: end - 8,
            rate,
            root,
        });
        self.pad();
        (self.defs.len() - 1) as u16
    }

    fn pad(&mut self) {
        self.pcm.resize(self.pcm.len() + SAMPLE_PADDING, 0);
    }
}

// ---------------------------------------------------------------------------
// Hydra (preset / instrument tables)
// ---------------------------------------------------------------------------

/// One level of the hydra: zones ("bags") and their generator lists.
#[derive(Default)]
struct ZoneTable {
    /// Generator index at which each zone starts.
    bags: Vec<u16>,
    gens: Vec<(u16, u16)>,
}

impl ZoneTable {
    fn begin_zone(&mut self) {
        self.bags.push(self.gens.len() as u16);
    }

    fn gen(&mut self, op: u16, amount: i16) {
        self.gens.push((op, amount as u16));
    }

    fn range(&mut self, op: u16, lo: u8, hi: u8) {
        self.gens.push((op, lo as u16 | (hi as u16) << 8));
    }
}

/// Seconds to SF2 absolute timecents.
fn timecents(secs: f32) -> i16 {
    (1200.0 * secs.max(0.0005).log2()).round().clamp(-12000.0, 8000.0) as i16
}

/// Hertz to SF2 absolute cents (8.176 Hz reference).
fn abs_cents(hz: f32) -> i16 {
    (1200.0 * (hz / 8.176).log2()).round().clamp(1500.0, 13500.0) as i16
}

fn wave_label(wave: Wave) -> &'static str {
    match wave {
        Wave::P50 => "Pulse50",
        Wave::P25 => "Pulse25",
        Wave::P12 => "Pulse12",
        Wave::Saw => "Saw",
        Wave::Tri => "Triangle",
        Wave::Sine => "Sine",
        Wave::Organ => "Organ",
        Wave::Noise => "Noise",
    }
}

/// Sample ids for every pitched waveform, indexed like `ROOT_KEYS`.
struct WaveSamples {
    pitched: Vec<(Wave, [u16; ROOT_KEYS.len()])>,
    noise: u16,
}

impl WaveSamples {
    fn ids(&self, wave: Wave) -> &[u16; ROOT_KEYS.len()] {
        &self.pitched.iter().find(|(w, _)| *w == wave).expect("pitched waveform").1
    }
}

fn build_samples(bank: &mut SampleBank) -> (WaveSamples, Vec<(Drum, u16)>) {
    let mut pitched = Vec::new();
    for wave in PITCHED_WAVES {
        let mut ids = [0u16; ROOT_KEYS.len()];
        for (slot, &root) in ids.iter_mut().zip(&ROOT_KEYS) {
            let (cycle, rate) = wave_cycle(wave, root);
            *slot = bank.add_looped(format!("{} {}", wave_label(wave), root), &cycle, rate, root);
        }
        pitched.push((wave, ids));
    }

    // Half a second of looped white noise; long enough not to sound pitched.
    let mut rng = Lcg(0xC64);
    let noise_data: Vec<f64> = (0..DRUM_RATE / 2).map(|_| rng.next() * 0.9).collect();
    let noise = bank.add_looped("Noise".into(), &noise_data, DRUM_RATE, 60);

    let drums = DRUM_SAMPLES
        .iter()
        .map(|&d| (d, bank.add_one_shot(format!("{d:?}"), &render_drum(d), DRUM_RATE, 60)))
        .collect();

    (WaveSamples { pitched, noise }, drums)
}

/// Emit the zones of one melodic instrument: a global zone carrying the
/// articulation, then one zone per octave table and layer.
fn melodic_zones(inst: &mut ZoneTable, patch: &Patch, samples: &WaveSamples) {
    inst.begin_zone();
    if patch.fc > 0 {
        inst.gen(GEN_INITIAL_FILTER_FC, abs_cents(patch.fc as f32));
    }
    if patch.fenv != 0 {
        // Start `fenv` cents above the cutoff and fall back to it at roughly
        // the pace of the volume envelope.
        inst.gen(GEN_MOD_ENV_TO_FILTER_FC, patch.fenv);
        inst.gen(GEN_DECAY_MOD_ENV, timecents((patch.env.d * 0.25).clamp(0.08, 1.5)));
        inst.gen(GEN_SUSTAIN_MOD_ENV, 1000);
        inst.gen(GEN_RELEASE_MOD_ENV, timecents(patch.env.r));
    }
    if patch.vib != 0 {
        inst.gen(GEN_VIB_LFO_TO_PITCH, patch.vib);
        inst.gen(GEN_DELAY_VIB_LFO, timecents(0.28));
        inst.gen(GEN_FREQ_VIB_LFO, -686); // ~5.5 Hz
    }
    let sustained = patch.env.s < 500;
    inst.gen(GEN_REVERB_SEND, if sustained { 180 } else { 120 });
    if patch.layer.is_some() && patch.env.a >= 0.1 {
        inst.gen(GEN_CHORUS_SEND, 150);
    }
    inst.gen(GEN_ATTACK_VOL_ENV, timecents(patch.env.a));
    inst.gen(GEN_DECAY_VOL_ENV, timecents(patch.env.d));
    inst.gen(GEN_SUSTAIN_VOL_ENV, patch.env.s);
    inst.gen(GEN_RELEASE_VOL_ENV, timecents(patch.env.r));
    // Two layers sum louder than one; keep programs level with each other.
    inst.gen(GEN_INITIAL_ATTENUATION, if patch.layer.is_some() { 30 } else { 0 });
    inst.gen(GEN_SAMPLE_MODES, 1);

    let layers = [Some((patch.wave, 0i16)), patch.layer];
    let layered = patch.layer.is_some();
    for (index, (wave, detune)) in layers.into_iter().flatten().enumerate() {
        let semis = patch.oct as i32 * 12 + (detune as i32) / 100;
        let cents = (detune as i32) % 100;
        let pan = if !layered {
            0
        } else if index == 0 {
            -120
        } else {
            120
        };
        let zone = |inst: &mut ZoneTable, lo: u8, hi: u8, sample: u16| {
            inst.begin_zone();
            inst.range(GEN_KEY_RANGE, lo, hi);
            if pan != 0 {
                inst.gen(GEN_PAN, pan);
            }
            if semis != 0 {
                inst.gen(GEN_COARSE_TUNE, semis as i16);
            }
            if cents != 0 {
                inst.gen(GEN_FINE_TUNE, cents as i16);
            }
            inst.gen(GEN_SAMPLE_ID, sample as i16);
        };

        if wave == Wave::Noise {
            zone(inst, 0, 127, samples.noise);
            continue;
        }
        let ids = samples.ids(wave);
        for (i, &root) in ROOT_KEYS.iter().enumerate() {
            // Pick the table by *sounding* pitch so transposed layers stay
            // band-limited too.
            let lo = if i == 0 { 0 } else { (root as i32 - 6 - semis).clamp(0, 127) };
            let hi = if i == ROOT_KEYS.len() - 1 {
                127
            } else {
                (root as i32 + 5 - semis).clamp(-1, 127)
            };
            if hi < lo {
                continue;
            }
            zone(inst, lo as u8, hi as u8, ids[i]);
        }
    }
}

fn drum_zones(inst: &mut ZoneTable, drums: &[(Drum, u16)]) {
    for DrumKey(key, drum, semis, pan, atten, class) in &DRUM_KIT {
        let sample = drums.iter().find(|(d, _)| d == drum).expect("drum sample").1;
        inst.begin_zone();
        inst.range(GEN_KEY_RANGE, *key, *key);
        if *pan != 0 {
            inst.gen(GEN_PAN, *pan);
        }
        inst.gen(GEN_REVERB_SEND, 100);
        // One-shots ring out in full; note-off only starts a slow release.
        inst.gen(GEN_RELEASE_VOL_ENV, timecents(1.5));
        inst.gen(GEN_INITIAL_ATTENUATION, *atten);
        if *semis != 0 {
            inst.gen(GEN_COARSE_TUNE, *semis as i16);
        }
        if *class != 0 {
            inst.gen(GEN_EXCLUSIVE_CLASS, *class as i16);
        }
        inst.gen(GEN_OVERRIDING_ROOT_KEY, *key as i16);
        inst.gen(GEN_SAMPLE_ID, sample as i16);
    }
}

// ---------------------------------------------------------------------------
// RIFF serialisation
// ---------------------------------------------------------------------------

fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 9);
    out.extend_from_slice(id);
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
    if body.len() % 2 == 1 {
        out.push(0);
    }
    out
}

fn list(kind: &[u8; 4], chunks: &[Vec<u8>]) -> Vec<u8> {
    let mut body = kind.to_vec();
    for c in chunks {
        body.extend_from_slice(c);
    }
    chunk(b"LIST", &body)
}

/// NUL-terminated string padded to an even length.
fn zstr(s: &str) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.push(0);
    if v.len() % 2 == 1 {
        v.push(0);
    }
    v
}

/// Fixed 20-byte name field (at most 19 characters plus NUL).
fn name20(s: &str) -> [u8; 20] {
    let mut out = [0u8; 20];
    for (dst, src) in out.iter_mut().take(19).zip(s.bytes()) {
        *dst = src;
    }
    out
}

fn bag_chunk(id: &[u8; 4], table: &ZoneTable) -> Vec<u8> {
    let mut body = Vec::new();
    // Real zones, then the terminal zone pointing at the terminal generator.
    for &gen_index in table.bags.iter().chain([&(table.gens.len() as u16)]) {
        body.extend_from_slice(&gen_index.to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes()); // modulator index
    }
    chunk(id, &body)
}

fn gen_chunk(id: &[u8; 4], table: &ZoneTable) -> Vec<u8> {
    let mut body = Vec::new();
    for &(op, amount) in table.gens.iter().chain([&(0, 0)]) {
        body.extend_from_slice(&op.to_le_bytes());
        body.extend_from_slice(&amount.to_le_bytes());
    }
    chunk(id, &body)
}

/// Build the complete SoundFont file.
///
/// Deterministic: every call returns identical bytes.
pub fn builtin_soundfont_bytes() -> Vec<u8> {
    let mut bank = SampleBank::default();
    let (waves, drums) = build_samples(&mut bank);

    // Instruments: one per GM program, plus the drum kit.
    let mut inst = ZoneTable::default();
    let mut inst_headers: Vec<(&str, u16)> = Vec::new();
    for patch in &GM_PATCHES {
        inst_headers.push((patch.name, inst.bags.len() as u16));
        melodic_zones(&mut inst, patch, &waves);
    }
    let drum_instrument = inst_headers.len() as u16;
    inst_headers.push(("Chip Drum Kit", inst.bags.len() as u16));
    drum_zones(&mut inst, &drums);
    assert!(inst.gens.len() < u16::MAX as usize, "igen index overflow");

    // Presets: a single zone each, pointing at the matching instrument.
    let mut preset = ZoneTable::default();
    let mut phdr = Vec::new();
    let mut add_preset = |name: &str, program: u16, bank_no: u16, instrument: u16| {
        phdr.extend_from_slice(&name20(name));
        phdr.extend_from_slice(&program.to_le_bytes());
        phdr.extend_from_slice(&bank_no.to_le_bytes());
        phdr.extend_from_slice(&(preset.bags.len() as u16).to_le_bytes());
        phdr.extend_from_slice(&[0u8; 12]); // library, genre, morphology
        preset.begin_zone();
        preset.gen(GEN_INSTRUMENT, instrument as i16);
    };
    for (program, patch) in GM_PATCHES.iter().enumerate() {
        add_preset(patch.name, program as u16, 0, program as u16);
    }
    add_preset("Chip Drum Kit", 0, 128, drum_instrument);
    // Terminal preset record.
    phdr.extend_from_slice(&name20("EOP"));
    phdr.extend_from_slice(&[0u8; 4]);
    phdr.extend_from_slice(&(preset.bags.len() as u16).to_le_bytes());
    phdr.extend_from_slice(&[0u8; 12]);

    let mut inst_chunk = Vec::new();
    for (name, bag) in inst_headers.iter().copied().chain([("EOI", inst.bags.len() as u16)]) {
        inst_chunk.extend_from_slice(&name20(name));
        inst_chunk.extend_from_slice(&bag.to_le_bytes());
    }

    let mut shdr = Vec::new();
    let mut sample_header = |name: &str, d: Option<&SampleDef>| {
        shdr.extend_from_slice(&name20(name));
        let fields = d.map_or([0; 5], |d| [d.start, d.end, d.loop_start, d.loop_end, d.rate]);
        for f in fields {
            shdr.extend_from_slice(&f.to_le_bytes());
        }
        shdr.push(d.map_or(0, |d| d.root)); // original pitch
        shdr.push(0); // pitch correction
        shdr.extend_from_slice(&0u16.to_le_bytes()); // sample link
        shdr.extend_from_slice(&(d.is_some() as u16).to_le_bytes()); // 1 = mono
    };
    for d in &bank.defs {
        sample_header(&d.name, Some(d));
    }
    sample_header("EOS", None);

    let pcm: Vec<u8> = bank.pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
    // Terminal modulator record: the font relies on the default modulators.
    let no_mods = [0u8; 10];

    let info = list(
        b"INFO",
        &[
            chunk(b"ifil", &[2, 0, 1, 0]),
            chunk(b"isng", &zstr("EMU8000")),
            chunk(b"INAM", &zstr("Retro Chip GM")),
            chunk(b"IENG", &zstr("Retro Music Player")),
            chunk(b"ICOP", &zstr("Generated in code; Apache-2.0")),
            chunk(
                b"ICMT",
                &zstr("Built-in chip-style General MIDI set synthesised at startup."),
            ),
            chunk(b"ISFT", &zstr("retro-midi")),
        ],
    );
    let sdta = list(b"sdta", &[chunk(b"smpl", &pcm)]);
    let pdta = list(
        b"pdta",
        &[
            chunk(b"phdr", &phdr),
            bag_chunk(b"pbag", &preset),
            chunk(b"pmod", &no_mods),
            gen_chunk(b"pgen", &preset),
            chunk(b"inst", &inst_chunk),
            bag_chunk(b"ibag", &inst),
            chunk(b"imod", &no_mods),
            gen_chunk(b"igen", &inst),
            chunk(b"shdr", &shdr),
        ],
    );

    let mut body = b"sfbk".to_vec();
    body.extend_from_slice(&info);
    body.extend_from_slice(&sdta);
    body.extend_from_slice(&pdta);
    chunk(b"RIFF", &body)
}

/// The built-in SoundFont, generated once per process and shared.
pub fn builtin_soundfont() -> Arc<SoundFont> {
    static FONT: OnceLock<Arc<SoundFont>> = OnceLock::new();
    FONT.get_or_init(|| {
        let bytes = builtin_soundfont_bytes();
        let font = SoundFont::new(&mut Cursor::new(bytes))
            .expect("built-in SoundFont is generated by this crate and always valid");
        Arc::new(font)
    })
    .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_is_deterministic() {
        assert_eq!(builtin_soundfont_bytes(), builtin_soundfont_bytes());
    }

    #[test]
    fn has_all_gm_presets_and_a_drum_kit() {
        let font = builtin_soundfont();
        let presets = font.get_presets();
        assert_eq!(presets.len(), 129);
        for program in 0..128 {
            assert!(
                presets.iter().any(|p| p.get_bank_number() == 0 && p.get_patch_number() == program),
                "missing GM program {program}"
            );
        }
        assert!(presets.iter().any(|p| p.get_bank_number() == 128 && p.get_patch_number() == 0));
        assert_eq!(font.get_info().get_bank_name(), "Retro Chip GM");
    }

    #[test]
    fn every_key_of_every_melodic_instrument_has_a_zone() {
        let font = builtin_soundfont();
        for instrument in &font.get_instruments()[..128] {
            for key in 0..128 {
                assert!(
                    instrument.get_regions().iter().any(|r| r.contains(key, 100)),
                    "{} has no zone for key {key}",
                    instrument.get_name()
                );
            }
        }
    }

    #[test]
    fn wavetables_are_tuned_to_their_root_key() {
        for root in ROOT_KEYS {
            let (cycle, rate) = wave_cycle(Wave::Saw, root);
            let actual = rate as f64 / cycle.len() as f64;
            let cents = 1200.0 * (actual / key_freq(root)).log2();
            assert!(cents.abs() < 0.5, "root {root} is {cents} cents off");
        }
    }

    #[test]
    fn file_is_small() {
        let len = builtin_soundfont_bytes().len();
        assert!(len < 1_000_000, "built-in font grew to {len} bytes");
    }
}
