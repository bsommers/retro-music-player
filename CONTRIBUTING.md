# Contributing

Thanks for wanting to help. This is a small project with a simple workflow.

## Getting set up

You need a Rust toolchain (stable; the workspace declares 1.80 as its
minimum) and a C++17 compiler. Linux additionally needs the ALSA development
headers and pkg-config. [docs/BUILDING.md](docs/BUILDING.md) has the exact
packages per distribution.

```sh
git clone https://github.com/bsommers/retro-music-player
cd retro-music-player
cargo test --workspace     # first build compiles libopenmpt and SQLite
cargo run -p retro-music-player
```

## Where things go

| You want to | Look in |
|---|---|
| Fix or add a remote library | `crates/retro-library/src/sources/` and `fixtures/` |
| Change config fields or validation | `crates/retro-library/src/config.rs` and [docs/CONFIGURATION.md](docs/CONFIGURATION.md) |
| Work on tracker playback | `crates/retro-tracker/src/` (`openmpt.rs`, `hvl/`) |
| Work on MIDI playback or the built-in SoundFont | `crates/retro-midi/src/` |
| Work on transport, output, metering | `crates/retro-audio/src/` |
| Change the window or command line | `app/src/` |

[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) explains how the crates fit
together and why.

## Ground rules

* **Keep the crate boundaries.** `retro-library` has no audio code;
  `retro-audio` has no network or file-format code; format backends talk to
  the rest only through the `Decoder` trait.
* **Nothing blocks the audio callback.** `Decoder::render` and everything in
  `retro-audio/src/mixer.rs` must not do I/O, wait on a lock another thread
  can hold, or allocate in the steady state.
* **Tests are hermetic.** The default suite must pass with no network and no
  sound card. Build fixtures in code where practical (the MOD, AHX and MIDI
  test files are generated). Tests that touch real sites go in
  `crates/retro-library/tests/live.rs` and are `#[ignore]`d.
* **Parsers are pure functions.** A new or changed scraper gets a
  `parse_*(html, page_url, source_id)` function and a trimmed copy of the
  real page under `crates/retro-library/fixtures/`.
* **Treat downloaded data as hostile.** Names from the network or from inside
  archives never become paths without `sanitize_file_name` /
  `sanitize_relative_path`; sizes are capped; decoders must return an error,
  not panic, on malformed input.
* **Be a polite client.** Do not remove the per-host delay, page caps or
  caching, and do not add background crawling.
* **Do not commit music or SoundFonts.** Test audio is synthesised. `.sf2`
  files are git-ignored outside fixture folders.
* **Do not edit vendored code.** `crates/retro-tracker/vendor/libopenmpt/` is
  an unmodified upstream drop; update it by following
  `crates/retro-tracker/vendor/README.md`.

## Before opening a pull request

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

If you changed a source provider, also run its live test once
(see [docs/TESTING.md](docs/TESTING.md)) and say in the pull request what it
returned.

Update the docs in the same change when behaviour, config fields, command
line flags or shortcuts change, and add a line to `CHANGELOG.md`.

Keep pull requests to one topic. Describe what changed, why, and how you
checked it.

## Licence

By contributing you agree that your contribution is licensed under the
[Apache License 2.0](LICENSE), as described in section 5 of that licence. New
dependencies must be compatible with it; note any new licence in
`THIRD_PARTY_LICENSES.md`.
