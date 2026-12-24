//! `libraries.json`: application settings plus the list of library sources.

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{io_err, LibraryError, Result};

pub const CONFIG_FILE_NAME: &str = "libraries.json";
/// Schema version written to new files. Older versions are upgraded on
/// load; newer ones are rejected rather than half-understood.
pub const CONFIG_VERSION: u32 = 1;

/// GeneralUser GS by S. Christian Collins: a ~31 MB General MIDI SoundFont
/// whose licence allows use and bundling in software projects (see
/// THIRD_PARTY_LICENSES.md). Fetched only when the user asks for it.
pub const DEFAULT_SOUNDFONT_URL: &str =
    "https://github.com/mrbumpy409/GeneralUser-GS/raw/main/GeneralUser-GS.sf2";

pub const DEFAULT_LOCAL_LIBRARY: &str = "~/Music/RetroTracks";

const INTERPOLATION_MODES: &[&str] = &["default", "nearest", "linear", "cubic", "sinc"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub libraries: Vec<LibrarySource>,
}

fn default_version() -> u32 {
    CONFIG_VERSION
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// SoundFont to use for MIDI. `null` means: use the fetched font if
    /// there is one, otherwise the player's built-in font.
    pub soundfont_path: Option<String>,
    /// Where "fetch a better SoundFont" downloads from.
    pub soundfont_url: String,
    /// Directory for the catalog cache and streamed files. `null` selects
    /// the per-OS cache directory.
    pub cache_dir: Option<String>,
    /// Upper bound for streamed (download-to-cache) files.
    pub cache_limit_mb: u64,
    /// Where "save to library" puts files. Created if missing.
    pub local_library_path: String,
    pub playback: PlaybackDefaults,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            soundfont_path: None,
            soundfont_url: DEFAULT_SOUNDFONT_URL.to_string(),
            cache_dir: None,
            cache_limit_mb: 1024,
            local_library_path: DEFAULT_LOCAL_LIBRARY.to_string(),
            playback: PlaybackDefaults::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaybackDefaults {
    /// 0.0 ..= 1.0
    pub volume: f32,
    #[serde(rename = "loop")]
    pub looping: bool,
    /// 0 = mono, 100 = as authored, 200 = widest.
    pub stereo_separation: u32,
    /// One of `default`, `nearest`, `linear`, `cubic`, `sinc`.
    pub interpolation: String,
}

impl Default for PlaybackDefaults {
    fn default() -> Self {
        PlaybackDefaults {
            volume: 0.8,
            looping: false,
            stereo_separation: 100,
            interpolation: "default".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    /// A static HTML directory page of `.mid` links (VGMusic).
    MidiDirectory,
    /// Mirsoft's World of Game Music: per-game zip archives of MIDIs and modules.
    MidiAndModArchive,
    /// Aminet packages (`.lha` / `.zip`) whose members are the tracks.
    ArchivePackage,
    /// The Mod Archive's search.
    TrackerArchive,
    /// A hand-picked collection described on a web page.
    CuratedCollection,
    /// A directory on this machine.
    LocalFolder,
}

impl SourceKind {
    pub const ALL: [SourceKind; 6] = [
        Self::MidiDirectory,
        Self::MidiAndModArchive,
        Self::ArchivePackage,
        Self::TrackerArchive,
        Self::CuratedCollection,
        Self::LocalFolder,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::MidiDirectory => "MIDI directory",
            Self::MidiAndModArchive => "MIDI & module archive",
            Self::ArchivePackage => "Archive packages",
            Self::TrackerArchive => "Tracker archive",
            Self::CuratedCollection => "Curated collection",
            Self::LocalFolder => "Local folder",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::MidiDirectory => "midi_directory",
            Self::MidiAndModArchive => "midi_and_mod_archive",
            Self::ArchivePackage => "archive_package",
            Self::TrackerArchive => "tracker_archive",
            Self::CuratedCollection => "curated_collection",
            Self::LocalFolder => "local_folder",
        }
    }

    pub fn is_remote(self) -> bool {
        self != Self::LocalFolder
    }
}

/// Per-kind knobs. Every field is optional in the file; unused ones are
/// not written back.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SourceOptions {
    /// `midi_directory`: listing pages, relative to `base_url`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub start_paths: Vec<String>,
    /// `tracker_archive`, `midi_and_mod_archive`: the query a plain refresh
    /// runs (the Mod Archive cannot be listed without one).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search_query: Option<String>,
    /// `archive_package`: package paths relative to `base_url`
    /// (e.g. `mods/misc/C64_MID.lha`) indexed on refresh.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub packages: Vec<String>,
    /// `midi_and_mod_archive`: Mirsoft platform id (18 = Commodore 64/128).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform_id: Option<u32>,
    /// Paged listings: stop after this many pages.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_pages: Option<u32>,
    /// `curated_collection`: only follow links whose URL contains this text
    /// when looking for the collection's page on the reference site.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collection_hint: Option<String>,
    /// `curated_collection`: folder the collection is imported into and
    /// indexed from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub import_path: Option<String>,
    /// Cap for a single archive / bundle download.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_download_mb: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibrarySource {
    pub id: String,
    pub name: String,
    pub kind: SourceKind,
    /// Site root (or reference page) for remote kinds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// Directory for `local_folder`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "is_default_options")]
    pub options: SourceOptions,
}

fn default_true() -> bool {
    true
}

fn is_default_options(options: &SourceOptions) -> bool {
    *options == SourceOptions::default()
}

impl LibrarySource {
    /// A blank source of `kind`, for the "add library" form.
    pub fn new(id: impl Into<String>, name: impl Into<String>, kind: SourceKind) -> Self {
        LibrarySource {
            id: id.into(),
            name: name.into(),
            kind,
            base_url: None,
            path: None,
            description: String::new(),
            enabled: true,
            options: SourceOptions::default(),
        }
    }

    /// `base_url` without a trailing slash.
    pub fn base(&self) -> &str {
        self.base_url.as_deref().unwrap_or("").trim().trim_end_matches('/')
    }

    /// Refreshing this source downloads archives rather than just pages, so
    /// a GUI should not do it unprompted.
    pub fn is_heavy(&self) -> bool {
        matches!(self.kind, SourceKind::CuratedCollection)
    }
}

/// One thing wrong with a config. `validate` reports all of them at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    UnsupportedVersion(u32),
    EmptyId { index: usize },
    InvalidId { id: String },
    DuplicateId { id: String },
    EmptyName { id: String },
    MissingField { id: String, field: &'static str },
    InvalidUrl { id: String, url: String, reason: String },
    InvalidSetting { field: &'static str, reason: String },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedVersion(v) => write!(
                f,
                "config version {v} is newer than this build understands ({CONFIG_VERSION})"
            ),
            Self::EmptyId { index } => write!(f, "library #{} has no id", index + 1),
            Self::InvalidId { id } => write!(
                f,
                "library id '{id}' may only contain letters, digits, '-' and '_'"
            ),
            Self::DuplicateId { id } => write!(f, "library id '{id}' is used more than once"),
            Self::EmptyName { id } => write!(f, "library '{id}' has no name"),
            Self::MissingField { id, field } => write!(f, "library '{id}' needs '{field}'"),
            Self::InvalidUrl { id, url, reason } => {
                write!(f, "library '{id}': '{url}' is not a usable URL ({reason})")
            }
            Self::InvalidSetting { field, reason } => write!(f, "setting '{field}': {reason}"),
        }
    }
}

impl Default for Config {
    /// The six libraries the player ships with.
    fn default() -> Self {
        let vgmusic = LibrarySource {
            base_url: Some("https://vgmusic.com".into()),
            description: "Fan-sequenced MIDI files of classic C64/128 game soundtracks.".into(),
            options: SourceOptions {
                start_paths: vec!["/music/computer/commodore/commodore/".into()],
                ..Default::default()
            },
            ..LibrarySource::new(
                "vgmusic-c64",
                "VGMusic Commodore 64/128",
                SourceKind::MidiDirectory,
            )
        };
        let mirsoft = LibrarySource {
            base_url: Some("https://mirsoft.info".into()),
            description: "Searchable archive of C64 game MIDIs and tracker modules.".into(),
            options: SourceOptions {
                platform_id: Some(18),
                max_pages: Some(10),
                max_download_mb: Some(64),
                ..Default::default()
            },
            ..LibrarySource::new(
                "mirsoft-c64",
                "Mirsoft World of Game Music (C64/128)",
                SourceKind::MidiAndModArchive,
            )
        };
        let aminet = LibrarySource {
            base_url: Some("https://aminet.net".into()),
            description: "Classic Amiga-era C64 MIDI bundles.".into(),
            options: SourceOptions {
                packages: vec!["mods/misc/C64_MID.lha".into()],
                max_download_mb: Some(64),
                ..Default::default()
            },
            ..LibrarySource::new(
                "aminet-c64-midi",
                "Aminet C64 MIDI Packages",
                SourceKind::ArchivePackage,
            )
        };
        let modarchive = LibrarySource {
            base_url: Some("https://modarchive.org".into()),
            description: "Primary repository for .mod, .xm, .it, .s3m, and .ahx tracker \
                          modules and C64 SID covers."
                .into(),
            options: SourceOptions {
                search_query: Some("c64".into()),
                max_pages: Some(3),
                ..Default::default()
            },
            ..LibrarySource::new("modarchive", "The Mod Archive", SourceKind::TrackerArchive)
        };
        let tiny_music = LibrarySource {
            base_url: Some("http://retrospekt.com.au".into()),
            description: "Curated highlights across MOD, XM, IT, and S3M formats.".into(),
            options: SourceOptions {
                collection_hint: Some("tiny-music".into()),
                import_path: Some(format!("{DEFAULT_LOCAL_LIBRARY}/Tiny Music")),
                max_download_mb: Some(1536),
                ..Default::default()
            },
            ..LibrarySource::new(
                "tiny-music",
                "Tiny Music Curated Tracker Collection",
                SourceKind::CuratedCollection,
            )
        };
        let local = LibrarySource {
            path: Some(DEFAULT_LOCAL_LIBRARY.into()),
            description: "Tracks saved on this computer.".into(),
            ..LibrarySource::new("local", "Local Library Directory", SourceKind::LocalFolder)
        };
        Config {
            version: CONFIG_VERSION,
            settings: Settings::default(),
            libraries: vec![vgmusic, mirsoft, aminet, modarchive, tiny_music, local],
        }
    }
}

impl Config {
    /// `<per-OS config dir>/libraries.json`.
    pub fn default_path() -> PathBuf {
        match project_dirs() {
            Some(dirs) => dirs.config_dir().join(CONFIG_FILE_NAME),
            None => PathBuf::from(CONFIG_FILE_NAME),
        }
    }

    /// Parse and validate config text.
    pub fn from_json(text: &str) -> std::result::Result<Config, String> {
        serde_json::from_str::<Config>(text).map_err(|e| e.to_string())
    }

    pub fn to_json(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).expect("config is always serializable");
        text.push('\n');
        text
    }

    /// Read `path`. A missing file is an error here; see [`Config::load_or_create`].
    pub fn load(path: &Path) -> Result<Config> {
        let text = fs::read_to_string(path).map_err(io_err(path))?;
        let config = Config::from_json(&text).map_err(|message| LibraryError::ConfigParse {
            path: path.to_path_buf(),
            message,
        })?;
        config.validate().map_err(LibraryError::ConfigInvalid)?;
        Ok(config)
    }

    /// Load `path`, writing the defaults there first if it does not exist.
    /// A file that exists but cannot be parsed or validated is left exactly
    /// as it is and the error is returned.
    pub fn load_or_create(path: &Path) -> Result<Config> {
        if path.exists() {
            return Config::load(path);
        }
        let config = Config::default();
        config.save(path)?;
        Ok(config)
    }

    /// Replace a broken config with the defaults, keeping the old file next
    /// to it as `libraries.json.bak` (or `.bak.N`). Returns the backup path.
    pub fn reset_with_backup(path: &Path) -> Result<(Config, Option<PathBuf>)> {
        let mut backup = None;
        if path.exists() {
            let mut candidate = PathBuf::from(format!("{}.bak", path.display()));
            let mut n = 1;
            while candidate.exists() {
                n += 1;
                candidate = PathBuf::from(format!("{}.bak.{n}", path.display()));
            }
            fs::rename(path, &candidate).map_err(io_err(path))?;
            backup = Some(candidate);
        }
        let config = Config::default();
        config.save(path)?;
        Ok((config, backup))
    }

    /// Validate, then write atomically (temp file + rename) so a crash can
    /// never leave a truncated config behind.
    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate().map_err(LibraryError::ConfigInvalid)?;
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(io_err(parent))?;
        }
        let tmp = PathBuf::from(format!("{}.tmp-{}", path.display(), std::process::id()));
        let write = || -> std::io::Result<()> {
            let mut file = fs::File::create(&tmp)?;
            file.write_all(self.to_json().as_bytes())?;
            file.sync_all()?;
            fs::rename(&tmp, path)
        };
        write().map_err(|e| {
            let _ = fs::remove_file(&tmp);
            io_err(path)(e)
        })
    }

    pub fn source(&self, id: &str) -> Option<&LibrarySource> {
        self.libraries.iter().find(|s| s.id == id)
    }

    /// Every problem with this config, or `Ok` if there is none.
    pub fn validate(&self) -> std::result::Result<(), Vec<ConfigError>> {
        let mut errors = Vec::new();
        if self.version == 0 || self.version > CONFIG_VERSION {
            errors.push(ConfigError::UnsupportedVersion(self.version));
        }

        let s = &self.settings;
        if s.cache_limit_mb < 16 || s.cache_limit_mb > 1024 * 1024 {
            errors.push(ConfigError::InvalidSetting {
                field: "cache_limit_mb",
                reason: format!("{} is outside 16..=1048576", s.cache_limit_mb),
            });
        }
        if s.local_library_path.trim().is_empty() {
            errors.push(ConfigError::InvalidSetting {
                field: "local_library_path",
                reason: "must not be empty".into(),
            });
        }
        if matches!(&s.cache_dir, Some(d) if d.trim().is_empty()) {
            errors.push(ConfigError::InvalidSetting {
                field: "cache_dir",
                reason: "must be a path or null".into(),
            });
        }
        if matches!(&s.soundfont_path, Some(p) if p.trim().is_empty()) {
            errors.push(ConfigError::InvalidSetting {
                field: "soundfont_path",
                reason: "must be a path or null".into(),
            });
        }
        if !s.soundfont_url.trim().is_empty() {
            if let Err(reason) = check_url(&s.soundfont_url) {
                errors.push(ConfigError::InvalidSetting { field: "soundfont_url", reason });
            }
        }
        let p = &s.playback;
        if !(0.0..=1.0).contains(&p.volume) {
            errors.push(ConfigError::InvalidSetting {
                field: "playback.volume",
                reason: format!("{} is outside 0.0..=1.0", p.volume),
            });
        }
        if p.stereo_separation > 200 {
            errors.push(ConfigError::InvalidSetting {
                field: "playback.stereo_separation",
                reason: format!("{} is outside 0..=200", p.stereo_separation),
            });
        }
        if !INTERPOLATION_MODES.contains(&p.interpolation.as_str()) {
            errors.push(ConfigError::InvalidSetting {
                field: "playback.interpolation",
                reason: format!(
                    "'{}' is not one of {}",
                    p.interpolation,
                    INTERPOLATION_MODES.join(", ")
                ),
            });
        }

        let mut seen = HashSet::new();
        for (index, lib) in self.libraries.iter().enumerate() {
            let id = lib.id.clone();
            if id.trim().is_empty() {
                errors.push(ConfigError::EmptyId { index });
                continue;
            }
            if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                errors.push(ConfigError::InvalidId { id: id.clone() });
            }
            if !seen.insert(id.clone()) {
                errors.push(ConfigError::DuplicateId { id: id.clone() });
            }
            if lib.name.trim().is_empty() {
                errors.push(ConfigError::EmptyName { id: id.clone() });
            }
            if lib.kind.is_remote() {
                match lib.base_url.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
                    None => errors.push(ConfigError::MissingField { id: id.clone(), field: "base_url" }),
                    Some(url) => {
                        if let Err(reason) = check_url(url) {
                            errors.push(ConfigError::InvalidUrl {
                                id: id.clone(),
                                url: url.to_string(),
                                reason,
                            });
                        }
                    }
                }
            } else if lib.path.as_deref().map(str::trim).filter(|p| !p.is_empty()).is_none() {
                errors.push(ConfigError::MissingField { id: id.clone(), field: "path" });
            }
            let o = &lib.options;
            match lib.kind {
                SourceKind::MidiDirectory if o.start_paths.is_empty() => {
                    errors.push(ConfigError::MissingField { id: id.clone(), field: "options.start_paths" })
                }
                SourceKind::TrackerArchive
                    if o.search_query.as_deref().map(str::trim).unwrap_or("").is_empty() =>
                {
                    errors.push(ConfigError::MissingField { id: id.clone(), field: "options.search_query" })
                }
                SourceKind::CuratedCollection
                    if o.import_path.as_deref().map(str::trim).unwrap_or("").is_empty() =>
                {
                    errors.push(ConfigError::MissingField { id: id.clone(), field: "options.import_path" })
                }
                _ => {}
            }
            if matches!(o.max_pages, Some(0)) || matches!(o.max_pages, Some(n) if n > 500) {
                errors.push(ConfigError::InvalidSetting {
                    field: "options.max_pages",
                    reason: format!("library '{id}': must be within 1..=500"),
                });
            }
            if matches!(o.max_download_mb, Some(0)) {
                errors.push(ConfigError::InvalidSetting {
                    field: "options.max_download_mb",
                    reason: format!("library '{id}': must be at least 1"),
                });
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// The save target, tilde-expanded.
    pub fn local_library_dir(&self) -> PathBuf {
        expand_tilde(&self.settings.local_library_path)
    }

    /// Create the local library folder (and every enabled local source's
    /// folder) if missing. Returns the save target.
    pub fn ensure_local_dirs(&self) -> Result<PathBuf> {
        let dir = self.local_library_dir();
        fs::create_dir_all(&dir).map_err(io_err(&dir))?;
        for lib in &self.libraries {
            if lib.enabled && lib.kind == SourceKind::LocalFolder {
                if let Some(path) = &lib.path {
                    let path = expand_tilde(path);
                    fs::create_dir_all(&path).map_err(io_err(&path))?;
                }
            }
        }
        Ok(dir)
    }

    /// The catalog/stream cache directory, honouring `settings.cache_dir`.
    pub fn cache_dir(&self) -> PathBuf {
        match &self.settings.cache_dir {
            Some(dir) => expand_tilde(dir),
            None => match project_dirs() {
                Some(dirs) => dirs.cache_dir().to_path_buf(),
                None => std::env::temp_dir().join("retro-music-player"),
            },
        }
    }

    /// Per-OS data directory (fetched SoundFonts live here).
    pub fn data_dir() -> PathBuf {
        match project_dirs() {
            Some(dirs) => dirs.data_dir().to_path_buf(),
            None => std::env::temp_dir().join("retro-music-player-data"),
        }
    }

    pub fn cache_limit_bytes(&self) -> u64 {
        self.settings.cache_limit_mb.saturating_mul(1024 * 1024)
    }
}

fn project_dirs() -> Option<directories::ProjectDirs> {
    directories::ProjectDirs::from("", "", "RetroMusicPlayer")
}

fn check_url(url: &str) -> std::result::Result<(), String> {
    let parsed = url::Url::parse(url.trim()).map_err(|e| e.to_string())?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => return Err(format!("scheme '{other}' is not http or https")),
    }
    if !matches!(parsed.host_str(), Some(host) if !host.is_empty()) {
        return Err("no host".into());
    }
    Ok(())
}

/// Expand a leading `~` to the user's home directory.
pub fn expand_tilde(path: &str) -> PathBuf {
    let path = path.trim();
    let rest = if path == "~" {
        Some("")
    } else {
        path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\"))
    };
    match (rest, directories::BaseDirs::new()) {
        (Some(rest), Some(dirs)) => {
            let mut out = dirs.home_dir().to_path_buf();
            for part in rest.split(['/', '\\']).filter(|p| !p.is_empty()) {
                out.push(part);
            }
            out
        }
        _ => PathBuf::from(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_has_the_six_libraries_and_validates() {
        let config = Config::default();
        assert_eq!(config.validate(), Ok(()));
        let summary: Vec<(&str, SourceKind, Option<&str>)> = config
            .libraries
            .iter()
            .map(|l| (l.id.as_str(), l.kind, l.base_url.as_deref()))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("vgmusic-c64", SourceKind::MidiDirectory, Some("https://vgmusic.com")),
                ("mirsoft-c64", SourceKind::MidiAndModArchive, Some("https://mirsoft.info")),
                ("aminet-c64-midi", SourceKind::ArchivePackage, Some("https://aminet.net")),
                ("modarchive", SourceKind::TrackerArchive, Some("https://modarchive.org")),
                ("tiny-music", SourceKind::CuratedCollection, Some("http://retrospekt.com.au")),
                ("local", SourceKind::LocalFolder, None),
            ]
        );
        assert!(config.libraries.iter().all(|l| l.enabled && !l.description.is_empty()));
        let aminet = config.source("aminet-c64-midi").unwrap();
        assert!(aminet.options.packages.iter().any(|p| p.ends_with("C64_MID.lha")));
        assert_eq!(config.source("mirsoft-c64").unwrap().options.platform_id, Some(18));
        let local = config.source("local").unwrap();
        assert_eq!(local.path.as_deref(), Some("~/Music/RetroTracks"));
        assert_eq!(config.settings.local_library_path, "~/Music/RetroTracks");
    }

    #[test]
    fn json_round_trip_is_lossless_and_uses_spec_kind_names() {
        let config = Config::default();
        let text = config.to_json();
        for kind in SourceKind::ALL {
            assert!(text.contains(&format!("\"kind\": \"{}\"", kind.as_str())), "{kind:?}");
        }
        assert!(text.contains("\"loop\": false"));
        assert_eq!(Config::from_json(&text).unwrap(), config);
    }

    #[test]
    fn missing_fields_take_defaults() {
        let config = Config::from_json(
            r#"{"libraries":[{"id":"x","name":"X","kind":"local_folder","path":"/tmp/x"}]}"#,
        )
        .unwrap();
        assert_eq!(config.version, CONFIG_VERSION);
        assert_eq!(config.settings, Settings::default());
        assert!(config.libraries[0].enabled);
        assert_eq!(config.validate(), Ok(()));
    }

    #[test]
    fn save_and_load_or_create() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join(CONFIG_FILE_NAME);
        let created = Config::load_or_create(&path).unwrap();
        assert_eq!(created, Config::default());
        assert!(path.exists());

        let mut edited = created.clone();
        edited.settings.cache_limit_mb = 64;
        edited.libraries[0].enabled = false;
        edited.save(&path).unwrap();
        assert_eq!(Config::load_or_create(&path).unwrap(), edited);
        // No temp files left behind.
        let leftovers: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(leftovers, vec![CONFIG_FILE_NAME.to_string()]);
    }

    #[test]
    fn corrupt_file_is_reported_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CONFIG_FILE_NAME);
        fs::write(&path, "{ this is not json").unwrap();
        let err = Config::load_or_create(&path).unwrap_err();
        assert!(matches!(err, LibraryError::ConfigParse { .. }), "{err}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ this is not json");

        let (config, backup) = Config::reset_with_backup(&path).unwrap();
        assert_eq!(config, Config::default());
        let backup = backup.unwrap();
        assert_eq!(fs::read_to_string(backup).unwrap(), "{ this is not json");
        assert_eq!(Config::load(&path).unwrap(), Config::default());
    }

    #[test]
    fn invalid_configs_are_rejected_with_specific_errors() {
        let mut config = Config { version: 99, ..Config::default() };
        config.settings.cache_limit_mb = 0;
        config.settings.playback.volume = 1.5;
        config.settings.playback.stereo_separation = 500;
        config.settings.playback.interpolation = "bilinear".into();
        config.settings.soundfont_url = "ftp://example.org/font.sf2".into();
        config.libraries[0].base_url = Some("gopher://vgmusic.com".into());
        config.libraries[0].options.start_paths.clear();
        config.libraries[1].base_url = None;
        config.libraries[2].id = "vgmusic-c64".into();
        config.libraries[3].options.search_query = Some("  ".into());
        config.libraries[4].name = " ".into();
        config.libraries[5].path = None;
        config.libraries.push(LibrarySource::new("", "No id", SourceKind::LocalFolder));
        config.libraries.push(LibrarySource {
            path: Some("/tmp".into()),
            ..LibrarySource::new("bad id!", "Bad", SourceKind::LocalFolder)
        });

        let errors = config.validate().unwrap_err();
        let has = |want: &dyn Fn(&ConfigError) -> bool| errors.iter().any(want);
        assert!(has(&|e| *e == ConfigError::UnsupportedVersion(99)));
        for field in [
            "cache_limit_mb",
            "playback.volume",
            "playback.stereo_separation",
            "playback.interpolation",
            "soundfont_url",
        ] {
            assert!(
                has(&|e| matches!(e, ConfigError::InvalidSetting { field: f, .. } if *f == field)),
                "{field}"
            );
        }
        assert!(has(&|e| matches!(e, ConfigError::InvalidUrl { id, .. } if id == "vgmusic-c64")));
        assert!(has(&|e| *e
            == ConfigError::MissingField { id: "vgmusic-c64".into(), field: "options.start_paths" }));
        assert!(has(&|e| *e
            == ConfigError::MissingField { id: "mirsoft-c64".into(), field: "base_url" }));
        assert!(has(&|e| *e == ConfigError::DuplicateId { id: "vgmusic-c64".into() }));
        assert!(has(&|e| *e
            == ConfigError::MissingField { id: "modarchive".into(), field: "options.search_query" }));
        assert!(has(&|e| *e == ConfigError::EmptyName { id: "tiny-music".into() }));
        assert!(has(&|e| *e == ConfigError::MissingField { id: "local".into(), field: "path" }));
        assert!(has(&|e| *e == ConfigError::EmptyId { index: 6 }));
        assert!(has(&|e| *e == ConfigError::InvalidId { id: "bad id!".into() }));

        // An invalid config is never written.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CONFIG_FILE_NAME);
        assert!(matches!(config.save(&path), Err(LibraryError::ConfigInvalid(_))));
        assert!(!path.exists());
    }

    #[test]
    fn unknown_kind_is_a_parse_error() {
        let err = Config::from_json(r#"{"libraries":[{"id":"x","name":"X","kind":"ftp_site"}]}"#)
            .unwrap_err();
        assert!(err.contains("ftp_site"), "{err}");
    }

    #[test]
    fn tilde_expansion() {
        let home = directories::BaseDirs::new().unwrap().home_dir().to_path_buf();
        assert_eq!(expand_tilde("~"), home);
        assert_eq!(expand_tilde("~/Music/RetroTracks"), home.join("Music").join("RetroTracks"));
        assert_eq!(expand_tilde("/abs/path"), PathBuf::from("/abs/path"));
        assert_eq!(expand_tilde("~user/x"), PathBuf::from("~user/x"));
    }

    #[test]
    fn local_dirs_are_created() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        let target = dir.path().join("Music").join("RetroTracks");
        config.settings.local_library_path = target.to_string_lossy().into_owned();
        config.libraries[5].path = Some(dir.path().join("other").to_string_lossy().into_owned());
        assert_eq!(config.ensure_local_dirs().unwrap(), target);
        assert!(target.is_dir());
        assert!(dir.path().join("other").is_dir());
    }
}
