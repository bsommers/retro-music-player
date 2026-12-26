//! Smoke tests against the real sites. Ignored by default (no network in
//! the normal suite); run with `cargo test -p retro-library --test live -- --ignored --nocapture`.

use std::sync::Arc;

use retro_library::{Config, FormatFilter, HttpFetcher, Library, Progress, TrackFormat};

fn library(dir: &std::path::Path) -> Library {
    let mut config = Config::default();
    let music = dir.join("RetroTracks");
    config.settings.local_library_path = music.to_string_lossy().into_owned();
    config.libraries[4].options.import_path =
        Some(music.join("Tiny Music").to_string_lossy().into_owned());
    config.libraries[5].path = Some(music.to_string_lossy().into_owned());
    Library::open_with(config, Arc::new(HttpFetcher::new()), dir.join("cache"), dir.join("data"))
        .unwrap()
}

fn log(p: Progress) {
    if p.done == 0 {
        eprintln!("  .. {}", p.message);
    }
}

#[test]
#[ignore = "network"]
fn vgmusic_lists_and_streams_a_midi() {
    let dir = tempfile::tempdir().unwrap();
    let lib = library(dir.path());
    let outcome = lib.refresh("vgmusic-c64", &log).unwrap();
    eprintln!("vgmusic: {} tracks", outcome.tracks.len());
    assert!(outcome.tracks.len() > 300);
    let path = lib.fetch_track(&outcome.tracks[0], &log).unwrap();
    let bytes = std::fs::read(path).unwrap();
    assert_eq!(&bytes[..4], b"MThd");
}

#[test]
#[ignore = "network"]
fn modarchive_searches_and_streams_a_module() {
    let dir = tempfile::tempdir().unwrap();
    let lib = library(dir.path());
    let outcome = lib.refresh("modarchive", &log).unwrap();
    eprintln!("modarchive: {} tracks", outcome.tracks.len());
    assert!(outcome.tracks.len() > 40, "three pages of results");
    let module = outcome.tracks.iter().find(|t| t.format == TrackFormat::Mod).unwrap();
    let bytes = std::fs::read(lib.fetch_track(module, &log).unwrap()).unwrap();
    assert!(bytes.len() > 1084, "{} is {} bytes", module.file_name, bytes.len());
    let found = lib.search_remote("modarchive", "commando", &log).unwrap();
    eprintln!("modarchive 'commando': {} tracks", found.tracks.len());
    assert!(!found.tracks.is_empty());
}

#[test]
#[ignore = "network"]
fn aminet_indexes_c64_mid_and_extracts_a_member() {
    let dir = tempfile::tempdir().unwrap();
    let lib = library(dir.path());
    let outcome = lib.refresh("aminet-c64-midi", &log).unwrap();
    eprintln!("aminet: {:?}", outcome.tracks.iter().map(|t| &t.file_name).collect::<Vec<_>>());
    assert_eq!(outcome.tracks.len(), 9);
    let bytes = std::fs::read(lib.fetch_track(&outcome.tracks[0], &log).unwrap()).unwrap();
    assert_eq!(&bytes[..4], b"MThd");
    let found = lib.search_remote("aminet-c64-midi", "C64_MID", &log).unwrap();
    assert_eq!(found.tracks.len(), 1);
    assert_eq!(lib.search("turrican", FormatFilter::Mid).unwrap().len(), 1);
}

#[test]
#[ignore = "network"]
fn mirsoft_lists_c64_archives_and_expands_one() {
    let dir = tempfile::tempdir().unwrap();
    let lib = library(dir.path());
    let outcome = lib.refresh("mirsoft-c64", &log).unwrap();
    eprintln!("mirsoft: {} archives", outcome.tracks.len());
    assert!(outcome.tracks.len() > 100);
    let members = lib.expand(&outcome.tracks[0], &log).unwrap();
    eprintln!("mirsoft: {} -> {} tracks", outcome.tracks[0].title, members.len());
    assert!(!members.is_empty());
    assert!(lib.fetch_track(&members[0], &log).unwrap().is_file());
}

#[test]
#[ignore = "network"]
fn tiny_music_points_at_its_bundle() {
    let dir = tempfile::tempdir().unwrap();
    let lib = library(dir.path());
    let err = lib.refresh("tiny-music", &log).unwrap_err();
    eprintln!("tiny-music: {err}");
    assert!(matches!(err, retro_library::LibraryError::CollectionNotImported { .. }));
    assert!(err.to_string().contains("dropbox.com"));
}

#[test]
#[ignore = "network, ~31 MB download"]
fn soundfont_url_delivers_a_soundfont() {
    let dir = tempfile::tempdir().unwrap();
    let lib = library(dir.path());
    let path = lib.fetch_soundfont(&|_| {}).unwrap();
    let size = std::fs::metadata(&path).unwrap().len();
    eprintln!("soundfont: {} ({} MB)", path.display(), size / (1024 * 1024));
    assert!(size > 10 * 1024 * 1024);
    assert_eq!(lib.soundfont(), Some(path));
}
