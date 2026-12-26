//! One provider per [`SourceKind`], all behind the [`Source`] trait.
//!
//! Parsing lives in pure `parse_*` functions (HTML in, tracks out) so it can
//! be tested against saved pages; the providers only add fetching and paging.

pub mod aminet;
pub mod curated;
pub mod local;
pub mod mirsoft;
pub mod modarchive;
pub mod vgmusic;

use std::path::{Path, PathBuf};

use crate::archive::{self, ArchiveKind};
use crate::config::{LibrarySource, SourceKind};
use crate::error::{LibraryError, Result};
use crate::fetch::{Fetcher, Progress};
use crate::files::FileCache;
use crate::track::Track;

/// Default cap for one archive download when the source sets none.
pub const DEFAULT_MAX_DOWNLOAD_MB: u64 = 64;

/// What a source needs from its host while it works.
pub struct SourceContext<'a> {
    pub fetcher: &'a dyn Fetcher,
    /// Archives downloaded while indexing land here, so playing a member
    /// later does not download the archive again.
    pub files: &'a FileCache,
    pub progress: &'a dyn Fn(Progress),
}

impl SourceContext<'_> {
    pub fn report(&self, message: impl Into<String>) {
        (self.progress)(Progress::message(message));
    }

    /// A byte-progress callback for `Fetcher::download` labelled `message`.
    pub fn download_progress<'b>(&'b self, message: &'b str) -> impl Fn(u64, Option<u64>) + 'b {
        move |done, total| (self.progress)(Progress { message: message.to_string(), done, total })
    }
}

pub trait Source: Send + Sync {
    /// Index the source's default listing.
    fn browse(&self, ctx: &SourceContext<'_>) -> Result<Vec<Track>>;

    /// Ask the site itself for `query`. Sources without a search endpoint
    /// filter their listing instead.
    fn search(&self, ctx: &SourceContext<'_>, query: &str) -> Result<Vec<Track>> {
        let terms: Vec<String> = query.to_lowercase().split_whitespace().map(String::from).collect();
        let mut tracks = self.browse(ctx)?;
        tracks.retain(|t| {
            let haystack = t.search_text();
            terms.iter().all(|term| haystack.contains(term))
        });
        Ok(tracks)
    }

    /// Whether [`Source::search`] reaches beyond what `browse` indexes.
    fn has_remote_search(&self) -> bool {
        false
    }

    /// The URL to request for `track` right now. Differs from
    /// `track.download_url` only where links carry a short-lived token.
    fn resolve_download_url(&self, track: &Track) -> String {
        track.download_url.clone()
    }

    /// Fetch a collection that is only published as one big bundle into its
    /// import folder. Returns that folder.
    fn import(&self, _ctx: &SourceContext<'_>) -> Result<PathBuf> {
        Err(LibraryError::Unsupported("this library has nothing to import".into()))
    }
}

/// Instantiate the provider for a configured source.
pub fn build_source(config: &LibrarySource) -> Result<Box<dyn Source>> {
    Ok(match config.kind {
        SourceKind::MidiDirectory => Box::new(vgmusic::MidiDirectorySource::new(config)),
        SourceKind::MidiAndModArchive => Box::new(mirsoft::MirsoftSource::new(config)),
        SourceKind::ArchivePackage => Box::new(aminet::AminetSource::new(config)),
        SourceKind::TrackerArchive => Box::new(modarchive::ModArchiveSource::new(config)),
        SourceKind::CuratedCollection => Box::new(curated::CuratedSource::new(config)),
        SourceKind::LocalFolder => Box::new(local::LocalFolderSource::new(config)?),
    })
}

pub(crate) fn max_download_bytes(config: &LibrarySource) -> u64 {
    config.options.max_download_mb.unwrap_or(DEFAULT_MAX_DOWNLOAD_MB).saturating_mul(1024 * 1024)
}

/// Resolve `href` against the page it was found on. `None` for anything
/// that is not http(s) (javascript:, mailto:, ...).
pub(crate) fn join_url(page_url: &str, href: &str) -> Option<String> {
    let href = crate::text::decode_entities(href.trim());
    let joined = url::Url::parse(page_url).ok()?.join(&href).ok()?;
    matches!(joined.scheme(), "http" | "https").then(|| joined.to_string())
}

pub(crate) fn encode_query(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

/// `name` without its music extension, for display.
pub(crate) fn title_from_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    match base.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && crate::TrackFormat::from_extension(ext).is_some() => {
            stem.replace('_', " ").trim().to_string()
        }
        _ => base.to_string(),
    }
}

/// The cache key under which a track's download (or the archive containing
/// it) is stored. It depends on ids only, so tokenised URLs do not matter.
pub fn download_key(track: &Track) -> String {
    let root = match &track.archive_member {
        Some(member) => track.id.strip_suffix(&format!("/{member}")).unwrap_or(&track.id),
        None => &track.id,
    };
    format!("{}|{}", track.source_id, root)
}

/// Download the archive behind `track` (an archive entry or one of its
/// members) into the file cache, or return the cached copy. `url` is the
/// address to request now (see [`Source::resolve_download_url`]).
pub fn cached_archive(
    files: &FileCache,
    fetcher: &dyn Fetcher,
    track: &Track,
    url: &str,
    max_bytes: u64,
    progress: &dyn Fn(u64, Option<u64>),
) -> Result<PathBuf> {
    files.fetch(fetcher, &download_key(track), url, ARCHIVE_CACHE_NAME, max_bytes, progress)
}

/// Forget a cached archive that turned out to be unreadable.
pub fn discard_cached_archive(files: &FileCache, track: &Track) {
    files.remove(&download_key(track), ARCHIVE_CACHE_NAME);
}

/// Archives are cached under one fixed name so an entry and its members
/// always resolve to the same file; the type is sniffed from the content.
const ARCHIVE_CACHE_NAME: &str = "archive";

/// Turn the playable members of a downloaded archive into tracks that point
/// back at `archive` (`id = "<archive id>/<member>"`).
pub fn member_tracks(archive: &Track, archive_path: &Path) -> Result<Vec<Track>> {
    let name_hint = if ArchiveKind::from_name(&archive.file_name).is_some() {
        archive.file_name.clone()
    } else {
        crate::text::url_file_name(&archive.download_url)
    };
    let kind = ArchiveKind::detect(archive_path, &name_hint).ok_or_else(|| LibraryError::Archive {
        archive: archive.file_name.clone(),
        message: "not a .lha or .zip archive".into(),
    })?;
    let members = archive::list_tracks(archive_path, kind)?;
    Ok(members
        .into_iter()
        .filter_map(|member| {
            let format = member.format()?;
            let file_name = member.name.rsplit('/').next().unwrap_or(&member.name).to_string();
            Some(Track {
                id: format!("{}/{}", archive.id, member.name),
                source_id: archive.source_id.clone(),
                title: title_from_file_name(&file_name),
                collection: if archive.collection.is_empty() {
                    archive.title.clone()
                } else {
                    archive.collection.clone()
                },
                author: archive.author.clone(),
                format,
                file_name,
                download_url: archive.download_url.clone(),
                size: Some(member.size),
                archive_member: Some(member.name),
                is_archive: false,
                local_path: None,
            })
        })
        .collect())
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    pub fn fixture(name: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join(name);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    /// A context over a mock fetcher and a throwaway file cache.
    pub struct Harness {
        pub dir: tempfile::TempDir,
        pub files: FileCache,
        pub log: std::sync::Mutex<Vec<String>>,
    }

    impl Harness {
        pub fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let files = FileCache::new(dir.path().join("files"), 1 << 30).unwrap();
            Harness { dir, files, log: Default::default() }
        }

        pub fn run<T>(&self, fetcher: &dyn Fetcher, f: impl FnOnce(&SourceContext<'_>) -> T) -> T {
            let progress = |p: Progress| self.log.lock().unwrap().push(p.message);
            f(&SourceContext { fetcher, files: &self.files, progress: &progress })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_joining() {
        let page = "https://vgmusic.com/music/computer/commodore/commodore/";
        assert_eq!(
            join_url(page, "4th_%26_Inches.mid").unwrap(),
            "https://vgmusic.com/music/computer/commodore/commodore/4th_%26_Inches.mid"
        );
        assert_eq!(join_url(page, "/file/x.html").unwrap(), "https://vgmusic.com/file/x.html");
        assert_eq!(
            join_url(page, "//aminet.net/a?b=1&amp;c=2").unwrap(),
            "https://aminet.net/a?b=1&c=2"
        );
        assert_eq!(join_url(page, "javascript:popUp('x')"), None);
        assert_eq!(join_url(page, "mailto:someone@example.org"), None);
    }

    #[test]
    fn download_keys_ignore_urls_and_group_archive_members() {
        let mut album = Track::remote("mir", "mid:14006", "Game", "g.zip", "http://x/dl?token=1");
        album.is_archive = true;
        let mut member =
            Track::remote("mir", "mid:14006/sub/a.mid", "a", "a.mid", "http://x/dl?token=2");
        member.archive_member = Some("sub/a.mid".into());
        assert_eq!(download_key(&album), "mir|mid:14006");
        assert_eq!(download_key(&member), "mir|mid:14006");
        assert_eq!(download_key(&Track::remote("ma", "42", "t", "t.xm", "http://y")), "ma|42");
    }

    #[test]
    fn titles() {
        assert_eq!(title_from_file_name("sub/C64-Turrican_1.mid"), "C64-Turrican 1");
        assert_eq!(title_from_file_name("mod.hymn to yezz"), "mod.hymn to yezz");
        assert_eq!(title_from_file_name("readme.txt"), "readme.txt");
    }
}
