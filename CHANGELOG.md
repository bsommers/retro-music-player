# Changelog

All notable changes to this project are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.1.1] - 2026-12-26

### Added

- Linux releases now include an AppImage next to the tarball.

### Fixed

- The transport buttons (previous, play, pause, stop, next) showed hollow
  boxes because the bundled fonts lack those symbols. They are now drawn as
  shapes. The search "clear" button and the "local" tick had the same problem
  and use symbols the fonts do have.

## [0.1.0] - 2026-12-24

First release.

### Added

- Playback of tracker modules: MOD, XM, IT, S3M and the other formats
  libopenmpt 0.8.11 understands, through a vendored, statically linked
  libopenmpt built with only a C++17 compiler.
- Playback of AHX and HivelyTracker (`.ahx`, `.hvl`) through a memory-safe
  Rust port of the HivelyTracker replayer, verified bit-identical against the
  C reference.
- Playback of Standard MIDI files (formats 0, 1 and 2, `.mid`, `.midi`,
  `.kar`, RIFF `.rmi`) with a sample-accurate sequencer on `rustysynth`.
- A built-in General MIDI SoundFont generated in code ("Retro Chip GM"), so
  MIDI plays with no downloads; optional external `.sf2` and one-click fetch
  of GeneralUser GS.
- Playback engine with play, pause, stop, seek, volume, loop, subsong
  selection, stereo separation and interpolation controls, peak meters and a
  scope buffer; a headless backend for machines without a sound card.
- `libraries.json` configuration with validation, atomic saves and six
  pre-configured libraries: VGMusic Commodore 64/128, Mirsoft World of Game
  Music (C64/128), Aminet C64 MIDI packages, The Mod Archive, the Tiny Music
  curated collection and a local folder (`~/Music/RetroTracks`).
- Catalog indexing with an SQLite metadata cache, offline fallback to the
  last good catalog, multi-term search and a format filter (All, MID,
  MOD/Tracker, Local).
- One-click streaming through a size-limited, least-recently-used file
  cache; saving to the local library with sanitised file names; `.lha` and
  `.zip` archive browsing.
- Desktop application (egui) and command-line interface.
- Packaging scripts and CI for macOS, Linux and Windows.

### Known limitations

- The Mirsoft provider has only been tested against archived snapshots of
  the site; the live server was unreachable during development.
- The Tiny Music collection is published as a single ~746 MB bundle and must
  be imported as a whole; unpacking its inner RAR needs `bsdtar`/`tar`,
  `unrar`, `7z` or `unar`.
- MIDI aftertouch, SysEx and NRPN are ignored; `.sf3` SoundFonts are not
  supported.
- The Windows and Linux builds are exercised by CI, not on the development
  machine.

[Unreleased]: https://github.com/bsommers/retro-music-player/compare/v0.1.1...HEAD
[0.1.1]: https://github.com/bsommers/retro-music-player/releases/tag/v0.1.1
[0.1.0]: https://github.com/bsommers/retro-music-player/releases/tag/v0.1.0
