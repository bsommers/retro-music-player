//! Loading `libraries.json` and opening the library behind it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use retro_library::{Config, Fetcher, Library, LibraryError};

/// The config file to use: an explicit `--config` path, or the per-OS default.
pub fn config_path(explicit: Option<PathBuf>) -> PathBuf {
    explicit.unwrap_or_else(Config::default_path)
}

/// A loaded configuration with its library, ready for the UI.
pub struct Session {
    pub config_path: PathBuf,
    pub config: Config,
    pub library: Arc<Library>,
}

/// Why start-up could not complete. A broken config is distinguished so the
/// UI can offer to reset it instead of silently overwriting the file.
#[derive(Debug)]
pub enum StartupError {
    /// The config file exists but cannot be parsed or fails validation.
    BrokenConfig(LibraryError),
    /// Anything else: unwritable directories, database failure, ...
    Other(LibraryError),
}

impl std::fmt::Display for StartupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartupError::BrokenConfig(e) | StartupError::Other(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for StartupError {}

fn classify(e: LibraryError) -> StartupError {
    match e {
        LibraryError::ConfigParse { .. } | LibraryError::ConfigInvalid(_) => {
            StartupError::BrokenConfig(e)
        }
        other => StartupError::Other(other),
    }
}

/// Load the config (creating the default file on first run) and open the
/// library with the real HTTP client and per-OS directories.
pub fn open_session(config_path: &Path) -> Result<Session, StartupError> {
    let config = Config::load_or_create(config_path).map_err(classify)?;
    let library = Library::open(config.clone()).map_err(classify)?;
    Ok(Session { config_path: config_path.to_path_buf(), config, library: Arc::new(library) })
}

/// Like [`open_session`] with an explicit fetcher and directories.
pub fn open_session_with(
    config_path: &Path,
    fetcher: Arc<dyn Fetcher>,
    cache_dir: &Path,
    data_dir: &Path,
) -> Result<Session, StartupError> {
    let config = Config::load_or_create(config_path).map_err(classify)?;
    let library =
        Library::open_with(config.clone(), fetcher, cache_dir, data_dir).map_err(classify)?;
    Ok(Session { config_path: config_path.to_path_buf(), config, library: Arc::new(library) })
}

/// Replace a broken config with the defaults (the old file is kept as a
/// backup) and open a session on it. Returns the backup path, if any.
pub fn reset_and_open(config_path: &Path) -> Result<(Session, Option<PathBuf>), StartupError> {
    let (_, backup) = Config::reset_with_backup(config_path).map_err(classify)?;
    Ok((open_session(config_path)?, backup))
}
