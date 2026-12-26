# Retro Music Player

[![CI](https://github.com/bsommers/retro-music-player/actions/workflows/ci.yml/badge.svg)](https://github.com/bsommers/retro-music-player/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

![Retro Music Player main window](site/assets/screenshot.png)

A desktop music player for macOS, Linux and Windows that plays MIDI files and
tracker modules (MOD, XM, IT, S3M, AHX), from your disk or streamed from
classic Commodore 64 MIDI and module libraries on the web. It is one native
binary: no media player, runtime or SoundFont has to be installed for it to
make sound.

**Website:** <https://bsommers.github.io/retro-music-player/>

## Features

- **Tracker modules.** MOD, XM, IT, S3M and about 25 other formats through a
  statically linked libopenmpt, with stereo separation (0 to 200 %) and
  interpolation (default, none, linear, cubic, sinc) controls. AHX and
  HivelyTracker (`.ahx`, `.hvl`) through a memory-safe Rust port of the
  HivelyTracker replayer.
- **MIDI that works out of the box.** A General MIDI SoundFont is generated
  in code at startup (chip-style pulse, saw and triangle voices), so `.mid`
  files play with zero downloads. Point it at any `.sf2`, or fetch a full
  sampled GM font with one click, for realistic instruments.
- **Transport.** Play, pause, stop, next, previous, seek bar, volume, loop,
  subsong selection, and a live order / pattern / row / channel readout with
  per-channel meters and an oscilloscope.
- **Library browser.** Six pre-configured libraries, a search bar, and a
  format filter (All, MID, MOD/Tracker, Local). Double-click to stream a
  track (it is downloaded to a size-limited cache and played); one click to
  save it to your local library folder. Archives (`.lha`, `.zip`) open as
  albums.
- **Works offline.** Catalogs are cached in SQLite. If a site is down you
  see the last good listing, and anything you have already streamed still
  plays.
- **Configurable.** Everything lives in one `libraries.json`. Add, edit,
  toggle or remove libraries in the Settings window and apply without
  restarting.
- **Headless mode.** `--render song.mod --out song.wav` decodes to WAV with
  no window and no sound card.

## The built-in libraries

| Library | Kind | What you get |
|---|---|---|
| [VGMusic](https://vgmusic.com) Commodore 64/128 | `midi_directory` | Fan-sequenced MIDIs of C64/128 game soundtracks |
| [Mirsoft](https://mirsoft.info) World of Game Music (C64/128) | `midi_and_mod_archive` | Per-game archives of MIDIs and tracker modules |
| [Aminet](https://aminet.net) C64 MIDI Packages | `archive_package` | Amiga-era bundles such as `C64_MID.lha` |
| [The Mod Archive](https://modarchive.org) | `tracker_archive` | MOD, XM, IT, S3M and AHX modules, including C64 SID covers |
| Tiny Music ([retrospekt.com.au](http://retrospekt.com.au)) | `curated_collection` | A curated collection of about 1,000 modules, imported as one bundle |
| Local Library Directory | `local_folder` | `~/Music/RetroTracks`, created on first run |

The player ships no music. It fetches what you ask for from these sites;
tracks remain the property of their authors.
[docs/SOURCES.md](docs/SOURCES.md) describes how each library is indexed and
its current status, including two caveats: Mirsoft's server was unreachable
during development, so that provider is tested against archived pages only,
and Tiny Music is a single download of roughly 750 MB.

## Download

Packaged builds for macOS (universal `.dmg`), Linux (x86_64 `.tar.gz` and `.AppImage`) and
Windows (x86_64 `.zip`) are on the
[Releases page](https://github.com/bsommers/retro-music-player/releases/latest).
The macOS app is not notarized: right-click it and choose **Open** the first
time.

## Quick start

To build from source you need [Rust](https://rustup.rs) (stable) and a C++17 compiler. Full
prerequisites, packaging and troubleshooting are in
[docs/BUILDING.md](docs/BUILDING.md).

**macOS**

```sh
xcode-select --install          # once, for the compiler
git clone https://github.com/bsommers/retro-music-player
cd retro-music-player
cargo run --release
```

**Linux** (Debian/Ubuntu shown; Fedora and Arch package lists are in BUILDING.md)

```sh
sudo apt-get install build-essential pkg-config libasound2-dev \
  libxkbcommon-dev libwayland-dev libx11-dev libxcb1-dev libgl1-mesa-dev
git clone https://github.com/bsommers/retro-music-player
cd retro-music-player
cargo run --release
```

**Windows** (PowerShell, with Visual Studio Build Tools and the "Desktop
development with C++" workload installed)

```powershell
git clone https://github.com/bsommers/retro-music-player
cd retro-music-player
cargo run --release
```

The first build compiles the vendored libopenmpt and SQLite; after that
builds are incremental. To produce an installable package (`.app`/`.dmg`,
`.tar.gz`/AppImage, `.zip`) use the scripts in `scripts/`, described in
BUILDING.md.

## Using it

Launch the app. It indexes the libraries in the background; pick one on the
left, type in the search box, and double-click a track.

| Key | Action |
|---|---|
| Space | Play / pause |
| ← / → | Seek 5 seconds |
| Ctrl/⌘ + F | Search |
| Ctrl/⌘ + O | Open file |
| Ctrl/⌘ + , | Settings |

From the command line:

```sh
retro-music-player song.xm                              # open and play a file
retro-music-player --render song.mid --out song.wav     # decode to WAV, no window
retro-music-player --list-sources                       # print configured libraries
retro-music-player --config ./my-libraries.json         # use another config file
```

The full tour is in [docs/USER_GUIDE.md](docs/USER_GUIDE.md).

## Customising `libraries.json`

The config file is created on first run:

| OS | Path |
|---|---|
| macOS | `~/Library/Application Support/RetroMusicPlayer/libraries.json` |
| Linux | `~/.config/retromusicplayer/libraries.json` |
| Windows | `%APPDATA%\RetroMusicPlayer\config\libraries.json` |

It has two parts: `settings` (SoundFont path and download URL, cache folder
and size limit, local library folder, playback defaults) and `libraries`
(the list of sources). A source looks like this:

```json
{
  "id": "modarchive-chip",
  "name": "The Mod Archive: chiptune",
  "kind": "tracker_archive",
  "base_url": "https://modarchive.org",
  "enabled": true,
  "options": { "search_query": "chiptune", "max_pages": 5 }
}
```

Edit it in **Settings → Libraries**, or by hand followed by **Settings →
Reload from disk**. The file is validated before it is used; a file with
errors is reported and never overwritten.
[docs/CONFIGURATION.md](docs/CONFIGURATION.md) documents every field and has
an example for each source kind.

## Architecture

A Rust workspace: four library crates behind one small trait, and an egui
application.

```mermaid
graph TD
    app["app: retro-music-player<br/>egui GUI + CLI"]
    audio["retro-audio<br/>Decoder trait · Engine · cpal output"]
    tracker["retro-tracker<br/>libopenmpt (vendored) · AHX/HVL replayer"]
    midi["retro-midi<br/>sequencer · rustysynth · built-in SoundFont"]
    library["retro-library<br/>libraries.json · sources · SQLite cache · downloads"]
    web[("VGMusic · Mirsoft · Aminet<br/>Mod Archive · Tiny Music")]
    dev[("Audio device")]

    app --> library
    app --> tracker
    app --> midi
    app --> audio
    tracker --> audio
    midi --> audio
    library --> web
    audio --> dev
```

- `retro-audio` defines `Decoder` (render interleaved stereo `f32`, seek,
  position, loop) and the playback engine. The audio callback owns the
  decoder and never blocks on the UI.
- `retro-tracker` builds vendored libopenmpt 0.8.11 with the `cc` crate, so
  the only native requirement is a C++ compiler.
- `retro-midi` drives `rustysynth` from its own sample-accurate sequencer.
- `retro-library` is UI-free and audio-free: config, one provider per source
  kind, an SQLite catalog cache and an LRU file cache.

Details and the reasoning behind the choices are in
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Testing

```sh
cargo test --workspace
```

The suite needs no network and no sound card. It covers config parsing and
validation for the six default libraries, every site parser against saved
pages, the offline fallback with a mocked HTTP client, and headless decoding
of generated MOD, AHX and MIDI files to non-silent PCM. Tests that contact
the real sites are opt-in. See [docs/TESTING.md](docs/TESTING.md).

## Documentation

| | |
|---|---|
| [User guide](docs/USER_GUIDE.md) | The window, shortcuts, command line, troubleshooting |
| [Configuration](docs/CONFIGURATION.md) | Every `libraries.json` field, adding sources |
| [Sources](docs/SOURCES.md) | How each library is indexed, limits and status |
| [Building](docs/BUILDING.md) | Prerequisites, packaging for each OS, CI |
| [Architecture](docs/ARCHITECTURE.md) | Crates, threading, design decisions |
| [Testing](docs/TESTING.md) | Running the suites, live tests |
| [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [Changelog](CHANGELOG.md) | |

## Licence

Retro Music Player is licensed under the [Apache License 2.0](LICENSE).

It includes libopenmpt (BSD-3-Clause, with its bundled miniz, minimp3 and
stb_vorbis), a Rust port of the HivelyTracker replayer (BSD-3-Clause), and
Rust crates under MIT, Apache-2.0 and similar permissive licences. The
optional GeneralUser GS SoundFont is downloaded only on request and has its
own permissive licence. See [NOTICE](NOTICE) and
[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).
