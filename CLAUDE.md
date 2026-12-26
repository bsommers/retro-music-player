# Retro Music Player: agent notes

Cross-platform desktop player (Rust, egui) for MIDI and tracker modules with
six pre-configured retro music libraries. Licence: Apache-2.0.

## Layout

```
Cargo.toml                 workspace; dev profile is optimised on purpose (audio)
crates/retro-audio/        Decoder trait, Engine (cpal), mixer, offline render/WAV
crates/retro-tracker/      libopenmpt FFI (vendor/, built by build.rs) + Rust AHX/HVL replayer
crates/retro-midi/         MIDI sequencer on rustysynth + generated built-in SoundFont
crates/retro-library/      libraries.json, source providers, SQLite cache, downloads
  fixtures/                saved HTML from the real sites (parser tests)
app/                       binary `retro-music-player`: egui UI + CLI
docs/                      ARCHITECTURE, USER_GUIDE, CONFIGURATION, SOURCES, TESTING, BUILDING
scripts/, .github/         packaging and CI
site/                      GitHub Pages site
```

## Commands

```sh
cargo test --workspace                       # hermetic: no network, no sound card
cargo test -p retro-library                  # one crate
cargo test -p retro-library --test live -- --ignored --nocapture   # real sites, run sparingly
cargo clippy --workspace --all-targets
cargo fmt --all
cargo run -p retro-music-player              # GUI
cargo run -p retro-music-player -- --render in.mod --out out.wav --seconds 10
cargo run -p retro-music-player -- --list-sources
```

The first build compiles vendored libopenmpt (C++17) and bundled SQLite.
Linux needs `libasound2-dev pkg-config` (see docs/BUILDING.md).

## Conventions

- Crate boundaries are strict: `retro-library` has no audio, `retro-audio` has
  no network or format code, backends meet the rest only through
  `retro_audio::Decoder`. The app picks the backend per file.
- Decoders render interleaved stereo f32 at the rate they were opened with;
  open them at `Engine::sample_rate()`. `Engine::load` does not auto-play.
- Nothing on the audio callback path (`Decoder::render`, `mixer.rs`) may do
  I/O, block on a shared lock, or allocate in steady state.
- `retro-library` APIs are blocking; the GUI calls them from worker threads.
- Scrapers: pure `parse_*(html, page_url, source_id)` functions + a fixture.
  HTTP only through the `Fetcher` trait; tests use `MockFetcher`.
- Network-derived names never become paths without `text::sanitize_*`.
  Downloads and archive members are size-capped.
- A config file that fails to parse or validate is never overwritten;
  `Config::reset_with_backup` is the only regeneration path.
- Tests generate their own MOD/AHX/MIDI data in code. Do not commit music or
  `.sf2` files.
- Do not edit `crates/retro-tracker/vendor/libopenmpt/`; it is an unmodified
  upstream drop (update procedure in `vendor/README.md`).
- MSRV is declared as 1.80: avoid newer std APIs (hence `chunks_exact`, not
  `as_chunks`, despite the clippy hint).
- Be polite to the sites: keep the per-host delay, page caps and caching.
- Keep docs in step with behaviour: config fields -> docs/CONFIGURATION.md,
  source behaviour -> docs/SOURCES.md, UI/CLI -> docs/USER_GUIDE.md, new
  dependencies -> THIRD_PARTY_LICENSES.md, user-visible changes -> CHANGELOG.md.

## Known gaps

- Mirsoft provider is verified against archived snapshots only. mirsoft.info
  accepted no connection on port 80 or 443 during development or on the
  2026-12-26 re-check, so the library shows 0 tracks and an error after the
  15 s connect timeout. That is the host, not the parser: do not change the
  parser without a page from the live site (details in docs/SOURCES.md).
- Tiny Music is a ~746 MB zip-wrapping-RAR bundle; import needs an external
  RAR extractor and has only been tested with a mocked bundle.
- Windows and Linux builds are verified by CI, not locally.
