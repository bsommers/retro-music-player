//! The application's start-up path: config file -> validated config ->
//! open library.

mod common;

use std::sync::Arc;

use retro_library::{Config, MockFetcher, SourceKind};
use retro_music_player::startup::{self, StartupError};
use retro_music_player::{cli, player};

/// The shipped defaults, with the folders that would land in the home
/// directory redirected into `root`.
fn default_config_in(root: &std::path::Path) -> Config {
    let music = root.join("music");
    let mut config = Config::default();
    config.settings.local_library_path = music.display().to_string();
    for source in &mut config.libraries {
        if source.kind == SourceKind::LocalFolder {
            source.path = Some(music.display().to_string());
        }
        if source.options.import_path.is_some() {
            source.options.import_path = Some(music.join("Tiny Music").display().to_string());
        }
    }
    config
}

#[test]
fn the_six_default_libraries_load_through_startup() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("libraries.json");
    default_config_in(dir.path()).save(&config_path).unwrap();

    let session = startup::open_session_with(
        &config_path,
        Arc::new(MockFetcher::new()),
        &dir.path().join("cache"),
        &dir.path().join("data"),
    )
    .unwrap();

    let kinds: Vec<SourceKind> = session.config.libraries.iter().map(|s| s.kind).collect();
    assert_eq!(
        kinds,
        [
            SourceKind::MidiDirectory,
            SourceKind::MidiAndModArchive,
            SourceKind::ArchivePackage,
            SourceKind::TrackerArchive,
            SourceKind::CuratedCollection,
            SourceKind::LocalFolder,
        ]
    );
    let ids: Vec<&str> = session.config.libraries.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        ids,
        ["vgmusic-c64", "mirsoft-c64", "aminet-c64-midi", "modarchive", "tiny-music", "local"]
    );
    assert!(session.config.libraries.iter().all(|s| s.enabled));

    // The library sees the same six sources and created the local folder.
    let sources = session.library.sources().unwrap();
    assert_eq!(sources.len(), 6);
    assert!(dir.path().join("music").is_dir(), "local library folder was not created");
    // No SoundFont configured or downloaded: MIDI uses the built-in font.
    assert_eq!(player::soundfont_path(&session.config, &session.library), None);
}

#[test]
fn first_run_writes_the_default_file() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("nested").join("libraries.json");
    // `--list-sources` goes through load-or-create without opening the
    // library, so nothing outside the temp directory is touched.
    let listing = cli::list_sources(&config_path).unwrap();
    assert!(config_path.is_file());
    assert_eq!(listing.lines().filter(|l| l.starts_with("[x]")).count(), 6);
    for needle in [
        "vgmusic.com",
        "mirsoft.info",
        "aminet.net",
        "modarchive.org",
        "retrospekt.com.au",
        "RetroTracks",
    ] {
        assert!(listing.contains(needle), "{needle} missing from:\n{listing}");
    }
    assert_eq!(Config::load(&config_path).unwrap(), Config::default());
}

#[test]
fn a_broken_config_is_reported_and_left_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("libraries.json");
    let broken = "{ \"version\": 1, \"libraries\": [ oops ";
    std::fs::write(&config_path, broken).unwrap();

    let result = startup::open_session_with(
        &config_path,
        Arc::new(MockFetcher::new()),
        &dir.path().join("cache"),
        &dir.path().join("data"),
    );
    assert!(matches!(result, Err(StartupError::BrokenConfig(_))));
    assert_eq!(std::fs::read_to_string(&config_path).unwrap(), broken);

    // Valid JSON that fails validation is "broken" too.
    let mut invalid = default_config_in(dir.path());
    invalid.libraries[1].id = invalid.libraries[0].id.clone();
    std::fs::write(&config_path, invalid.to_json()).unwrap();
    let result = startup::open_session_with(
        &config_path,
        Arc::new(MockFetcher::new()),
        &dir.path().join("cache"),
        &dir.path().join("data"),
    );
    match result {
        Err(StartupError::BrokenConfig(e)) => assert!(e.to_string().contains("vgmusic-c64"), "{e}"),
        Err(other) => panic!("expected a broken-config error, got: {other}"),
        Ok(_) => panic!("expected a broken-config error, got a session"),
    }
}

#[test]
fn the_builtin_sentinel_overrides_a_downloaded_soundfont() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("libraries.json");
    let data = dir.path().join("data");
    // Pretend a font was downloaded earlier.
    let fonts = data.join("soundfonts");
    std::fs::create_dir_all(&fonts).unwrap();
    common::write(&fonts, "gm.sf2", &retro_midi::builtin_soundfont_bytes());

    let mut config = default_config_in(dir.path());
    config.save(&config_path).unwrap();
    let session = startup::open_session_with(
        &config_path,
        Arc::new(MockFetcher::new()),
        &dir.path().join("cache"),
        &data,
    )
    .unwrap();
    assert_eq!(player::soundfont_path(&session.config, &session.library), Some(fonts.join("gm.sf2")));

    config.settings.soundfont_path = Some(player::BUILTIN_SOUNDFONT.to_string());
    config.validate().unwrap();
    session.library.reload(config.clone()).unwrap();
    assert_eq!(player::soundfont_path(&config, &session.library), None);
}
