//! The facade a GUI holds: one object for config, catalogs, search,
//! downloads and the SoundFont.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use crate::archive::{self, ArchiveKind, MAX_MEMBER_BYTES};
use crate::cache::{MetadataCache, SourceState};
use crate::config::{expand_tilde, Config, LibrarySource, SourceKind};
use crate::error::{io_err, LibraryError, Result};
use crate::fetch::{Fetcher, HttpFetcher, Progress};
use crate::files::FileCache;
use crate::soundfont::SoundFontManager;
use crate::sources::{
    build_source, cached_archive, discard_cached_archive, download_key, max_download_bytes,
    member_tracks, Source, SourceContext,
};
use crate::text::{sanitize_file_name, url_file_name};
use crate::track::{FormatFilter, Track};

/// Largest single (non-archive) track download.
const MAX_TRACK_BYTES: u64 = 128 * 1024 * 1024;
/// Search results are capped; nobody scrolls further and the UI stays fast.
pub const MAX_SEARCH_RESULTS: usize = 5000;

/// A configured source together with what the cache knows about it.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceStatus {
    pub source: LibrarySource,
    pub state: SourceState,
}

/// Result of refreshing or remotely searching a source.
#[derive(Debug, Clone, PartialEq)]
pub struct RefreshOutcome {
    pub tracks: Vec<Track>,
    /// `true` when the site could not be reached (or parsed) and `tracks`
    /// come from the cache instead.
    pub stale: bool,
    /// Unix seconds of the last successful refresh of this source.
    pub fetched_at: Option<u64>,
    /// Why the live fetch failed, when `stale`.
    pub error: Option<String>,
}

struct State {
    config: Config,
    cache: MetadataCache,
    files: FileCache,
    soundfonts: SoundFontManager,
}

/// Thread-safe; share it as `Arc<Library>` and call from worker threads.
pub struct Library {
    state: RwLock<Arc<State>>,
    fetcher: Arc<dyn Fetcher>,
    /// Fixed directories (tests); otherwise they follow the config.
    dirs: Option<(PathBuf, PathBuf)>,
}

impl Library {
    /// Open with the real HTTP client and per-OS directories. Validates the
    /// config and creates the local library folder.
    pub fn open(config: Config) -> Result<Self> {
        Self::build(config, Arc::new(HttpFetcher::new()), None)
    }

    /// Open with an explicit fetcher and directories (tests, portable mode).
    pub fn open_with(
        config: Config,
        fetcher: Arc<dyn Fetcher>,
        cache_dir: impl Into<PathBuf>,
        data_dir: impl Into<PathBuf>,
    ) -> Result<Self> {
        Self::build(config, fetcher, Some((cache_dir.into(), data_dir.into())))
    }

    fn build(
        config: Config,
        fetcher: Arc<dyn Fetcher>,
        dirs: Option<(PathBuf, PathBuf)>,
    ) -> Result<Self> {
        let state = Self::make_state(config, dirs.as_ref())?;
        Ok(Library { state: RwLock::new(Arc::new(state)), fetcher, dirs })
    }

    fn make_state(config: Config, dirs: Option<&(PathBuf, PathBuf)>) -> Result<State> {
        config.validate().map_err(LibraryError::ConfigInvalid)?;
        config.ensure_local_dirs()?;
        let (cache_dir, data_dir) = match dirs {
            Some((cache, data)) => (cache.clone(), data.clone()),
            None => (config.cache_dir(), Config::data_dir()),
        };
        let cache = MetadataCache::open(&cache_dir.join("catalog.sqlite"))?;
        // Sources removed from the config should not linger in search results.
        for id in cache.known_sources()? {
            if config.source(&id).is_none() {
                cache.remove_source(&id)?;
            }
        }
        let files = FileCache::new(cache_dir.join("files"), config.cache_limit_bytes())?;
        files.evict(&[]);
        let soundfonts = SoundFontManager::new(
            config.settings.soundfont_path.as_deref().map(expand_tilde),
            data_dir.join("soundfonts"),
        );
        Ok(State { config, cache, files, soundfonts })
    }

    fn state(&self) -> Arc<State> {
        self.state.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// A copy of the active configuration.
    pub fn config(&self) -> Config {
        self.state().config.clone()
    }

    /// Switch to a new configuration without restarting. On error the
    /// previous configuration stays active.
    pub fn reload(&self, config: Config) -> Result<()> {
        let state = Self::make_state(config, self.dirs.as_ref())?;
        *self.state.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(state);
        Ok(())
    }

    /// Every configured source (enabled or not) with its cache status.
    pub fn sources(&self) -> Result<Vec<SourceStatus>> {
        let state = self.state();
        state
            .config
            .libraries
            .iter()
            .map(|source| {
                Ok(SourceStatus { source: source.clone(), state: state.cache.source_state(&source.id)? })
            })
            .collect()
    }

    fn source_config(state: &State, source_id: &str) -> Result<LibrarySource> {
        state
            .config
            .source(source_id)
            .cloned()
            .ok_or_else(|| LibraryError::UnknownSource(source_id.to_string()))
    }

    fn with_source<T>(
        &self,
        state: &State,
        source_id: &str,
        progress: &dyn Fn(Progress),
        f: impl FnOnce(&dyn Source, &SourceContext<'_>) -> Result<T>,
    ) -> Result<T> {
        let config = Self::source_config(state, source_id)?;
        let source = build_source(&config)?;
        let ctx = SourceContext { fetcher: self.fetcher.as_ref(), files: &state.files, progress };
        f(source.as_ref(), &ctx)
    }

    /// Re-index a source from its site (or folder) and cache the result.
    ///
    /// If that fails but tracks are cached from an earlier run, they are
    /// returned with `stale: true` and the reason in `error`; only a failure
    /// with nothing cached is an `Err`.
    pub fn refresh(&self, source_id: &str, progress: &dyn Fn(Progress)) -> Result<RefreshOutcome> {
        let state = self.state();
        let result = self.with_source(&state, source_id, progress, |source, ctx| source.browse(ctx));
        match result {
            Ok(tracks) => {
                state.cache.replace_source(source_id, &tracks)?;
                Ok(RefreshOutcome {
                    tracks: state.cache.tracks(source_id)?,
                    stale: false,
                    fetched_at: state.cache.source_state(source_id)?.fetched_at,
                    error: None,
                })
            }
            Err(LibraryError::UnknownSource(id)) => Err(LibraryError::UnknownSource(id)),
            Err(e) => {
                state.cache.record_error(source_id, &e.to_string())?;
                let cached = state.cache.tracks(source_id)?;
                if cached.is_empty() {
                    return Err(e);
                }
                Ok(RefreshOutcome {
                    tracks: cached,
                    stale: true,
                    fetched_at: state.cache.source_state(source_id)?.fetched_at,
                    error: Some(e.to_string()),
                })
            }
        }
    }

    /// Cached tracks of one source (no network).
    pub fn tracks(&self, source_id: &str) -> Result<Vec<Track>> {
        let state = self.state();
        Self::source_config(&state, source_id)?;
        state.cache.tracks(source_id)
    }

    /// Search the cached catalogs of all enabled sources (no network).
    pub fn search(&self, query: &str, filter: FormatFilter) -> Result<Vec<Track>> {
        self.search_in(None, query, filter)
    }

    /// Like [`Library::search`], restricted to one source when given.
    pub fn search_in(
        &self,
        source_id: Option<&str>,
        query: &str,
        filter: FormatFilter,
    ) -> Result<Vec<Track>> {
        let state = self.state();
        let sources: Vec<String> = match source_id {
            Some(id) => vec![Self::source_config(&state, id)?.id],
            None => state.config.libraries.iter().filter(|s| s.enabled).map(|s| s.id.clone()).collect(),
        };
        state.cache.search(Some(&sources), query, filter, MAX_SEARCH_RESULTS)
    }

    /// Whether [`Library::search_remote`] can find tracks beyond the cached
    /// listing for this source.
    pub fn has_remote_search(&self, source_id: &str) -> bool {
        let state = self.state();
        Self::source_config(&state, source_id)
            .and_then(|config| build_source(&config))
            .map(|source| source.has_remote_search())
            .unwrap_or(false)
    }

    /// Ask the site itself for `query` and merge the results into the cache.
    /// Falls back to the cached catalog (flagged stale) when offline.
    pub fn search_remote(
        &self,
        source_id: &str,
        query: &str,
        progress: &dyn Fn(Progress),
    ) -> Result<RefreshOutcome> {
        let state = self.state();
        let result =
            self.with_source(&state, source_id, progress, |source, ctx| source.search(ctx, query));
        let fetched_at = state.cache.source_state(source_id)?.fetched_at;
        match result {
            Ok(tracks) => {
                // Do not clobber archives the user already expanded.
                let fresh: Vec<Track> = tracks
                    .iter()
                    .filter(|t| !(t.is_archive && self.is_expanded(&state, t)))
                    .cloned()
                    .collect();
                state.cache.upsert(&fresh)?;
                Ok(RefreshOutcome { tracks, stale: false, fetched_at, error: None })
            }
            Err(LibraryError::UnknownSource(id)) => Err(LibraryError::UnknownSource(id)),
            Err(e) => {
                let cached = state.cache.search(
                    Some(&[source_id.to_string()]),
                    query,
                    FormatFilter::All,
                    MAX_SEARCH_RESULTS,
                )?;
                if cached.is_empty() {
                    return Err(e);
                }
                Ok(RefreshOutcome {
                    tracks: cached,
                    stale: true,
                    fetched_at,
                    error: Some(e.to_string()),
                })
            }
        }
    }

    fn is_expanded(&self, state: &State, archive: &Track) -> bool {
        state
            .cache
            .tracks(&archive.source_id)
            .map(|tracks| tracks.iter().any(|t| t.id.starts_with(&format!("{}/", archive.id))))
            .unwrap_or(false)
    }

    /// Download the archive behind `track` into the file cache.
    fn archive_path(
        &self,
        state: &State,
        track: &Track,
        progress: &dyn Fn(Progress),
    ) -> Result<PathBuf> {
        let config = Self::source_config(state, &track.source_id)?;
        let url = build_source(&config)?.resolve_download_url(track);
        let label = format!("Downloading {}", track.collection_or_title());
        cached_archive(
            &state.files,
            self.fetcher.as_ref(),
            track,
            &url,
            max_download_bytes(&config),
            &|done, total| progress(Progress { message: label.clone(), done, total }),
        )
    }

    /// List the tracks inside an archive entry (`track.is_archive`),
    /// downloading it if needed, and replace the entry with them in the cache.
    pub fn expand(&self, track: &Track, progress: &dyn Fn(Progress)) -> Result<Vec<Track>> {
        if !track.is_archive {
            return Ok(vec![track.clone()]);
        }
        let state = self.state();
        let path = self.archive_path(&state, track, progress)?;
        let members = match member_tracks(track, &path) {
            Ok(members) => members,
            Err(e) => {
                discard_cached_archive(&state.files, track);
                return Err(e);
            }
        };
        if members.is_empty() {
            return Err(LibraryError::Archive {
                archive: track.file_name.clone(),
                message: "contains no playable files".into(),
            });
        }
        state.cache.replace_archive(track, &members)?;
        Ok(members)
    }

    /// Make `track` available as a local file and return its path: local
    /// tracks as they are, remote ones through the stream cache. For an
    /// archive entry this is its first track.
    pub fn fetch_track(&self, track: &Track, progress: &dyn Fn(Progress)) -> Result<PathBuf> {
        if let Some(path) = &track.local_path {
            return if path.is_file() {
                Ok(path.clone())
            } else {
                Err(io_err(path)(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "file is no longer there (refresh the library)",
                )))
            };
        }
        if track.is_archive {
            let members = self.expand(track, progress)?;
            return self.fetch_track(&members[0], progress);
        }
        let state = self.state();
        let key = download_key(track);
        if let Some(member) = &track.archive_member {
            let member_key = format!("{key}|{member}");
            if let Some(path) = state.files.get(&member_key, &track.file_name) {
                return Ok(path);
            }
            let archive_path = self.archive_path(&state, track, progress)?;
            let kind = ArchiveKind::detect(&archive_path, &url_file_name(&track.download_url))
                .ok_or_else(|| {
                    discard_cached_archive(&state.files, track);
                    LibraryError::Archive {
                        archive: track.collection.clone(),
                        message: "the download is not a .lha or .zip archive".into(),
                    }
                })?;
            return state.files.get_or_insert_with(&member_key, &track.file_name, |dest| {
                archive::extract_member(&archive_path, kind, member, dest, MAX_MEMBER_BYTES).map(|_| ())
            });
        }
        let config = Self::source_config(&state, &track.source_id)?;
        let url = build_source(&config)?.resolve_download_url(track);
        let label = format!("Downloading {}", track.file_name);
        let path = state.files.fetch(
            self.fetcher.as_ref(),
            &key,
            &url,
            &track.file_name,
            MAX_TRACK_BYTES,
            &|done, total| progress(Progress { message: label.clone(), done, total }),
        )?;
        if looks_like_html(&path) {
            // Sites answer missing or rate-limited downloads with a web page.
            state.files.remove(&key, &track.file_name);
            return Err(LibraryError::Unsupported(format!(
                "{} served a web page instead of the file (it may have been removed)",
                track.download_url
            )));
        }
        Ok(path)
    }

    /// Copy `track` into the local library folder, under a sub-folder named
    /// after its game/collection. Names from the network are sanitized; an
    /// identical existing file is reused, a different one is never overwritten.
    pub fn save_to_library(&self, track: &Track, progress: &dyn Fn(Progress)) -> Result<PathBuf> {
        let source_path = self.fetch_track(track, progress)?;
        let state = self.state();
        let root = state.config.ensure_local_dirs()?;
        if track.is_local() && source_path.starts_with(&root) {
            return Ok(source_path);
        }
        // An archive entry resolves to its first member: name the copy after that.
        let cached_name = source_path.file_name().map(|n| n.to_string_lossy().into_owned());
        let file_name = if track.is_archive {
            cached_name
                .as_deref()
                .and_then(|n| n.split_once('-').map(|(_, rest)| rest.to_string()))
                .unwrap_or_else(|| track.file_name.clone())
        } else {
            track.file_name.clone()
        };
        let folder = if track.collection.trim().is_empty() {
            state.config.source(&track.source_id).map(|s| s.name.clone()).unwrap_or_default()
        } else {
            track.collection.clone()
        };
        let dir = root.join(sanitize_file_name(&folder));
        fs::create_dir_all(&dir).map_err(io_err(&dir))?;
        let dest = unique_destination(&dir, &sanitize_file_name(&file_name), &source_path)?;
        if !dest.exists() {
            let tmp = PathBuf::from(format!("{}.part", dest.display()));
            fs::copy(&source_path, &tmp).map_err(io_err(&tmp))?;
            fs::rename(&tmp, &dest).map_err(io_err(&dest))?;
        }
        // Make the saved file show up under any local-folder source that
        // covers it, without a rescan.
        for source in state.config.libraries.iter().filter(|s| s.kind == SourceKind::LocalFolder) {
            let Some(path) = source.path.as_deref() else { continue };
            let source_root = expand_tilde(path);
            if dest.starts_with(&source_root) {
                if let Some(local) = Track::local(&source.id, &dest, &source_root) {
                    state.cache.upsert(&[local])?;
                }
            }
        }
        Ok(dest)
    }

    /// Download and unpack a curated collection's bundle into its import
    /// folder, then index it. This can be a very large download.
    pub fn import_collection(
        &self,
        source_id: &str,
        progress: &dyn Fn(Progress),
    ) -> Result<RefreshOutcome> {
        let state = self.state();
        self.with_source(&state, source_id, progress, |source, ctx| source.import(ctx))?;
        self.refresh(source_id, progress)
    }

    /// The SoundFont to use for MIDI, or `None` for the player's built-in one.
    pub fn soundfont(&self) -> Option<PathBuf> {
        self.state().soundfonts.resolve()
    }

    /// Download the configured General MIDI SoundFont (`settings.soundfont_url`).
    pub fn fetch_soundfont(&self, progress: &dyn Fn(Progress)) -> Result<PathBuf> {
        let state = self.state();
        state.soundfonts.fetch(self.fetcher.as_ref(), &state.config.settings.soundfont_url, progress)
    }

    /// Bytes used by streamed files.
    pub fn cache_usage(&self) -> u64 {
        self.state().files.usage()
    }

    /// Delete all streamed files (catalog metadata is kept). Returns bytes freed.
    pub fn clear_file_cache(&self) -> u64 {
        self.state().files.clear()
    }
}

impl Track {
    fn collection_or_title(&self) -> &str {
        if self.collection.is_empty() {
            &self.title
        } else {
            &self.collection
        }
    }
}

fn looks_like_html(path: &Path) -> bool {
    let mut head = [0u8; 256];
    let n = fs::File::open(path).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    let text = String::from_utf8_lossy(&head[..n]).trim_start().to_ascii_lowercase();
    text.starts_with("<!doctype html") || text.starts_with("<html")
}

fn same_content(a: &Path, b: &Path) -> bool {
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(ma), Ok(mb)) if ma.len() == mb.len() => match (fs::read(a), fs::read(b)) {
            (Ok(x), Ok(y)) => x == y,
            _ => false,
        },
        _ => false,
    }
}

/// `dir/name`, or `dir/name (2)` ... if a different file already has that
/// name. Returns an existing path only when it already holds `source`'s bytes.
fn unique_destination(dir: &Path, name: &str, source: &Path) -> Result<PathBuf> {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), format!(".{ext}")),
        _ => (name.to_string(), String::new()),
    };
    for n in 1..10_000 {
        let candidate = if n == 1 { dir.join(name) } else { dir.join(format!("{stem} ({n}){ext}")) };
        if !candidate.exists() || same_content(&candidate, source) {
            return Ok(candidate);
        }
    }
    Err(io_err(dir)(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "too many files with the same name",
    )))
}
