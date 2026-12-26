//! Live smoke test against the real sites. Ignored by default; run with
//!
//! ```text
//! cargo test -p retro-music-player --test live -- --ignored --nocapture
//! ```
//!
//! It indexes VGMusic and The Mod Archive, streams one track from each
//! through the same worker path the GUI uses, and plays them on the null
//! engine. Set `RMP_LIVE_KEEP=<dir>` to keep copies of the fetched files.

mod common;

use std::sync::Arc;
use std::time::Duration;

use retro_audio::Engine;
use retro_library::{Config, HttpFetcher, SourceKind};
use retro_midi::builtin_soundfont;
use retro_music_player::startup;
use retro_music_player::worker::{Event, Worker};

#[test]
#[ignore = "needs network access to vgmusic.com and modarchive.org"]
fn stream_one_track_from_each_live_source() {
    let dir = tempfile::tempdir().unwrap();
    let music = dir.path().join("music");
    let mut config = Config::default();
    config.settings.local_library_path = music.display().to_string();
    for source in &mut config.libraries {
        if source.kind == SourceKind::LocalFolder {
            source.path = Some(music.display().to_string());
        }
    }
    let config_path = dir.path().join("libraries.json");
    config.save(&config_path).unwrap();
    let session = startup::open_session_with(
        &config_path,
        Arc::new(HttpFetcher::new()),
        &dir.path().join("cache"),
        &dir.path().join("data"),
    )
    .unwrap();
    let worker = Worker::new(session.library.clone(), || {});
    let engine = Engine::null(48_000);
    let keep = std::env::var_os("RMP_LIVE_KEEP").map(std::path::PathBuf::from);

    for (ticket, source_id) in [(1u64, "vgmusic-c64"), (2, "modarchive")] {
        worker.refresh(source_id);
        let outcome = loop {
            match worker.wait(Duration::from_secs(120)).expect("refresh timed out") {
                Event::Refreshed { result, .. } => break result.expect("refresh failed"),
                _ => continue,
            }
        };
        assert!(!outcome.stale, "{source_id}: got a stale catalog: {:?}", outcome.error);
        let track = outcome
            .tracks
            .iter()
            .find(|t| !t.is_archive)
            .unwrap_or_else(|| panic!("{source_id}: no playable track indexed"))
            .clone();
        println!(
            "{source_id}: {} tracks, streaming \"{}\" ({})",
            outcome.tracks.len(),
            track.title,
            track.file_name
        );

        worker.play(ticket, track, builtin_soundfont(), engine.sample_rate());
        let ready = loop {
            match worker.wait(Duration::from_secs(120)).expect("fetch timed out") {
                Event::Playable { ticket: t, result, .. } if t == ticket => {
                    break result.expect("track did not open")
                }
                _ => continue,
            }
        };
        if let Some(keep) = &keep {
            std::fs::create_dir_all(keep).unwrap();
            std::fs::copy(&ready.path, keep.join(&ready.track.file_name)).unwrap();
        }
        engine.load(ready.decoder).unwrap();
        engine.play();
        let info = engine.status().info.unwrap();
        println!("  {} | {:.1} s | {} channels", info.format, info.duration_secs, info.channels);
        let mut heard = Vec::new();
        for _ in 0..100 {
            heard.extend(engine.pump(4_800)); // ten seconds in total
        }
        assert!(common::is_audible(&heard), "{source_id}: ten seconds of silence");
    }
}
