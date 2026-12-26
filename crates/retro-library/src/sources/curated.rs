//! `curated_collection`: a hand-picked collection described on a web page.
//!
//! The default is Tiny Music on retrospekt.com.au. Real structure (2026):
//! the site is http-only WordPress; the collection is a blog post
//! (`/2020/05/tiny-music-a-massive-curated-collection-of-music-in-mod-xm-s3m-other-formats/`)
//! whose only download is "available for download HERE", a Dropbox shared
//! *folder*. Asking Dropbox for `?dl=1` yields one ~750 MB zip that wraps
//! `tiny music (<date>).rar` (about 1,000 modules under `mods/...`) plus a
//! Windows player. There are no per-file links to index.
//!
//! So this provider works in layers:
//! 1. Anything already in the collection's import folder is indexed as
//!    local tracks.
//! 2. Direct links to music files or `.zip`/`.lha` archives on the page are
//!    indexed as remote tracks/archives (for collections published that way).
//! 3. If the page only offers a bundle, `browse` fails with
//!    [`LibraryError::CollectionNotImported`] explaining where the bundle is,
//!    and [`Source::import`] downloads and unpacks it into the import folder
//!    (RAR needs `bsdtar`/`tar`, `unrar`, `7z` or `unar` on the PATH; macOS
//!    and Windows ship a capable `tar`).

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use regex::Regex;

use crate::archive::{self, ArchiveKind, MAX_MEMBER_BYTES};
use crate::config::{expand_tilde, LibrarySource};
use crate::error::{io_err, LibraryError, Result};
use crate::sources::local::scan_folder;
use crate::sources::{join_url, max_download_bytes, title_from_file_name, Source, SourceContext};
use crate::text::{clean_html, sanitize_file_name, sanitize_relative_path, url_file_name};
use crate::track::{Track, TrackFormat};

/// What a collection page links to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollectionLinks {
    /// Direct links to playable files.
    pub tracks: Vec<Track>,
    /// Direct links to `.zip` / `.lha` archives (expandable entries).
    pub archives: Vec<Track>,
    /// Shared-folder links (Dropbox, Google Drive, ...) that hold the
    /// collection as one bundle.
    pub bundles: Vec<String>,
}

impl CollectionLinks {
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty() && self.archives.is_empty() && self.bundles.is_empty()
    }
}

const BUNDLE_HOSTS: &[&str] =
    &["dropbox.com", "drive.google.com", "mega.nz", "mediafire.com", "onedrive.live.com", "1drv.ms"];

fn anchor() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?is)<a\s[^>]*?href\s*=\s*["']([^"']+)["'][^>]*>(.*?)</a>"#).unwrap()
    })
}

/// Find the collection's own page among the links of `html`: the first
/// same-site link whose URL contains `hint`.
pub fn find_collection_page(html: &str, page_url: &str, hint: &str) -> Option<String> {
    let hint = hint.to_lowercase();
    let site = url::Url::parse(page_url).ok()?;
    let site_host = site.host_str()?.trim_start_matches("www.").to_string();
    anchor().captures_iter(html).find_map(|m| {
        let url = join_url(page_url, &m[1])?;
        let parsed = url::Url::parse(&url).ok()?;
        let host = parsed.host_str()?.trim_start_matches("www.");
        (host == site_host && parsed.path().to_lowercase().contains(&hint)).then_some(url)
    })
}

/// Classify every link on a collection page.
pub fn parse_collection_page(html: &str, page_url: &str, source_id: &str) -> CollectionLinks {
    let mut links = CollectionLinks::default();
    let mut seen = HashSet::new();
    for m in anchor().captures_iter(html) {
        let Some(url) = join_url(page_url, &m[1]) else { continue };
        let Ok(parsed) = url::Url::parse(&url) else { continue };
        let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
        if BUNDLE_HOSTS.iter().any(|b| host == *b || host.ends_with(&format!(".{b}"))) {
            let clean = strip_tracking(&parsed);
            if seen.insert(clean.clone()) {
                links.bundles.push(clean);
            }
            continue;
        }
        let file_name = url_file_name(&url);
        let text = clean_html(&m[2]);
        if let Some(format) = TrackFormat::from_file_name(&file_name) {
            // Plain web pages are not music even if a slug ends in ".it".
            if parsed.path().ends_with('/') || !seen.insert(url.clone()) {
                continue;
            }
            let mut track = Track::remote(source_id, url.clone(), "", file_name.clone(), url);
            track.format = format;
            track.title = if text.is_empty() || text.eq_ignore_ascii_case("here") {
                title_from_file_name(&file_name)
            } else {
                text
            };
            links.tracks.push(track);
        } else if ArchiveKind::from_name(&file_name).is_some() && seen.insert(url.clone()) {
            let mut entry = Track::remote(source_id, url.clone(), "", file_name.clone(), url);
            entry.is_archive = true;
            entry.format = TrackFormat::Mod;
            entry.title = if text.is_empty() || text.eq_ignore_ascii_case("here") {
                file_name.clone()
            } else {
                text
            };
            entry.collection =
                file_name.rsplit_once('.').map_or(file_name.clone(), |(s, _)| s.to_string());
            links.archives.push(entry);
        }
    }
    links
}

/// Drop click-tracking parameters (`fbclid`, `utm_*`) from a shared link.
fn strip_tracking(url: &url::Url) -> String {
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(k, _)| k != "fbclid" && !k.starts_with("utm_"))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let mut clean = url.clone();
    clean.set_fragment(None);
    if kept.is_empty() {
        clean.set_query(None);
    } else {
        clean.query_pairs_mut().clear().extend_pairs(kept);
    }
    clean.to_string()
}

/// The URL that downloads a shared bundle directly, where we know how to
/// ask for one (Dropbox: `dl=1`).
pub fn direct_bundle_url(bundle: &str) -> Option<String> {
    let mut url = url::Url::parse(bundle).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    if host == "dropbox.com" || host.ends_with(".dropbox.com") {
        let kept: Vec<(String, String)> = url
            .query_pairs()
            .filter(|(k, _)| k != "dl")
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        url.query_pairs_mut().clear().extend_pairs(kept).append_pair("dl", "1");
        return Some(url.to_string());
    }
    None
}

pub struct CuratedSource {
    config: LibrarySource,
}

impl CuratedSource {
    pub fn new(config: &LibrarySource) -> Self {
        CuratedSource { config: config.clone() }
    }

    pub fn import_dir(&self) -> Option<PathBuf> {
        self.config
            .options
            .import_path
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(expand_tilde)
    }

    /// Fetch the reference page, follow it to the collection's page if a
    /// hint is configured, and classify the links there.
    fn remote_links(&self, ctx: &SourceContext<'_>) -> Result<CollectionLinks> {
        let start = format!("{}/", self.config.base());
        ctx.report(format!("Reading {start}"));
        let html = ctx.fetcher.get_text(&start)?;
        let mut links = parse_collection_page(&html, &start, &self.config.id);
        let hint = self.config.options.collection_hint.as_deref().map(str::trim).unwrap_or("");
        if !hint.is_empty() {
            match find_collection_page(&html, &start, hint) {
                Some(page) => {
                    ctx.report(format!("Reading {page}"));
                    let html = ctx.fetcher.get_text(&page)?;
                    links = parse_collection_page(&html, &page, &self.config.id);
                }
                // The start page may already be the collection page.
                None if links.is_empty() => {
                    return Err(LibraryError::Parse {
                        source_id: self.config.id.clone(),
                        message: format!(
                            "could not find a page matching '{hint}' on {start} \
                             (has the site changed?)"
                        ),
                    });
                }
                None => {}
            }
        }
        Ok(links)
    }

    fn local_tracks(&self) -> Vec<Track> {
        match self.import_dir() {
            Some(dir) if dir.is_dir() => scan_folder(&self.config.id, &dir),
            _ => Vec::new(),
        }
    }
}

impl Source for CuratedSource {
    fn browse(&self, ctx: &SourceContext<'_>) -> Result<Vec<Track>> {
        let mut tracks = self.local_tracks();
        let remote = self.remote_links(ctx);
        match remote {
            Ok(links) => {
                let bundle = links.bundles.first().cloned();
                tracks.extend(links.tracks);
                tracks.extend(links.archives);
                if tracks.is_empty() {
                    let dir = self
                        .import_dir()
                        .map(|d| d.display().to_string())
                        .unwrap_or_else(|| "its import folder".into());
                    return Err(match bundle {
                        Some(url) => LibraryError::CollectionNotImported {
                            source_id: self.config.id.clone(),
                            message: format!(
                                "{} is published as a single download bundle ({url}), not as \
                                 individual files. Import it to download and unpack it into {dir}, \
                                 or extract it there yourself; its tracks are indexed from that folder.",
                                self.config.name
                            ),
                        },
                        None => LibraryError::Parse {
                            source_id: self.config.id.clone(),
                            message: "the collection page links to no music files or archives \
                                      (has the site changed?)"
                                .into(),
                        },
                    });
                }
                Ok(tracks)
            }
            // Offline, but the collection was imported earlier: that is enough.
            Err(e) if !tracks.is_empty() => {
                ctx.report(format!("{} (showing imported files only)", e));
                Ok(tracks)
            }
            Err(e) => Err(e),
        }
    }

    fn import(&self, ctx: &SourceContext<'_>) -> Result<PathBuf> {
        let dir = self.import_dir().ok_or_else(|| {
            LibraryError::Unsupported(format!(
                "library '{}' has no import folder (options.import_path)",
                self.config.id
            ))
        })?;
        let links = self.remote_links(ctx)?;
        let bundle = links.bundles.first().ok_or_else(|| {
            LibraryError::Unsupported(format!(
                "{} does not link to a downloadable bundle",
                self.config.name
            ))
        })?;
        let url = direct_bundle_url(bundle).ok_or_else(|| {
            LibraryError::Unsupported(format!(
                "the bundle at {bundle} cannot be downloaded automatically; download it in a \
                 browser and extract it into {}",
                dir.display()
            ))
        })?;
        fs::create_dir_all(&dir).map_err(io_err(&dir))?;
        let download = dir.join(".bundle.download");
        let label = format!("Downloading {}", self.config.name);
        ctx.report(label.clone());
        ctx.fetcher.download(
            &url,
            &download,
            max_download_bytes(&self.config),
            &ctx.download_progress(&label),
        )?;
        ctx.report("Unpacking");
        let result = unpack_bundle(&download, &dir, ctx);
        let _ = fs::remove_file(&download);
        let stats = result?;
        if scan_folder(&self.config.id, &dir).is_empty() {
            return Err(if stats.unextracted.is_empty() {
                LibraryError::Archive {
                    archive: self.config.name.clone(),
                    message: "the bundle contained no playable files".into(),
                }
            } else {
                LibraryError::Unsupported(format!(
                    "the bundle was downloaded to {} but its inner archive ({}) needs an \
                     extractor: install bsdtar, unrar, 7z or unar, or extract it there manually, \
                     then refresh this library",
                    dir.display(),
                    stats.unextracted.join(", ")
                ))
            });
        }
        Ok(dir)
    }
}

#[derive(Debug, Default)]
struct UnpackStats {
    /// Inner archives no available tool could open; left in the import folder.
    unextracted: Vec<String>,
}

const NESTED_ARCHIVE_EXTENSIONS: &[&str] = &["rar", "7z", "zip", "lha", "lzh"];

fn extension_of(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

/// Unpack a downloaded bundle (a zip) into `dir`: music files are written
/// under sanitized relative paths, nested archives are unpacked in turn,
/// everything else (players, readmes) is ignored.
fn unpack_bundle(bundle: &Path, dir: &Path, ctx: &SourceContext<'_>) -> Result<UnpackStats> {
    let mut stats = UnpackStats::default();
    if ArchiveKind::sniff(bundle) != Some(ArchiveKind::Zip) {
        return Err(LibraryError::Archive {
            archive: "bundle".into(),
            message: "the download is not a zip archive (the share link may have expired)".into(),
        });
    }
    for member in archive::list_members(bundle, ArchiveKind::Zip)? {
        let ext = extension_of(&member.name);
        if member.format().is_some() {
            let dest = dir.join(sanitize_relative_path(&member.name));
            archive::extract_member(bundle, ArchiveKind::Zip, &member.name, &dest, MAX_MEMBER_BYTES)?;
        } else if NESTED_ARCHIVE_EXTENSIONS.contains(&ext.as_str()) {
            // Only archives that plausibly hold the music; skip bundled software.
            let base = sanitize_file_name(&member.name);
            if base.to_lowercase().contains("software") {
                continue;
            }
            let nested = dir.join(&base);
            ctx.report(format!("Unpacking {base}"));
            archive::extract_member(bundle, ArchiveKind::Zip, &member.name, &nested, u64::MAX)?;
            if unpack_nested(&nested, dir)? {
                let _ = fs::remove_file(&nested);
            } else {
                stats.unextracted.push(base);
            }
        }
    }
    Ok(stats)
}

/// Unpack a nested archive into `dir`, keeping only music files. Returns
/// `false` if nothing on this machine can read the archive.
fn unpack_nested(nested: &Path, dir: &Path) -> Result<bool> {
    if let Some(kind) = ArchiveKind::sniff(nested) {
        for member in archive::list_tracks(nested, kind)? {
            let dest = dir.join(sanitize_relative_path(&member.name));
            archive::extract_member(nested, kind, &member.name, &dest, MAX_MEMBER_BYTES)?;
        }
        return Ok(true);
    }
    // RAR / 7z: hand the file to an external extractor, into a scratch
    // directory, then move only regular music files out of it.
    let scratch = dir.join(".unpack-tmp");
    let _ = fs::remove_dir_all(&scratch);
    fs::create_dir_all(&scratch).map_err(io_err(&scratch))?;
    let extracted = run_external_extractor(nested, &scratch);
    if extracted {
        adopt_music_files(&scratch, dir);
    }
    let _ = fs::remove_dir_all(&scratch);
    Ok(extracted)
}

fn run_external_extractor(archive: &Path, into: &Path) -> bool {
    let a = archive.as_os_str();
    let d = into.as_os_str();
    let mut out_flag = std::ffi::OsString::from("-o");
    out_flag.push(d);
    let attempts: Vec<(&str, Vec<&std::ffi::OsStr>)> = vec![
        ("bsdtar", vec!["-xf".as_ref(), a, "-C".as_ref(), d]),
        ("tar", vec!["-xf".as_ref(), a, "-C".as_ref(), d]),
        ("unrar", vec!["x".as_ref(), "-o+".as_ref(), "-y".as_ref(), a, d]),
        ("7z", vec!["x".as_ref(), "-y".as_ref(), out_flag.as_os_str(), a]),
        ("7zz", vec!["x".as_ref(), "-y".as_ref(), out_flag.as_os_str(), a]),
        ("unar", vec!["-f".as_ref(), "-o".as_ref(), d, a]),
    ];
    attempts.iter().any(|(tool, args)| {
        Command::new(tool)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    })
}

/// Move playable regular files from `scratch` into `dir`, preserving their
/// relative layout. Symlinks and everything else are left to be deleted.
fn adopt_music_files(scratch: &Path, dir: &Path) {
    let mut stack = vec![scratch.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = fs::read_dir(&current) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else { continue };
            if file_type.is_dir() {
                stack.push(path);
            } else if file_type.is_file() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if TrackFormat::from_file_name(&name).is_none() {
                    continue;
                }
                let relative = path.strip_prefix(scratch).unwrap_or(&path);
                let dest = dir.join(sanitize_relative_path(&relative.to_string_lossy()));
                if let Some(parent) = dest.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                if fs::rename(&path, &dest).is_err() {
                    let _ = fs::copy(&path, &dest);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::testing::build_zip;
    use crate::config::Config;
    use crate::fetch::MockFetcher;
    use crate::sources::testing::{fixture, Harness};

    const HOME: &str = "http://retrospekt.com.au/";
    const POST: &str = "http://www.retrospekt.com.au/2020/05/tiny-music-a-massive-curated-collection-of-music-in-mod-xm-s3m-other-formats/";
    const BUNDLE: &str = "https://www.dropbox.com/sh/yyxyrkin9uj76ie/AABYa381WWs8KXwsIIYo4_q7a?dl=0";
    const BUNDLE_DIRECT: &str =
        "https://www.dropbox.com/sh/yyxyrkin9uj76ie/AABYa381WWs8KXwsIIYo4_q7a?dl=1";

    fn source_in(dir: &Path) -> CuratedSource {
        let mut config = Config::default();
        config.libraries[4].options.import_path =
            Some(dir.join("Tiny Music").to_string_lossy().into_owned());
        CuratedSource::new(config.source("tiny-music").unwrap())
    }

    fn site() -> MockFetcher {
        MockFetcher::new()
            .with(HOME, fixture("retrospekt_home.html"))
            .with(POST, fixture("retrospekt_tiny_music.html"))
    }

    #[test]
    fn finds_the_post_and_its_bundle_on_the_real_pages() {
        let home = fixture("retrospekt_home.html");
        assert_eq!(find_collection_page(&home, HOME, "tiny-music").as_deref(), Some(POST));
        assert_eq!(find_collection_page(&home, HOME, "no-such-post"), None);

        let links = parse_collection_page(&fixture("retrospekt_tiny_music.html"), POST, "tiny-music");
        assert_eq!(links.bundles, [BUNDLE], "tracking parameters are stripped");
        assert!(links.tracks.is_empty() && links.archives.is_empty());
        assert_eq!(direct_bundle_url(BUNDLE).as_deref(), Some(BUNDLE_DIRECT));
        assert_eq!(direct_bundle_url("https://mega.nz/folder/abc"), None);
    }

    #[test]
    fn classifies_direct_files_and_archives() {
        let html = r#"<p><a href="/files/Purple%20Motion%20-%20Satellite%20One.s3m">HERE</a>
            <a href="tunes/pack1.zip">Pack <b>one</b></a> <a href="tunes/pack1.zip">again</a>
            <a href="/2020/05/some-post.it/">a post, not a module</a>
            <a href="https://www.dropbox.com/s/abc/x.zip?dl=0&utm_source=fb">mirror</a>
            <a href="mailto:x@example.org">mail</a></p>"#;
        let links = parse_collection_page(html, "http://example.org/music/", "c");
        assert_eq!(links.tracks.len(), 1);
        assert_eq!(links.tracks[0].title, "Purple Motion - Satellite One");
        assert_eq!(links.tracks[0].format, TrackFormat::S3m);
        assert_eq!(links.tracks[0].file_name, "Purple Motion - Satellite One.s3m");
        assert_eq!(links.archives.len(), 1);
        assert_eq!(links.archives[0].download_url, "http://example.org/music/tunes/pack1.zip");
        assert_eq!(links.archives[0].title, "Pack one");
        assert!(links.archives[0].is_archive);
        assert_eq!(links.bundles, ["https://www.dropbox.com/s/abc/x.zip?dl=0"]);
    }

    #[test]
    fn browse_explains_that_the_collection_must_be_imported() {
        let harness = Harness::new();
        let source = source_in(harness.dir.path());
        let mock = site();
        let err = harness.run(&mock, |ctx| source.browse(ctx)).unwrap_err();
        match &err {
            LibraryError::CollectionNotImported { source_id, message } => {
                assert_eq!(source_id, "tiny-music");
                assert!(message.contains(BUNDLE), "{message}");
                assert!(message.contains("Tiny Music"), "{message}");
            }
            other => panic!("unexpected: {other}"),
        }
        assert_eq!(mock.requests(), [HOME, POST]);
    }

    #[test]
    fn site_unreachable_or_changed_degrades_to_errors() {
        let harness = Harness::new();
        let source = source_in(harness.dir.path());
        let dead = MockFetcher::new();
        dead.set_offline(true);
        let err = harness.run(&dead, |ctx| source.browse(ctx)).unwrap_err();
        assert!(matches!(err, LibraryError::Network { .. }), "{err}");

        let changed = MockFetcher::new().with(HOME, "<html><a href='/about/'>About</a></html>");
        let err = harness.run(&changed, |ctx| source.browse(ctx)).unwrap_err();
        assert!(matches!(err, LibraryError::Parse { .. }), "{err}");
        assert!(matches!(
            harness.run(&changed, |ctx| source.import(ctx)),
            Err(LibraryError::Parse { .. })
        ));
    }

    #[test]
    fn import_unpacks_the_bundle_and_browse_then_lists_it_even_offline() {
        let harness = Harness::new();
        let source = source_in(harness.dir.path());
        let inner = build_zip(&[
            ("mods/artists/aceman/AceMan - Moonflower.mod", b"M.K.".as_slice()),
            ("mods/../../../escape.xm", b"x".as_slice()),
            ("mods/cover.jpg", b"jpeg".as_slice()),
        ]);
        let bundle = build_zip(&[
            ("instructions for PC.txt", b"text".as_slice()),
            ("tiny music (20261203).zip", inner.as_slice()),
            ("tiny software (20261203).zip", b"not even a zip".as_slice()),
            ("loose/Bonus Track.it", b"IMPM".as_slice()),
        ]);
        let mock = site().with(BUNDLE_DIRECT, bundle);
        let dir = harness.run(&mock, |ctx| source.import(ctx)).unwrap();
        assert_eq!(dir, harness.dir.path().join("Tiny Music"));
        assert!(dir.join("mods/artists/aceman/AceMan - Moonflower.mod").is_file());
        assert!(dir.join("loose/Bonus Track.it").is_file());
        assert!(dir.join("mods/escape.xm").is_file(), "traversal is flattened into the folder");
        assert!(!harness.dir.path().join("escape.xm").exists());
        assert!(!dir.join("mods/cover.jpg").exists());
        assert!(!dir.join(".bundle.download").exists());
        assert!(!dir.join("tiny music (20261203).zip").exists(), "inner archive is cleaned up");

        mock.set_offline(true);
        let tracks = harness.run(&mock, |ctx| source.browse(ctx)).unwrap();
        let ids: Vec<&str> = tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(
            ids,
            ["loose/Bonus Track.it", "mods/artists/aceman/AceMan - Moonflower.mod", "mods/escape.xm"]
        );
        assert!(tracks.iter().all(|t| t.is_local() && t.source_id == "tiny-music"));
        assert_eq!(tracks[1].collection, "mods/artists/aceman");
    }

    #[test]
    fn import_rejects_a_bundle_that_is_not_a_zip() {
        let harness = Harness::new();
        let source = source_in(harness.dir.path());
        let mock = site().with(BUNDLE_DIRECT, "<html>This link has expired</html>");
        let err = harness.run(&mock, |ctx| source.import(ctx)).unwrap_err();
        assert!(matches!(err, LibraryError::Archive { .. }), "{err}");
        assert!(!harness.dir.path().join("Tiny Music").join(".bundle.download").exists());
    }

    #[test]
    fn inner_archive_nothing_can_open_is_reported_with_instructions() {
        let harness = Harness::new();
        let source = source_in(harness.dir.path());
        let bundle = build_zip(&[("tiny music (20261203).rar", b"definitely not a rar".as_slice())]);
        let mock = site().with(BUNDLE_DIRECT, bundle);
        let err = harness.run(&mock, |ctx| source.import(ctx)).unwrap_err();
        match err {
            LibraryError::Unsupported(message) => {
                assert!(message.contains("tiny music (20261203).rar"), "{message}");
                assert!(message.contains("unrar"), "{message}");
            }
            other => panic!("unexpected: {other}"),
        }
        assert!(harness.dir.path().join("Tiny Music").join("tiny music (20261203).rar").is_file());
    }
}
