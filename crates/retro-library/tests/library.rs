//! End-to-end tests of the `Library` facade against a mock network.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use retro_library::sources::mirsoft::{MirsoftSource, Section};
use retro_library::sources::modarchive::ModArchiveSource;
use retro_library::{
    Config, FormatFilter, Library, LibraryError, MockFetcher, Progress, Track, TrackFormat,
};

const VGM_PAGE: &str = "https://vgmusic.com/music/computer/commodore/commodore/";
const AMINET_PACKAGE: &str = "https://aminet.net/mods/misc/C64_MID.lha";

fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join(name);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn quiet(_: Progress) {}

/// The default config, with every path moved into `root`.
fn test_config(root: &Path) -> Config {
    let mut config = Config::default();
    let music = root.join("Music").join("RetroTracks");
    config.settings.local_library_path = music.to_string_lossy().into_owned();
    config.libraries[4].options.import_path =
        Some(music.join("Tiny Music").to_string_lossy().into_owned());
    config.libraries[5].path = Some(music.to_string_lossy().into_owned());
    config
}

struct Env {
    dir: tempfile::TempDir,
    mock: Arc<MockFetcher>,
    library: Library,
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mock = Arc::new(MockFetcher::new());
        let library = Self::open(dir.path(), &mock, test_config(dir.path()));
        Env { dir, mock, library }
    }

    fn open(root: &Path, mock: &Arc<MockFetcher>, config: Config) -> Library {
        Library::open_with(config, mock.clone(), root.join("cache"), root.join("data")).unwrap()
    }

    fn music(&self) -> PathBuf {
        self.dir.path().join("Music").join("RetroTracks")
    }
}

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in files {
        writer.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// LHA with level-0 headers and stored members.
fn lha_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    fn crc16(data: &[u8]) -> u16 {
        let mut crc = 0u16;
        for &byte in data {
            crc ^= byte as u16;
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xA001 } else { crc >> 1 };
            }
        }
        crc
    }
    let mut out = Vec::new();
    for (name, data) in files {
        let mut header = b"-lh0-".to_vec();
        header.extend_from_slice(&(data.len() as u32).to_le_bytes());
        header.extend_from_slice(&(data.len() as u32).to_le_bytes());
        header.extend_from_slice(&0x2B2F_6000u32.to_le_bytes());
        header.extend_from_slice(&[0x20, 0, name.len() as u8]);
        header.extend_from_slice(name.as_bytes());
        header.extend_from_slice(&crc16(data).to_le_bytes());
        out.push(header.len() as u8);
        out.push(header.iter().fold(0u8, |a, b| a.wrapping_add(*b)));
        out.extend_from_slice(&header);
        out.extend_from_slice(data);
    }
    out.push(0);
    out
}

#[test]
fn the_six_default_sources_are_listed() {
    let env = Env::new();
    let sources = env.library.sources().unwrap();
    let ids: Vec<&str> = sources.iter().map(|s| s.source.id.as_str()).collect();
    assert_eq!(
        ids,
        ["vgmusic-c64", "mirsoft-c64", "aminet-c64-midi", "modarchive", "tiny-music", "local"]
    );
    assert!(sources.iter().all(|s| s.state.track_count == 0 && s.state.fetched_at.is_none()));
    assert!(env.music().is_dir(), "local library folder is auto-created");
    assert!(env.library.has_remote_search("modarchive"));
    assert!(!env.library.has_remote_search("vgmusic-c64"));
    assert!(!env.library.has_remote_search("nope"));
}

#[test]
fn refresh_caches_and_falls_back_to_the_cache_when_offline() {
    let env = Env::new();
    env.mock.insert(VGM_PAGE, fixture("vgmusic_c64.html"));

    let fresh = env.library.refresh("vgmusic-c64", &quiet).unwrap();
    assert!(!fresh.stale && fresh.error.is_none());
    assert!(fresh.tracks.len() >= 8);
    assert!(fresh.fetched_at.is_some());

    env.mock.set_offline(true);
    let stale = env.library.refresh("vgmusic-c64", &quiet).unwrap();
    assert!(stale.stale);
    assert!(stale.error.as_deref().unwrap().contains("vgmusic.com"), "{:?}", stale.error);
    assert_eq!(stale.tracks, fresh.tracks);
    assert_eq!(stale.fetched_at, fresh.fetched_at);
    let status = env.library.sources().unwrap();
    assert!(status[0].state.last_error.is_some());
    assert_eq!(status[0].state.track_count as usize, fresh.tracks.len());

    // The cache survives a restart, still offline.
    let reopened = Env::open(env.dir.path(), &env.mock, test_config(env.dir.path()));
    assert_eq!(reopened.tracks("vgmusic-c64").unwrap(), fresh.tracks);
    let hits = reopened.search("main theme", FormatFilter::Mid).unwrap();
    assert!(hits.iter().any(|t| t.collection == "1942"));

    // Offline with nothing cached is a real error, and an unknown id says so.
    let err = env.library.refresh("modarchive", &quiet).unwrap_err();
    assert!(matches!(err, LibraryError::Network { .. }), "{err}");
    assert!(matches!(env.library.refresh("nope", &quiet), Err(LibraryError::UnknownSource(_))));

    // Back online, the error is cleared.
    env.mock.set_offline(false);
    assert!(!env.library.refresh("vgmusic-c64", &quiet).unwrap().stale);
    assert!(env.library.sources().unwrap()[0].state.last_error.is_none());
}

#[test]
fn a_changed_site_layout_keeps_the_previous_catalog() {
    let env = Env::new();
    env.mock.insert(VGM_PAGE, fixture("vgmusic_c64.html"));
    let before = env.library.refresh("vgmusic-c64", &quiet).unwrap();
    env.mock.insert(VGM_PAGE, "<html><body>Brand new single-page app</body></html>");
    let after = env.library.refresh("vgmusic-c64", &quiet).unwrap();
    assert!(after.stale);
    assert!(after.error.unwrap().contains("layout"));
    assert_eq!(after.tracks, before.tracks);
}

#[test]
fn search_spans_sources_and_honours_filters_and_disabled_sources() {
    let env = Env::new();
    let config = env.library.config();
    let modarchive = ModArchiveSource::new(config.source("modarchive").unwrap());
    env.mock.insert(VGM_PAGE, fixture("vgmusic_c64.html"));
    env.mock.insert(&modarchive.search_url("c64", 1), fixture("modarchive_search.html"));
    fs::create_dir_all(env.music().join("Mine")).unwrap();
    fs::write(env.music().join("Mine").join("c64 dreams.xm"), b"Extended Module: ").unwrap();
    for id in ["vgmusic-c64", "modarchive", "local"] {
        env.library.refresh(id, &quiet).unwrap();
    }

    let all = env.library.search("", FormatFilter::All).unwrap();
    let mids = env.library.search("", FormatFilter::Mid).unwrap();
    let trackers = env.library.search("", FormatFilter::Tracker).unwrap();
    let local = env.library.search("", FormatFilter::Local).unwrap();
    assert_eq!(all.len(), mids.len() + trackers.len());
    assert!(mids.iter().all(|t| t.source_id == "vgmusic-c64" && t.format == TrackFormat::Mid));
    assert_eq!(trackers.len(), 7);
    assert_eq!(local.len(), 1);
    assert_eq!(local[0].title, "c64 dreams");

    let c64 = env.library.search("C64", FormatFilter::Tracker).unwrap();
    assert_eq!(c64.len(), 7, "six Mod Archive hits plus the local file");
    assert_eq!(
        env.library.search_in(Some("modarchive"), "comic bakery", FormatFilter::All).unwrap().len(),
        1
    );
    assert!(env.library.search("no such tune anywhere", FormatFilter::All).unwrap().is_empty());

    // Disabling a source hides it from global search; removing it drops its cache.
    let mut config = env.library.config();
    config.libraries[3].enabled = false;
    env.library.reload(config.clone()).unwrap();
    assert_eq!(env.library.search("", FormatFilter::Tracker).unwrap().len(), 1);
    assert_eq!(env.library.tracks("modarchive").unwrap().len(), 6, "still cached");
    config.libraries.remove(3);
    env.library.reload(config).unwrap();
    assert!(matches!(env.library.tracks("modarchive"), Err(LibraryError::UnknownSource(_))));
    assert_eq!(env.library.sources().unwrap().len(), 5);

    // A bad config is refused and the active one stays.
    let mut bad = env.library.config();
    bad.settings.cache_limit_mb = 0;
    assert!(matches!(env.library.reload(bad), Err(LibraryError::ConfigInvalid(_))));
    assert_eq!(env.library.config().settings.cache_limit_mb, 1024);
}

#[test]
fn streaming_downloads_once_and_rejects_error_pages() {
    let env = Env::new();
    env.mock.insert(VGM_PAGE, fixture("vgmusic_c64.html"));
    let tracks = env.library.refresh("vgmusic-c64", &quiet).unwrap().tracks;
    let track = tracks.iter().find(|t| t.file_name == "1942.mid").unwrap();
    env.mock.insert(&track.download_url, b"MThd\0\0\0\x06fake".to_vec());

    let seen = std::sync::Mutex::new(Vec::new());
    let path = env.library.fetch_track(track, &|p| seen.lock().unwrap().push(p)).unwrap();
    assert!(path.starts_with(env.dir.path().join("cache")));
    assert!(path.to_string_lossy().ends_with("-1942.mid"));
    assert_eq!(fs::read(&path).unwrap(), b"MThd\0\0\0\x06fake");
    let last = seen.lock().unwrap().last().cloned().unwrap();
    assert_eq!((last.done, last.total), (12, Some(12)));
    assert_eq!(last.fraction(), Some(1.0));
    assert_eq!(env.library.cache_usage(), 12);

    // Second play is served from the cache, even offline.
    env.mock.set_offline(true);
    assert_eq!(env.library.fetch_track(track, &quiet).unwrap(), path);
    env.mock.set_offline(false);

    // A web page in place of the file is refused and not kept.
    let other = tracks.iter().find(|t| t.file_name != "1942.mid").unwrap();
    env.mock.insert(&other.download_url, "<!DOCTYPE html><html>Slow down!</html>");
    let err = env.library.fetch_track(other, &quiet).unwrap_err();
    assert!(matches!(err, LibraryError::Unsupported(_)), "{err}");
    assert_eq!(env.library.cache_usage(), 12);

    assert_eq!(env.library.clear_file_cache(), 12);
    assert_eq!(env.library.cache_usage(), 0);
}

#[test]
fn archive_packages_are_indexed_and_members_extracted() {
    let env = Env::new();
    env.mock.insert(
        AMINET_PACKAGE,
        lha_of(&[("bombjack1.mid", b"MThd bombjack"), ("C64-Turrican1.mid", b"MThd turrican")]),
    );
    let tracks = env.library.refresh("aminet-c64-midi", &quiet).unwrap().tracks;
    assert_eq!(tracks.len(), 2);
    let turrican = tracks.iter().find(|t| t.title == "C64-Turrican1").unwrap();
    assert_eq!(turrican.archive_member.as_deref(), Some("C64-Turrican1.mid"));

    // The package was downloaded while indexing; playing needs no network.
    env.mock.set_offline(true);
    let path = env.library.fetch_track(turrican, &quiet).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"MThd turrican");
    assert!(path.to_string_lossy().ends_with("-C64-Turrican1.mid"));
    assert_eq!(env.mock.requests().iter().filter(|u| *u == AMINET_PACKAGE).count(), 1);
}

#[test]
fn mirsoft_albums_expand_into_tracks_and_stay_expanded() {
    let env = Env::new();
    let config = env.library.config();
    let mirsoft = MirsoftSource::new(config.source("mirsoft-c64").unwrap());
    env.mock.insert(&mirsoft.listing_url(Section::Mids, "", 1), fixture("mirsoft_gamemids.html"));
    env.mock.insert(&mirsoft.listing_url(Section::Mods, "", 1), fixture("mirsoft_gamemods.html"));
    let albums = env.library.refresh("mirsoft-c64", &quiet).unwrap().tracks;
    assert_eq!(albums.len(), 10);
    assert!(albums.iter().all(|t| t.is_archive));
    let album = albums.iter().find(|t| t.id == "mid:1262").unwrap();

    // The download token is rebuilt with the current time, so answer any
    // token for this entry by registering the URL the library will ask for.
    let zip = zip_of(&[
        ("11th/intro.mid", b"MThd intro"),
        ("11th/readme.txt", b"hi"),
        ("11th/end.mid", b"MThd end"),
    ]);
    let expected_prefix = "https://mirsoft.info/wogm_download.php?data=";
    for skew in 0..5 {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let token = retro_library::sources::mirsoft::download_token("1262", now + skew);
        env.mock.insert(&format!("{expected_prefix}{token}"), zip.clone());
    }

    let members = env.library.expand(album, &quiet).unwrap();
    assert_eq!(members.len(), 2);
    assert_eq!(members[0].id, "mid:1262/11th/intro.mid");
    assert_eq!(members[0].collection, "11th Hour, The");
    assert_eq!(members[0].author, "George Alistair Sanger");
    assert!(members.iter().all(|m| m.format == TrackFormat::Mid && !m.is_archive));

    env.mock.set_offline(true);
    let path = env.library.fetch_track(&members[1], &quiet).unwrap();
    assert_eq!(fs::read(path).unwrap(), b"MThd end");
    env.mock.set_offline(false);

    // The album row is gone, its tracks are searchable, and a refresh keeps them.
    let cached = env.library.tracks("mirsoft-c64").unwrap();
    assert_eq!(cached.len(), 11);
    assert!(!cached.iter().any(|t| t.id == "mid:1262"));
    assert_eq!(env.library.search("intro 11th hour", FormatFilter::Mid).unwrap().len(), 1);
    let again = env.library.refresh("mirsoft-c64", &quiet).unwrap().tracks;
    assert_eq!(again.len(), 11);

    // Playing an unexpanded album plays its first track.
    let other = albums.iter().find(|t| t.id == "mod:14070").unwrap();
    let modzip = zip_of(&[("round.mod", b"M.K. round")]);
    for skew in 0..5 {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let token = retro_library::sources::mirsoft::download_token("14070", now + skew);
        env.mock.insert(&format!("{expected_prefix}{token}"), modzip.clone());
    }
    let first = env.library.fetch_track(other, &quiet).unwrap();
    assert_eq!(fs::read(first).unwrap(), b"M.K. round");

    // An archive that is really an error page is reported and not cached.
    let broken = albums.iter().find(|t| t.id == "mid:1263").unwrap();
    for skew in 0..5 {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let token = retro_library::sources::mirsoft::download_token("1263", now + skew);
        env.mock.insert(&format!("{expected_prefix}{token}"), "<html>Download limit reached</html>");
    }
    let usage = env.library.cache_usage();
    let err = env.library.expand(broken, &quiet).unwrap_err();
    assert!(matches!(err, LibraryError::Archive { .. }), "{err}");
    assert_eq!(env.library.cache_usage(), usage);
}

#[test]
fn save_to_library_sanitizes_names_and_never_overwrites() {
    let env = Env::new();
    let url = "https://api.modarchive.org/downloads.php?moduleid=1";
    env.mock.insert(url, b"M.K. one".to_vec());
    let mut track = Track::remote("modarchive", "1", "Evil", "..\\..\\evil:tune?.mod", url);
    track.collection = "../../../Outside".into();

    let saved = env.library.save_to_library(&track, &quiet).unwrap();
    assert_eq!(saved, env.music().join("Outside").join("evil_tune_.mod"));
    assert_eq!(fs::read(&saved).unwrap(), b"M.K. one");
    assert!(!env.dir.path().join("Outside").exists());

    // Saving the same bytes again reuses the file.
    assert_eq!(env.library.save_to_library(&track, &quiet).unwrap(), saved);
    assert_eq!(fs::read_dir(env.music().join("Outside")).unwrap().count(), 1);

    // A different file that sanitizes to the same name gets a suffix.
    let url2 = "https://api.modarchive.org/downloads.php?moduleid=2";
    env.mock.insert(url2, b"M.K. two, different".to_vec());
    let mut clash = Track::remote("modarchive", "2", "Evil 2", "evil:tune?.mod", url2);
    clash.collection = "Outside".into();
    let second = env.library.save_to_library(&clash, &quiet).unwrap();
    assert_eq!(second, env.music().join("Outside").join("evil_tune_ (2).mod"));
    assert_eq!(fs::read(&saved).unwrap(), b"M.K. one", "original untouched");

    // No collection: filed under the source's name. Saved files show up as
    // local tracks immediately, and saving a local track is a no-op.
    let url3 = "https://api.modarchive.org/downloads.php?moduleid=3";
    env.mock.insert(url3, b"Extended Module: three".to_vec());
    let plain = Track::remote("modarchive", "3", "Three", "three.xm", url3);
    let third = env.library.save_to_library(&plain, &quiet).unwrap();
    assert_eq!(third, env.music().join("The Mod Archive").join("three.xm"));
    let local = env.library.search("", FormatFilter::Local).unwrap();
    assert_eq!(local.len(), 3);
    let as_local = local.iter().find(|t| t.title == "three").unwrap();
    assert_eq!(as_local.source_id, "local");
    assert_eq!(env.library.save_to_library(as_local, &quiet).unwrap(), third);
    assert_eq!(env.library.fetch_track(as_local, &quiet).unwrap(), third);

    // A local track whose file vanished is a clear error.
    fs::remove_file(&third).unwrap();
    assert!(matches!(env.library.fetch_track(as_local, &quiet), Err(LibraryError::Io { .. })));
}

#[test]
fn curated_collection_reports_then_imports() {
    let env = Env::new();
    let post = "http://www.retrospekt.com.au/2020/05/tiny-music-a-massive-curated-collection-of-music-in-mod-xm-s3m-other-formats/";
    env.mock.insert("http://retrospekt.com.au/", fixture("retrospekt_home.html"));
    env.mock.insert(post, fixture("retrospekt_tiny_music.html"));

    let err = env.library.refresh("tiny-music", &quiet).unwrap_err();
    assert!(matches!(err, LibraryError::CollectionNotImported { .. }), "{err}");
    let status = env.library.sources().unwrap();
    assert!(status[4].state.last_error.as_deref().unwrap().contains("dropbox.com"));

    let inner = zip_of(&[("mods/artists/aceman/AceMan - Moonflower.mod", b"M.K. moon")]);
    env.mock.insert(
        "https://www.dropbox.com/sh/yyxyrkin9uj76ie/AABYa381WWs8KXwsIIYo4_q7a?dl=1",
        zip_of(&[("tiny music (20261203).zip", inner.as_slice())]),
    );
    let outcome = env.library.import_collection("tiny-music", &quiet).unwrap();
    assert!(!outcome.stale);
    assert_eq!(outcome.tracks.len(), 1);
    let track = &outcome.tracks[0];
    assert_eq!(track.title, "AceMan - Moonflower");
    assert_eq!(fs::read(env.library.fetch_track(track, &quiet).unwrap()).unwrap(), b"M.K. moon");
    assert_eq!(env.library.search("moonflower", FormatFilter::Local).unwrap().len(), 1);
    assert!(matches!(
        env.library.import_collection("vgmusic-c64", &quiet),
        Err(LibraryError::Unsupported(_))
    ));
}

#[test]
fn remote_search_merges_results_and_degrades_offline() {
    let env = Env::new();
    let config = env.library.config();
    let modarchive = ModArchiveSource::new(config.source("modarchive").unwrap());
    env.mock.insert(&modarchive.search_url("comic bakery", 1), fixture("modarchive_search.html"));

    let live = env.library.search_remote("modarchive", "comic bakery", &quiet).unwrap();
    assert!(!live.stale);
    assert_eq!(live.tracks.len(), 6);
    assert_eq!(env.library.tracks("modarchive").unwrap().len(), 6, "results are cached");

    env.mock.set_offline(true);
    let offline = env.library.search_remote("modarchive", "comic bakery", &quiet).unwrap();
    assert!(offline.stale && offline.error.is_some());
    assert_eq!(offline.tracks.len(), 1, "falls back to matching cached tracks");
    assert!(env.library.search_remote("modarchive", "zzz nothing", &quiet).is_err());
}

#[test]
fn soundfont_is_optional_and_fetchable() {
    let env = Env::new();
    assert_eq!(env.library.soundfont(), None, "built-in font is the fallback");
    let url = env.library.config().settings.soundfont_url;
    assert!(url.starts_with("https://") && url.ends_with(".sf2"));

    let mut sf2 = b"RIFF\x20\0\0\0sfbkLIST".to_vec();
    sf2.extend_from_slice(&[0u8; 64]);
    env.mock.insert(&url, sf2);
    let path = env.library.fetch_soundfont(&quiet).unwrap();
    assert!(path.starts_with(env.dir.path().join("data").join("soundfonts")));
    assert_eq!(env.library.soundfont(), Some(path.clone()));

    // An explicitly configured font wins once it exists.
    let mine = env.dir.path().join("mine.sf2");
    fs::copy(&path, &mine).unwrap();
    let mut config = env.library.config();
    config.settings.soundfont_path = Some(mine.to_string_lossy().into_owned());
    env.library.reload(config).unwrap();
    assert_eq!(env.library.soundfont(), Some(mine));
}
