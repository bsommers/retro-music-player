//! Command-line interface. The same binary is the GUI and a small headless
//! tool (`--render`, `--list-sources`).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use retro_audio::{peak, render_to_vec, rms, write_wav};
use retro_library::Config;

use crate::player::{self, BUILTIN_SOUNDFONT};

/// Sample rate of `--render` output.
pub const RENDER_SAMPLE_RATE: u32 = 48_000;
/// Longest render when `--seconds` is not given.
pub const DEFAULT_RENDER_SECONDS: f64 = 600.0;
/// Output quieter than this (peak, linear) counts as silence.
pub const SILENCE_PEAK: f32 = 1.0e-4;

pub const HELP: &str = "\
Retro Music Player - MIDI and tracker module player

USAGE:
    retro-music-player [OPTIONS] [FILE]

With no options the player window opens. FILE is the same as --play FILE.

OPTIONS:
    --config <PATH>        Use this libraries.json instead of the default one
    --play <FILE>          Open the window and start playing FILE
    --render <FILE>        Decode FILE to a WAV without opening a window
        --out <WAV>        Output path for --render (required)
        --seconds <N>      Render at most N seconds (default: whole track,
                           capped at 600)
        --soundfont <SF2>  SoundFont for MIDI; 'builtin' forces the built-in
                           one (default: as configured)
    --list-sources         Print the configured library sources
    --screenshot <PNG>     Open the window, save a picture of it after a few
                           seconds, then exit (for documentation and testing)
    -V, --version          Print the version
    -h, --help             Print this help
";

#[derive(Debug, Clone, PartialEq)]
pub struct RenderArgs {
    pub input: PathBuf,
    pub out: PathBuf,
    pub seconds: Option<f64>,
    pub soundfont: Option<String>,
    pub config: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Gui { config: Option<PathBuf>, play: Option<PathBuf>, screenshot: Option<PathBuf> },
    Render(RenderArgs),
    ListSources { config: Option<PathBuf> },
    Version,
    Help,
}

/// Parse arguments (without the program name).
pub fn parse<I, S>(args: I) -> Result<Command, String>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    use lexopt::prelude::*;

    let mut config = None;
    let mut play: Option<PathBuf> = None;
    let mut render: Option<PathBuf> = None;
    let mut out = None;
    let mut seconds = None;
    let mut soundfont = None;
    let mut list = false;
    let mut screenshot = None;

    let mut parser = lexopt::Parser::from_args(args);
    let err = |e: lexopt::Error| e.to_string();
    while let Some(arg) = parser.next().map_err(err)? {
        match arg {
            Short('h') | Long("help") => return Ok(Command::Help),
            Short('V') | Long("version") => return Ok(Command::Version),
            Long("config") => config = Some(PathBuf::from(parser.value().map_err(err)?)),
            Long("play") => play = Some(PathBuf::from(parser.value().map_err(err)?)),
            Long("render") => render = Some(PathBuf::from(parser.value().map_err(err)?)),
            Long("out") | Short('o') => out = Some(PathBuf::from(parser.value().map_err(err)?)),
            Long("seconds") => {
                let value: f64 = parser.value().map_err(err)?.parse().map_err(err)?;
                if !value.is_finite() || value <= 0.0 {
                    return Err("--seconds must be a positive number".into());
                }
                seconds = Some(value);
            }
            Long("soundfont") => {
                soundfont = Some(parser.value().map_err(err)?.to_string_lossy().into_owned());
            }
            Long("list-sources") => list = true,
            Long("screenshot") => screenshot = Some(PathBuf::from(parser.value().map_err(err)?)),
            Value(value) if play.is_none() && render.is_none() => play = Some(PathBuf::from(value)),
            other => return Err(err(other.unexpected())),
        }
    }

    if let Some(input) = render {
        if play.is_some() || list || screenshot.is_some() {
            return Err("--render cannot be combined with --play, --list-sources or --screenshot".into());
        }
        let out = out.ok_or("--render needs --out <WAV>")?;
        return Ok(Command::Render(RenderArgs { input, out, seconds, soundfont, config }));
    }
    if out.is_some() || seconds.is_some() || soundfont.is_some() {
        return Err("--out, --seconds and --soundfont only apply to --render".into());
    }
    if list {
        if play.is_some() || screenshot.is_some() {
            return Err("--list-sources cannot be combined with --play or --screenshot".into());
        }
        return Ok(Command::ListSources { config });
    }
    Ok(Command::Gui { config, play, screenshot })
}

/// What `--render` produced.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderReport {
    pub title: String,
    pub format: String,
    pub soundfont: Option<String>,
    pub track_seconds: f64,
    pub rendered_seconds: f64,
    pub rms: f32,
    pub peak: f32,
    pub out: PathBuf,
}

impl RenderReport {
    pub fn is_silent(&self) -> bool {
        self.peak < SILENCE_PEAK
    }
}

impl std::fmt::Display for RenderReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "title:     {}", if self.title.is_empty() { "(untitled)" } else { &self.title })?;
        writeln!(f, "format:    {}", self.format)?;
        if let Some(font) = &self.soundfont {
            writeln!(f, "soundfont: {font}")?;
        }
        writeln!(f, "duration:  {:.2} s", self.track_seconds)?;
        writeln!(f, "rendered:  {:.2} s at {RENDER_SAMPLE_RATE} Hz stereo", self.rendered_seconds)?;
        writeln!(f, "rms:       {:.5}", self.rms)?;
        writeln!(f, "peak:      {:.5}", self.peak)?;
        write!(f, "wrote:     {}", self.out.display())
    }
}

/// Pick the SoundFont file for a headless render without creating any
/// directories: `--soundfont`, else the config's path if the config file
/// exists, else the built-in font.
fn render_soundfont_path(args: &RenderArgs) -> Result<Option<PathBuf>, String> {
    if let Some(choice) = &args.soundfont {
        if choice.eq_ignore_ascii_case(BUILTIN_SOUNDFONT) {
            return Ok(None);
        }
        let path = PathBuf::from(choice);
        if !path.is_file() {
            return Err(format!("SoundFont {} does not exist", path.display()));
        }
        return Ok(Some(path));
    }
    let config_path = crate::startup::config_path(args.config.clone());
    if !config_path.is_file() {
        return Ok(None);
    }
    let Ok(config) = Config::load(&config_path) else {
        return Ok(None);
    };
    if player::wants_builtin(&config) {
        return Ok(None);
    }
    let configured = config.settings.soundfont_path.as_deref().map(retro_library::config::expand_tilde);
    let manager =
        retro_library::SoundFontManager::new(configured, Config::data_dir().join("soundfonts"));
    Ok(manager.resolve())
}

/// Decode `args.input` to `args.out`. Silence is reported in the result,
/// not as an error; the caller decides the exit code.
pub fn render(args: &RenderArgs) -> Result<RenderReport, String> {
    let font_path = render_soundfont_path(args)?;
    let loaded = player::load_soundfont_or_builtin(font_path.as_deref());
    if let (Some(warning), Some(_)) = (&loaded.warning, &args.soundfont) {
        return Err(warning.clone());
    }
    let mut decoder = player::open_decoder(&args.input, loaded.font.clone(), RENDER_SAMPLE_RATE)
        .map_err(|e| e.to_string())?;
    decoder.set_looping(false);
    let info = decoder.info().clone();
    let limit = args.seconds.unwrap_or(DEFAULT_RENDER_SECONDS);
    let samples = render_to_vec(decoder.as_mut(), limit);
    write_wav(&args.out, &samples, RENDER_SAMPLE_RATE)
        .map_err(|e| format!("cannot write {}: {e}", args.out.display()))?;
    let is_midi = info.format.contains("MIDI");
    Ok(RenderReport {
        title: info.title,
        format: info.format,
        soundfont: is_midi.then_some(loaded.label),
        track_seconds: info.duration_secs,
        rendered_seconds: samples.len() as f64 / 2.0 / RENDER_SAMPLE_RATE as f64,
        rms: rms(&samples),
        peak: peak(&samples),
        out: args.out.clone(),
    })
}

/// The `--list-sources` table. Reads (or creates) the config file only; it
/// does not touch the network or the catalog cache.
pub fn list_sources(config_path: &Path) -> Result<String, String> {
    let config = Config::load_or_create(config_path).map_err(|e| e.to_string())?;
    let mut text = format!("{}\n", config_path.display());
    for source in &config.libraries {
        let location = source
            .base_url
            .as_deref()
            .or(source.path.as_deref())
            .unwrap_or("-");
        text.push_str(&format!(
            "{} {:<18} {:<22} {:<40} {}\n",
            if source.enabled { "[x]" } else { "[ ]" },
            source.id,
            source.kind.as_str(),
            source.name,
            location,
        ));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Command, String> {
        parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn parses_every_mode() {
        assert_eq!(p(&[]), Ok(Command::Gui { config: None, play: None, screenshot: None }));
        assert_eq!(p(&["--help"]), Ok(Command::Help));
        assert_eq!(p(&["-V"]), Ok(Command::Version));
        assert_eq!(
            p(&["--config", "c.json", "tune.mod"]),
            Ok(Command::Gui {
                config: Some("c.json".into()),
                play: Some("tune.mod".into()),
                screenshot: None
            })
        );
        assert_eq!(
            p(&["--play", "a.mid"]),
            Ok(Command::Gui { config: None, play: Some("a.mid".into()), screenshot: None })
        );
        assert_eq!(p(&["--list-sources"]), Ok(Command::ListSources { config: None }));
        assert_eq!(
            p(&["--screenshot", "shot.png"]),
            Ok(Command::Gui { config: None, play: None, screenshot: Some("shot.png".into()) })
        );
        assert_eq!(
            p(&["--render", "a.mid", "--out", "a.wav", "--seconds", "2.5", "--soundfont", "builtin"]),
            Ok(Command::Render(RenderArgs {
                input: "a.mid".into(),
                out: "a.wav".into(),
                seconds: Some(2.5),
                soundfont: Some("builtin".into()),
                config: None,
            }))
        );
    }

    #[test]
    fn rejects_bad_combinations() {
        assert!(p(&["--render", "a.mid"]).is_err());
        assert!(p(&["--out", "a.wav"]).is_err());
        assert!(p(&["--render", "a.mid", "--out", "a.wav", "--seconds", "0"]).is_err());
        assert!(p(&["--render", "a.mid", "--out", "a.wav", "--list-sources"]).is_err());
        assert!(p(&["--bogus"]).is_err());
        assert!(p(&["a.mid", "b.mid"]).is_err());
    }
}
