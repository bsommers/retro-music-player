# Testing

## Running the tests

```sh
cargo test --workspace
```

The default suite is hermetic: it needs no network access and no sound card,
and it creates files only in temporary directories. The first run compiles
vendored libopenmpt and bundled SQLite, which takes a minute or so; later
runs are incremental.

Useful variations:

```sh
cargo test -p retro-audio          # one crate
cargo test -p retro-tracker
cargo test -p retro-midi
cargo test -p retro-library
cargo test -p retro-music-player
cargo test -p retro-library vgmusic        # tests whose name contains "vgmusic"
cargo test --workspace -- --nocapture      # show test output
cargo fmt --all --check                                  # formatting (rustfmt.toml)
cargo clippy --workspace --all-targets -- -D warnings    # lints
```

CI runs the last two as a separate "Format and lint" job on Linux and fails
on any formatting difference or clippy warning. The one lint switched off for
the whole workspace is `clippy::chunks_exact_to_as_chunks` (in the root
`Cargo.toml`), because `as_chunks` is newer than the declared minimum Rust
version.

Test audio is generated in code. There are no music files or SoundFonts in
the repository; the only fixtures are trimmed HTML pages saved from the real
sites, in `crates/retro-library/fixtures/`.

## What each suite covers

### `retro-audio`: the playback engine

`crates/retro-audio/tests/engine.rs` drives the engine through its null
backend (`Engine::null`, pulled with `pump`) using a fake sine-wave decoder.

| Area | What is asserted |
|---|---|
| Transport | The stopped / playing / paused state machine; play immediately after stop restarts from zero; an empty engine is silent |
| End of track | `take_finished()` is true exactly once per natural end; loading a new track discards a stale flag |
| Looping | A looping track never finishes, and the setting survives loading another track |
| Volume | Changes ramp over several milliseconds instead of jumping |
| Settings | Stereo separation and interpolation reach the decoder and are re-applied after a load; subsong selection updates info and position |
| Safety | A decoder at the wrong sample rate is rejected; `Engine` is `Send + Sync`; large pumps are chunked correctly |
| Offline helpers | `render_to_vec`, `rms`, `peak`; the WAV writer's header and samples round-trip |
| Real device | `real_device_opens_or_fails_cleanly` opens the default output device if there is one and plays a short muted tone to its end; with no device it checks for a clean `NoDevice` error. It passes either way, so it is safe on CI. |

### `retro-tracker`: module decoding

`crates/retro-tracker/src/tests.rs` and the tests inside `src/hvl/` build
their input in code: a small four-channel ProTracker module with a
square-wave sample, and a minimal AHX file.

| Area | What is asserted |
|---|---|
| MOD via libopenmpt | Metadata; **non-silent PCM**; order, pattern, row and channel levels are reported; seek moves the position and clamps; the track ends once and loops forever when asked; separation 0 gives identical left and right; changing interpolation changes the output |
| AHX / HVL | Metadata and duration; **non-silent PCM** and an exact end; looping; seeking gives the same state as playing linearly; mono/stereo; subsongs; truncated files are rejected |
| Robustness | 160 corrupted or random AHX/HVL files load and play without panicking; empty and garbage input return errors |
| Dispatch | The backend is chosen from the file's content, not its name |
| Regression pin | The AHX wave table is pinned by hash, guarding the bit-exactness established against the C reference |

### `retro-midi`: MIDI playback and the built-in SoundFont

Unit tests in `src/builtin_sf2.rs` and integration tests in
`crates/retro-midi/tests/playback.rs`, on MIDI files assembled byte by byte
in the test (multiple tracks, a tempo change, program changes, a drum hit on
channel 10).

| Area | What is asserted |
|---|---|
| Built-in SoundFont | It parses in rustysynth; generation is deterministic; 129 presets; every key of every melodic instrument has a zone; wavetable tuning; size |
| Coverage of the font | Every one of the 128 GM programs and drum keys 35 to 81 is audible, unclipped and within 20 dB of the others |
| Rendering | **Non-silent PCM** on a melodic channel alone and on the drum channel alone |
| Timing | Duration matches the expected length; the tempo map places notes at the right times; SMPTE timing; RIFF (`.rmi`) unwrapping |
| Seek and loop | Seek lands at the right place and leaves no stuck notes; looping never ends and restarts the song; hanging notes are released at the end |
| Options | Separation 0 is mono; metadata (title, message, channel count) |
| Errors | Malformed input is an error, not a panic; `load_soundfont` round-trips a file and reports bad paths and bad data |

### `retro-library`: config, sources, cache, downloads

Unit tests sit next to the code in `crates/retro-library/src/`; facade tests
are in `crates/retro-library/tests/library.rs`. All HTTP goes through
`MockFetcher`, which serves fixtures, records requests and can be switched
offline.

| Area | What is asserted |
|---|---|
| Config | The defaults contain exactly the six libraries and validate; JSON round-trip; each kind of invalid config is rejected with its specific error; missing fields take defaults; an unknown `kind` is a parse error; save and load-or-create; a corrupt file is reported and left untouched; tilde expansion; local folders are created |
| Parsers | `parse_midi_directory` (VGMusic), `parse_mirsoft_listing` and page count, `parse_aminet_search`, `parse_modarchive_search` and page count, `find_collection_page` / `parse_collection_page` (Tiny Music), each against the saved real page |
| Offline fallback | Refresh caches a catalog; with the fetcher offline the cached catalog is returned flagged stale with the reason; a site whose layout changed keeps the previous catalog |
| Search | Multi-term search across sources; the All / MID / Tracker / Local filter; disabled sources are excluded |
| Streaming | A track is downloaded once and then served from the file cache; an HTML error page in place of a file is rejected |
| Archives | `.lha` and `.zip` listing and member extraction on archives built in the test; Aminet packages are indexed and a member extracted; Mirsoft albums expand into tracks and stay expanded across a refresh; download tokens are rebuilt |
| File cache | Least-recently-used eviction to the size limit; the entry just returned is never evicted |
| Saving | File names are sanitised (`../../etc/passwd`, reserved Windows names, control characters); existing different files are never overwritten |
| Curated collection | Refresh reports the un-imported bundle; import unpacks a mocked zip-in-zip bundle and indexes it |
| SoundFont | Resolution order; fetch stores a font and rejects a non-SoundFont download |

### `retro-music-player`: the application

Unit tests live next to the code in `app/src/`; acceptance tests are in
`app/tests/`. They generate their MIDI and module files in code, use the
null audio engine and a mock HTTP client, and never open a window.

| File | What is asserted |
|---|---|
| `tests/decode.rs` | `open_decoder`, the one path shared by the GUI and `--render`: a MIDI file renders **non-silent PCM** with the built-in SoundFont; a module renders **non-silent PCM**; the backend is chosen by content, not extension; bad input is an error, not a panic; a missing SoundFont falls back to the built-in one with a warning |
| `tests/cli_render.rs` | Runs the real binary: `--render` writes a valid, non-silent WAV for a MIDI file and for a module; `--seconds` limits the render; errors exit non-zero without writing a file; `--version`, `--help` and `--list-sources` behave |
| `tests/playback.rs` | End to end without a sound card or network: the worker fetches and opens tracks as the GUI asks, the null engine plays them, and the playlist advances when a track finishes; failures come back as events |
| `tests/startup.rs` | The six default libraries load through the startup path; first run writes the default file; a broken config is reported and left untouched; `soundfont_path: "builtin"` overrides a downloaded SoundFont |
| `src/cli.rs` | Argument parsing for every mode; bad combinations are rejected |
| `src/player.rs` | Content beats file name when choosing a backend; playable-path detection; interpolation names round-trip with the config |
| `src/playlist.rs` | The queue walks forward and back without wrapping; the start index is clamped; an empty list clears the cursor |
| `src/ui/widgets.rs` | Time and size formatting |

## Checking audio by ear or by file

The command-line render mode decodes any supported file to a WAV without
opening a window or an audio device, and prints the RMS and peak level:

```sh
cargo run -p retro-music-player -- --render tune.mod --out tune.wav --seconds 20
cargo run -p retro-music-player -- --render song.mid --out song.wav --soundfont builtin
```

Two examples exist for lower-level checks:

```sh
cargo run -p retro-audio --example tone                       # one-second tone on the default device
cargo run -p retro-tracker --example render_raw -- tune.xm out.raw [rate] [seconds]   # raw s16le stereo PCM
```

## Live tests against the real sites

`crates/retro-library/tests/live.rs` holds six tests marked `#[ignore]`. They
contact the real sites and are never part of the normal suite or CI.

```sh
cargo test -p retro-library --test live -- --ignored --nocapture
```

Run one at a time by name when you only changed one provider:

```sh
cargo test -p retro-library --test live vgmusic -- --ignored --nocapture
```

| Test | What it does | Result when last run (December 2026) |
|---|---|---|
| `vgmusic_lists_and_streams_a_midi` | Indexes the C64 directory and downloads one MIDI | 317 tracks; pass |
| `modarchive_searches_and_streams_a_module` | Searches "c64" over three pages and downloads one module | 85 tracks; pass |
| `aminet_indexes_c64_mid_and_extracts_a_member` | Downloads `mods/misc/C64_MID.lha` and extracts a member | 9 MIDIs; pass |
| `mirsoft_lists_c64_archives_and_expands_one` | Lists C64 game archives and expands one | **failed: connect timeout** on every attempt |
| `tiny_music_points_at_its_bundle` | Finds the collection page and checks the refresh error names the bundle | pass (no bundle download) |
| `soundfont_url_delivers_a_soundfont` | Downloads the default SoundFont (about 31 MB) and checks its header | pass |

Please run these sparingly. They make real requests to volunteer-run sites;
the client already spaces requests 350 ms apart per host, but repeated full
runs add up.

## What is not covered by automated tests

* The Mirsoft provider end to end against the live server (see above). Its
  parser, pager and token builder are tested on archived snapshots.
* A real Tiny Music import (746 MB) and the external RAR extraction step;
  only the mocked bundle path is tested.
* The egui drawing code. Everything behind it (decoder selection, the play
  queue, background jobs, startup, the command line) is in the app's library
  half and is tested.
* Audible quality. Tests assert levels, timing and state, not how it sounds.
* Windows and Linux builds, which are compiled and tested by CI rather than
  on the development machine (see [BUILDING.md](BUILDING.md)).
