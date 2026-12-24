//! Library layer for Retro Music Player: configuration, remote catalog
//! sources, the metadata cache and track downloads.
//!
//! Nothing here touches audio or UI. Every call is blocking; a GUI is
//! expected to hold an `Arc<Library>` and call it from worker threads.

pub mod archive;
pub mod cache;
pub mod config;
pub mod error;
pub mod fetch;
pub mod files;
pub mod library;
pub mod soundfont;
pub mod sources;
pub mod text;
pub mod track;

pub use cache::{MetadataCache, SourceState};
pub use config::{
    Config, ConfigError, LibrarySource, PlaybackDefaults, Settings, SourceKind, SourceOptions,
    CONFIG_FILE_NAME, CONFIG_VERSION,
};
pub use error::{LibraryError, Result};
pub use fetch::{Fetcher, HttpFetcher, MockFetcher, Progress};
pub use files::FileCache;
pub use library::{Library, RefreshOutcome, SourceStatus};
pub use soundfont::SoundFontManager;
pub use sources::{build_source, Source, SourceContext};
pub use track::{FormatFilter, Track, TrackFormat};
