//! End to end without a sound card or a network: the worker fetches and
//! opens tracks exactly as the GUI asks it to, the null engine plays them,
//! and the playlist advances when a track finishes.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use retro_audio::{Engine, PlayState};
use retro_library::{Config, MockFetcher, SourceKind, Track};
use retro_midi::builtin_soundfont;
use retro_music_player::playlist::Playlist;
use retro_music_player::startup;
use retro_music_player::worker::{Event, Ready, Worker};

const RATE: u32 = 48_000;
const WAIT: Duration = Duration::from_secs(30);

/// A default config whose local folders live under `root`.
fn hermetic_config(root: &std::path::Path) -> Config {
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

fn wait_for<T>(worker: &Worker, mut pick: impl FnMut(Event) -> Option<T>) -> T {
    loop {
        let event = worker.wait(WAIT).expect("worker did not answer in time");
        if let Some(value) = pick(event) {
            return value;
        }
    }
}

fn playable(worker: &Worker, ticket: u64) -> Result<Ready, String> {
    wait_for(worker, |event| match event {
        Event::Playable { ticket: t, result, .. } if t == ticket => Some(result),
        _ => None,
    })
}

/// Pump the null engine until the track ends, returning what was heard.
fn play_to_end(engine: &Engine) -> Vec<f32> {
    let mut heard = Vec::new();
    for _ in 0..2_000 {
        heard.extend(engine.pump(4_800));
        if engine.take_finished() {
            return heard;
        }
    }
    panic!("track never finished");
}

#[test]
fn load_play_finish_and_advance_through_the_playlist() {
    let dir = tempfile::tempdir().unwrap();
    let config = hermetic_config(dir.path());
    let config_path = dir.path().join("libraries.json");
    config.save(&config_path).unwrap();

    let midi_url = "https://vgmusic.com/music/computer/commodore/commodore/test.mid";
    let fetcher = Arc::new(MockFetcher::new().with(midi_url, common::sample_midi()));
    let session = startup::open_session_with(
        &config_path,
        fetcher.clone(),
        &dir.path().join("cache"),
        &dir.path().join("data"),
    )
    .unwrap();

    // Queue: a local module, then a remote MIDI that has to be streamed.
    let music = dir.path().join("music");
    let mod_path = common::write(&music, "tune.mod", &common::sample_mod());
    let wakes = Arc::new(AtomicUsize::new(0));
    let worker = Worker::new(session.library.clone(), {
        let wakes = wakes.clone();
        move || {
            wakes.fetch_add(1, Ordering::Relaxed);
        }
    });

    worker.refresh("local");
    let outcome = wait_for(&worker, |event| match event {
        Event::Refreshed { source_id, result } if source_id == "local" => Some(result),
        _ => None,
    })
    .unwrap();
    assert_eq!(outcome.tracks.len(), 1);
    assert_eq!(outcome.tracks[0].local_path.as_deref(), Some(mod_path.as_path()));

    let remote = Track::remote("vgmusic-c64", "test.mid", "Test Tune", "test.mid", midi_url);
    let mut playlist = Playlist::new();
    playlist.set(vec![outcome.tracks[0].clone(), remote], 0);

    let engine = Engine::null(RATE);
    assert!(engine.is_null());

    // Track 1.
    worker.play(1, playlist.current().unwrap().clone(), builtin_soundfont(), engine.sample_rate());
    let ready = playable(&worker, 1).unwrap();
    assert_eq!(ready.path, mod_path);
    engine.load(ready.decoder).unwrap();
    assert_eq!(engine.status().state, PlayState::Stopped);
    engine.play();
    let heard = play_to_end(&engine);
    assert!(common::is_audible(&heard), "module was silent through the engine");
    assert!(!engine.take_finished(), "finished must be reported once");

    // Auto-advance to track 2, which is fetched through the stream cache.
    let next = playlist.advance().expect("a second track is queued").clone();
    worker.play(2, next, builtin_soundfont(), engine.sample_rate());
    let ready = playable(&worker, 2).unwrap();
    assert!(ready.path.starts_with(dir.path().join("cache")), "{}", ready.path.display());
    assert!(fetcher.requests().iter().any(|url| url == midi_url));
    engine.load(ready.decoder).unwrap();
    engine.play();
    let info = engine.status().info.expect("track info after load");
    assert!(info.format.contains("MIDI"));
    let heard = play_to_end(&engine);
    assert!(common::is_audible(&heard), "MIDI was silent through the engine");

    // End of queue.
    assert!(playlist.advance().is_none());
    assert_eq!(engine.status().state, PlayState::Stopped);
    assert!(wakes.load(Ordering::Relaxed) > 0, "the UI was never woken");

    // Saving the streamed track copies it into the local library folder.
    worker.save(Track::remote("vgmusic-c64", "test.mid", "Test Tune", "test.mid", midi_url));
    let saved = wait_for(&worker, |event| match event {
        Event::Saved { result, .. } => Some(result),
        _ => None,
    })
    .unwrap();
    assert!(saved.starts_with(&music), "{}", saved.display());
    assert_eq!(std::fs::read(&saved).unwrap(), common::sample_midi());
}

#[test]
fn failures_come_back_as_events() {
    let dir = tempfile::tempdir().unwrap();
    let config = hermetic_config(dir.path());
    let config_path = dir.path().join("libraries.json");
    config.save(&config_path).unwrap();
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.set_offline(true);
    let session = startup::open_session_with(
        &config_path,
        fetcher,
        &dir.path().join("cache"),
        &dir.path().join("data"),
    )
    .unwrap();
    let worker = Worker::new(session.library.clone(), || {});

    let url = "https://vgmusic.com/music/computer/commodore/commodore/gone.mid";
    worker.play(
        7,
        Track::remote("vgmusic-c64", "gone.mid", "Gone", "gone.mid", url),
        builtin_soundfont(),
        RATE,
    );
    let error = playable(&worker, 7).err().expect("offline fetch must fail");
    assert!(!error.is_empty());

    // Offline with nothing cached: the refresh reports an error, no panic.
    worker.refresh("vgmusic-c64");
    let result = wait_for(&worker, |event| match event {
        Event::Refreshed { result, .. } => Some(result),
        _ => None,
    });
    assert!(result.is_err());

    // Every job announces its end so the UI can clear its progress line.
    let mut finished = 0;
    while let Some(event) = worker.wait(Duration::from_millis(500)) {
        if matches!(event, Event::Finished { .. }) {
            finished += 1;
        }
    }
    assert!(finished >= 1);
    assert_eq!(worker.active(), 0);
}
