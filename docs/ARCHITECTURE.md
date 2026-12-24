# Architecture

Retro Music Player is a Rust workspace of four library crates and one
application crate. Each library has one job and no knowledge of the others
except through the `Decoder` trait defined in `retro-audio`.

```mermaid
graph TD
    app["app<br/>retro-music-player (egui GUI + CLI)"]
    audio["retro-audio<br/>Decoder trait, Engine, cpal output, offline render"]
    tracker["retro-tracker<br/>libopenmpt (vendored C++) + AHX/HVL replayer (Rust)"]
    midi["retro-midi<br/>sequencer + rustysynth + built-in SoundFont"]
    library["retro-library<br/>config, sources, SQLite cache, downloads"]

    app --> audio
    app --> tracker
    app --> midi
    app --> library
    tracker --> audio
    midi --> audio
```

| Crate | Depends on | Owns |
|---|---|---|
| `retro-audio` | cpal | The `Decoder` contract, the playback `Engine`, device output, WAV/level helpers |
| `retro-tracker` | retro-audio, cc (build) | Tracker module decoders; the only crate with native code |
| `retro-midi` | retro-audio, rustysynth, midly | MIDI sequencing and synthesis; the generated SoundFont |
| `retro-library` | ureq, rusqlite, serde, delharc, zip, regex | `libraries.json`, the six source providers, catalog and file caches, SoundFont lookup |
| `app` | all of the above, eframe/egui | Window, worker threads, command line; chooses a decoder by file type |

`retro-library` has no audio code and `retro-audio` has no network or file
format code. That split is what lets each be tested on its own: the library
against saved HTML with a mock HTTP client, the decoders by rendering PCM in
memory, the engine with a fake sine decoder and no sound card.

## From click to speaker

```mermaid
sequenceDiagram
    participant UI as GUI thread
    participant W as Worker thread
    participant L as Library (retro-library)
    participant S as Remote site
    participant D as Decoder (tracker / midi)
    participant E as Engine (control side)
    participant A as Audio callback (Mixer)

    UI->>W: refresh(source)
    W->>L: refresh(source_id, progress)
    L->>S: GET listing / search pages
    S-->>L: HTML
    L->>L: parse_* -> Vec<Track>, store in catalog.sqlite
    L-->>UI: RefreshOutcome (tracks, stale?)

    UI->>W: play(track)
    W->>L: fetch_track(track)
    L->>S: GET file or archive (unless cached)
    L->>L: file cache, extract archive member
    L-->>W: local path
    W->>D: open(bytes, sample_rate)
    W->>E: load(decoder), play()
    E->>A: Command::Load / Play (mpsc)
    loop every audio block
        A->>D: render(&mut [f32])
        A->>A: fade, volume ramp, peaks, scope
        A-->>E: publish status (try_lock)
    end
    UI->>E: status() each frame
```

## The `Decoder` contract (`retro-audio/src/decoder.rs`)

```rust
pub trait Decoder: Send {
    fn info(&self) -> &TrackInfo;
    fn sample_rate(&self) -> u32;
    fn render(&mut self, out: &mut [f32]) -> usize;   // interleaved stereo, returns frames
    fn seek(&mut self, seconds: f64);
    fn position(&self) -> Position;
    fn set_looping(&mut self, looping: bool);
    fn select_subsong(&mut self, _index: usize) {}
    fn set_stereo_separation(&mut self, _percent: u32) {}
    fn set_interpolation(&mut self, _mode: Interpolation) {}
}
```

Rules every backend follows:

* Output is always interleaved stereo `f32` at the rate the decoder was
  constructed with. The engine never resamples; callers construct decoders at
  `Engine::sample_rate()` and `Engine::load` rejects a mismatch
  (`EngineError::SampleRateMismatch`).
* `render` returning fewer frames than requested means the track ended. With
  looping on, a decoder never ends.
* `render` runs on the real-time audio thread. It does no I/O, takes no
  shared locks and (in the MIDI decoder, by test) does not allocate.
* `TrackInfo` is static per subsong (title, format string, duration, channel
  count, subsong names, message). `Position` is the live view: seconds, and
  for trackers the order/pattern/row, plus sounding-channel count and
  per-channel levels. MIDI reports `None` for order, pattern and row.

The three optional methods default to no-ops, so a backend only implements
what its format has: `set_interpolation` does nothing for MIDI or AHX.

## Playback engine (`retro-audio`)

The engine is split into a control half (`engine.rs`) and a real-time half
(`mixer.rs`).

```mermaid
graph LR
    subgraph control["Any thread"]
        E[Engine]
    end
    subgraph rt["Audio callback thread"]
        M[Mixer<br/>owns the Decoder]
    end
    subgraph dev["Stream thread (parked)"]
        C[cpal stream]
    end
    E -- "Command (mpsc, try_recv)" --> M
    M -- "Published status (try_lock)" --> E
    M -- "retired decoders (mpsc)" --> E
    M -- "finished generation (AtomicU64)" --> E
    C -- "callback" --> M
```

* **Mixer.** Owned by exactly one thread. It holds the decoder and all DSP
  state: a 12 ms fade on play/pause, a 30 ms volume ramp, peak meters with a
  250 ms release, and a 1024-sample mono scope ring (`SCOPE_LEN`).
* **Commands in.** `Engine` methods (`load`, `play`, `pause`, `stop`, `seek`,
  `set_volume`, `set_looping`, `set_stereo_separation`, `set_interpolation`,
  `select_subsong`, `unload`) push a `Command` onto an mpsc channel. The
  mixer drains it with `try_recv` at the start of each block, so transport
  changes land within one audio block.
* **Status out.** The mixer publishes state, position, peaks and scope with
  `try_lock`. If the UI happens to hold the lock, that block's update is
  skipped. The callback therefore never waits on another thread.
* **Deallocation.** A replaced decoder is sent back over a second channel and
  dropped on the control side, so freeing a module never happens in the
  callback.
* **End of track.** A natural end rewinds to 0, sets the state to `Stopped`
  and stores the track's generation number in an atomic. `take_finished()`
  returns `true` exactly once per ended track; loading or unloading discards
  an unobserved flag so a stale one cannot skip the next track.
* **Settings persist.** Looping, stereo separation and interpolation are
  remembered and re-applied to each newly loaded decoder.
* **Device handling.** The cpal stream lives on its own parked thread because
  streams are not `Send` on every platform; that keeps `Engine` `Send + Sync`
  with every method taking `&self`. Device sample formats are converted from
  `f32`; a mono device gets the L/R average; channels beyond two get silence.
  A device failure sets `Status::error` and the state reads `Stopped`;
  recovery is constructing a new `Engine`.
* **Headless.** `Engine::new()` returns `EngineError::NoDevice` when there is
  no output device. `Engine::null(sample_rate)` is the same engine without a
  device: commands apply synchronously and the caller pulls audio with
  `pump(frames)`. Tests and CI use it.

`offline.rs` holds `render_to_vec`, `write_wav` (16-bit stereo PCM), `rms`
and `peak`, used by the tests and by the command-line render mode.

## Tracker backends (`retro-tracker`)

`retro_tracker::open(bytes, filename, sample_rate)` picks a backend from the
file's magic bytes, not its name: `THX` or `HVL` goes to the native replayer,
everything else to libopenmpt. The file name is only used in error messages.

### libopenmpt (MOD, XM, IT, S3M and about 25 more formats)

libopenmpt 0.8.11 is vendored under `crates/retro-tracker/vendor/libopenmpt/`
(6.2 MB after removing examples, tests, docs and the build system) and
compiled by `build.rs` with the `cc` crate into a static library.

* The source list mirrors libopenmpt's own Makefile. Every optional system
  dependency is off (`NO_ZLIB`, `NO_MPG123`, `NO_OGG`, `NO_VORBIS`), which
  makes it use its bundled miniz, minimp3 and stb_vorbis.
* The only build requirement is a C++17 compiler. No cmake, no pkg-config, no
  system libopenmpt.
* The vendored code is always built at `-O2` or better, including in debug
  builds, because unoptimised mixing is too slow to listen to.
* `openmpt.rs` is a thin FFI over the C API: create from memory, read
  interleaved float stereo, seek by seconds, render params for stereo
  separation and interpolation filter length, repeat count, subsong
  selection, current order/pattern/row, playing channels and per-channel VU.

Behaviour worth knowing:

* `Interpolation::Default` keeps libopenmpt's Amiga (Paula) resampler active
  for Amiga modules. Choosing any explicit mode turns the Amiga resampler
  off, since otherwise the filter setting would have no effect on `.mod`.
* Playback starts on subsong 0 and plays that subsong once (not all subsongs
  chained). Selecting a subsong updates the reported duration.
* About 0.1 s of tail is rendered past the nominal duration.

### AHX and HivelyTracker (`.ahx`, `.hvl`)

libopenmpt does not play these. `src/hvl/replay.rs` is a Rust port of the
HivelyTracker replayer (`hvl2wav/replay.c`, commit `f393ca7`, BSD-3-Clause).

It is a port rather than a wrapped C file because the reference loader does
not check the buffer length and indexes tables with values read from the
file. These files arrive from the internet, so the port has a bounds-checked
loader and checked lookups, and a test feeds it 160 corrupted and random
files to confirm it never panics.

Correctness was established by comparing PCM against the C reference on six
AHX and four HVL tunes at 22.05, 44.1 and 48 kHz: output was bit-identical
for up to 120 s each when the reference was built with `-ffp-contract=off`.
(With arm64 clang's default FMA contraction the C build itself produces
slightly different filtered-square wave tables, which is why that flag
matters.) The generated wave table is pinned by hash in the test suite.

The replayer synthesises directly at the output rate, so there is no
resampling stage. `hvl/mod.rs` wraps it as a `Decoder`:

* **Duration** comes from a silent scan at open, capped at 30 minutes. If no
  end is found the duration is reported as 0.0 and the tune plays on.
* **Seek** restores the nearest of the 10-second keyframes recorded by that
  scan and fast-forwards from there.
* **Stereo separation** is mid/side scaling; 100 % is the full Amiga hard
  left/right split and 0 % is exact mono.
* **Position** reports order and row, per-voice levels and active channels.
  `pattern` is `None` because each AHX channel has its own track.

## MIDI backend (`retro-midi`)

```mermaid
graph LR
    F[".mid / .rmi bytes"] --> P["song.rs<br/>midly parse, tempo map,<br/>flatten to absolute frames"]
    P --> Q["player.rs<br/>MidiDecoder (sequencer)"]
    SF["SoundFont<br/>built-in or .sf2"] --> R[rustysynth Synthesizer]
    Q -- "note / CC / program / bend" --> R
    R -- "stereo f32" --> Q
```

* **Parsing (`song.rs`).** `midly` reads formats 0, 1 and 2, PPQ and SMPTE
  timing, tempo changes and RIFF-wrapped RMI. All tracks are flattened into
  one list of channel events with absolute output-frame positions. The
  duration is the last channel event plus a 1.5 s tail; notes left hanging
  are released at the last event. A file with no note-ons is an error.
* **Sequencing (`player.rs`).** The decoder owns its own sequencer instead of
  using rustysynth's, which has no seek. That gives exact duration, seeking
  (reset the synth, replay every non-note event up to the target so
  programs, controllers and pitch bend are right, then resume; notes that
  began before the target are not re-triggered), looping, and per-channel
  meters (16 entries, a decaying velocity × volume × expression peak).
* **Synthesis.** `rustysynth` renders in 64-frame blocks, so events take
  effect on that grid (about 1.5 ms of jitter at 44.1 kHz). Output is clamped
  to ±1.0. Stereo separation is mid/side scaling; interpolation is a no-op.
* **Not handled.** Aftertouch, SysEx and NRPN are ignored, so GS/XG drum
  channel reassignment has no effect; channel 10 is always drums. `.sf3`
  (compressed) SoundFonts are rejected.

### The built-in SoundFont

`builtin_sf2.rs` generates a complete SoundFont 2.01 file in memory
("Retro Chip GM", about 220 KB, a few milliseconds to build, byte-for-byte
deterministic) and hands it to rustysynth's normal loader.

* 128 General MIDI melodic presets in bank 0. Voices are band-limited
  single-cycle waveforms: pulse at 50 %, 25 % and 12.5 % duty, saw, triangle,
  sine and a drawbar-organ wave, each at nine octave roots, plus looped
  noise. Each preset shapes them with SF2 envelope, filter, filter-envelope,
  delayed-vibrato and reverb/chorus-send generators, and some add a detuned
  or interval second layer.
* A drum kit in bank 128, keys 27 to 87, from eleven synthesised one-shots.
  Hi-hats share an exclusive class so an open hat is cut by a closed one.

This is why MIDI works with no downloads and no bundled sample data, and why
it sounds like a chip rather than an orchestra. For realistic instruments the
user points `soundfont_path` at any `.sf2` or fetches the optional
GeneralUser GS font (see [CONFIGURATION.md](CONFIGURATION.md)).

## Library layer (`retro-library`)

```mermaid
graph TD
    L["Library (facade, Send + Sync)"]
    L --> CFG["Config<br/>libraries.json"]
    L --> SRC["Source trait<br/>one provider per kind"]
    L --> MC["MetadataCache<br/>catalog.sqlite"]
    L --> FC["FileCache<br/>files/ (LRU)"]
    L --> SFM["SoundFontManager"]
    SRC --> F["Fetcher trait"]
    F --> HTTP["HttpFetcher (ureq + rustls)"]
    F --> MOCK["MockFetcher (tests)"]
    SRC --> AR["archive.rs<br/>.lha / .zip"]
```

Everything is blocking. The GUI holds an `Arc<Library>` and calls it from
worker threads, passing a progress callback.

* **Config (`config.rs`).** `libraries.json`: settings plus the list of
  sources. `validate()` returns every problem at once. `save()` validates and
  then writes atomically (temp file, `fsync`, rename). A file that exists but
  does not parse or validate is never overwritten; `reset_with_backup()` is
  the explicit path and keeps the old file as `libraries.json.bak`.
* **Sources (`sources/`).** One provider per `kind`, behind
  `trait Source { browse, search, has_remote_search, resolve_download_url, import }`.
  All HTML parsing is in pure `parse_*(html, page_url, source_id)` functions
  tested against saved pages. See [SOURCES.md](SOURCES.md).
* **Fetcher (`fetch.rs`).** `HttpFetcher` uses ureq with rustls, a generic
  `RetroMusicPlayer/<version>` user agent, connect/response/global timeouts,
  size caps (8 MB per HTML page; per-source caps on downloads) and a 350 ms
  minimum interval between requests to the same host. Downloads go through a
  `.part` file so a destination only appears once complete. `MockFetcher`
  serves canned responses and can simulate being offline.
* **Metadata cache (`cache.rs`).** SQLite at `<cache_dir>/catalog.sqlite`
  with a `tracks` table and a `sources` table (last fetch time, last error).
  `search` is a substring match over title, collection, author and file name
  where every whitespace-separated term must match; results are capped at
  5,000. Sources removed from the config are purged on open and reload.
* **Offline fallback.** `refresh` returns `Ok` with `stale: true` and the
  error text when the site fails but a cached catalog exists; it returns
  `Err` only when nothing is cached. A page that parses to zero tracks counts
  as a failure, so a site redesign does not wipe a good catalog.
* **File cache (`files.rs`).** `<cache_dir>/files`, flat, named
  `<hash of key>-<sanitized name>`. The modification time is the "last used"
  stamp; after each insert, least-recently-used files are deleted until usage
  fits `cache_limit_mb`, never evicting the file just returned. Keys are
  built from source and track ids, not URLs, so tokenised download links
  (Mirsoft) still hit the cache.
* **Archives (`archive.rs`).** `.lha`/`.lzh` via `delharc`, `.zip` via `zip`,
  type sniffed from content. Member names are never used as output paths: the
  caller chooses the destination, a single member is capped at 256 MB and
  listing stops at 100,000 entries. Archive entries (`Track::is_archive`)
  are "albums"; `Library::expand` downloads the archive once and replaces the
  entry in the cache with its member tracks.
* **Saving.** `save_to_library` copies into
  `<local_library_path>/<collection>/` with names passed through
  `sanitize_file_name` (strips path components, control characters, reserved
  Windows names and characters). An identical existing file is reused; a
  different one is never overwritten (`name (2).ext`).
* **SoundFont (`soundfont.rs`).** Resolution order: `settings.soundfont_path`
  if the file exists, else the newest `.sf2` previously fetched into
  `<data_dir>/soundfonts`, else `None`, in which case the app uses the
  built-in font. `fetch` downloads `settings.soundfont_url` and verifies the
  RIFF `sfbk` header.

## Design decisions and trade-offs

**Rust with egui, not Electron or Python.** One statically linked binary per
platform with no runtime to install, and the audio path is native code with
no garbage collector. The cost is that the GUI toolkit is immediate-mode and
plainer than a web UI.

**Vendoring libopenmpt and building it with `cc`.** A fresh clone builds with
only a Rust toolchain and a C++ compiler on all three platforms; nothing has
to be installed with a system package manager. The cost is 6 MB of vendored
source in the repository and a manual step to update it
(`crates/retro-tracker/vendor/README.md` describes the procedure). The
Windows (MSVC) and Linux halves of `build.rs` were written from libopenmpt's
build documentation and are exercised by CI rather than on the development
machine.

**Porting the AHX replayer instead of wrapping the C.** Memory safety on
untrusted input was worth more than keeping upstream's file verbatim, and
bit-exact comparison against the reference made the port checkable. The cost
is that upstream fixes must be ported by hand.

**A generated SoundFont as the default.** Zero downloads, zero bundled binary
assets, no sample-licensing questions, deterministic tests, and a sound that
suits C64 material. The cost is realism; an external `.sf2` is one setting
away.

**Own MIDI sequencer.** Needed for seek, exact duration and channel meters.
The cost is owning tempo-map and event-ordering code that rustysynth's
sequencer would otherwise provide.

**Command channel plus `try_lock` in the engine.** The audio callback never
blocks on the UI. The cost is that transport calls are asynchronous on a real
device: `status()` immediately after `play()` can still show the previous
state for one block.

**Decoders render at the device rate.** No resampler in the engine and no
extra latency. The cost is that the engine refuses a decoder built for a
different rate, so the app must open decoders after it knows the device rate.

**HTML scraping with regular expressions over saved fixtures.** None of the
sites offer a keyless API for what is needed. The parsers tolerate unclosed
cells and attribute-order drift, and any page that yields nothing is treated
as an error so the cached catalog survives. The cost is that a redesign of a
site will break its provider until the parser and fixture are updated.

**SQLite for the catalog.** Instant multi-term search over every source and a
natural offline fallback. `rusqlite` is built with its bundled SQLite, so
there is no system dependency, at the price of compiling SQLite once.

**Minimum Rust version.** The workspace declares `rust-version = "1.80"` and
the crates avoid newer standard-library APIs (which is why `chunks_exact` is
used where clippy would suggest `as_chunks`). The declared minimum has not
been verified by building on 1.80; current dependency versions may need a
newer compiler.
