# User guide

Retro Music Player plays MIDI files and tracker modules, from your disk or
straight from six retro music libraries on the web. This guide covers the
window, the command line and common questions. For installing or building
see [BUILDING.md](BUILDING.md); for the config file see
[CONFIGURATION.md](CONFIGURATION.md).

## What it plays

| Type | Extensions |
|---|---|
| MIDI | `.mid`, `.midi`, `.kar`, `.rmi` |
| Tracker modules | `.mod`, `.xm`, `.it`, `.s3m`, and the other formats libopenmpt reads (`.mptm`, `.stm`, `.mtm`, `.med`, `.okt`, `.669`, `.far`, `.ult`, `.dbm`, `.mo3`, `.ptm`, `.umx` and more) |
| AHX / HivelyTracker | `.ahx`, `.hvl` |

Files are recognised by their content, so a module with the wrong extension
or an Amiga-style name such as `mod.songname` still plays.

## First run

On first launch the player:

1. Writes the default `libraries.json` to your config directory and creates
   `~/Music/RetroTracks`.
2. Opens the audio device. If there is none, a warning bar with a
   **Retry audio** button appears and everything except sound still works.
3. Indexes the libraries that are cheap to index: VGMusic, Mirsoft, Aminet,
   The Mod Archive and your local folder. This takes a few seconds and a
   handful of web requests. Tiny Music is not touched until you ask (it is a
   single large download).

After that, remote catalogs are re-indexed automatically at most once every
24 hours, at startup. Local folders are re-scanned on every start.

MIDI plays immediately using the built-in chip-style SoundFont. Nothing else
needs to be downloaded.

## The window

```
+----------------+-------------------------------------------------------+
| LIBRARIES   ⟳  |  [ Search...            ] All  MID  MOD/Tracker  Local |
|                |                                    [Search online]     |
|  All libraries |  TITLE     GAME / COLLECTION   AUTHOR  FORMAT  SIZE    |
|  VGMusic ...   |  ...                                                   |
|  Mirsoft ...   |  ...                                                   |
|  Aminet ...    |                                                        |
|  The Mod ...   |                                                        |
|  Tiny Music    |                                                        |
|  Local ...     |                                                        |
|                |                                                        |
|  Open file…    |                                                        |
|  ⚙ Settings    |                                                        |
+----------------+-------------------------------------------------------+
|  Title / format            ⏮ ▶ ⏹ ⏭   0:42 ━━━━●━━━━━━ 3:10    🔊 ▬▬  Loop |
|  Order 03/24 · Pattern 05 · Row 16/64 · Channels 3/4    scope  meters   |
+-------------------------------------------------------------------------+
```

### Libraries (left)

* **All libraries** shows every enabled library together. Click one library
  to show only its tracks.
* Each library shows its track count, or **not indexed** / **not imported**,
  and a spinner with a progress message while it is working.
* The **⟳** next to a library re-indexes it from its site (or re-scans the
  folder). **⟳ All** at the top refreshes every enabled library except large
  collections.
* The checkbox (or the right-click **Enable** / **Disable**) includes or
  excludes a library from searches without removing it.
* **Import…** appears on a collection that is published as one bundle (Tiny
  Music). It asks for confirmation, showing the size limit and destination,
  before downloading anything.
* **Open file…** plays files from disk. You can also drop files or folders
  onto the window.
* **⚙ Settings** opens the settings window.

If a site cannot be reached, the library keeps showing its last good catalog
and a notice says it is the cached copy.

### Search and filter (top)

* Type in the search box to filter by title, game or collection, author or
  file name. Every word must match; the search covers the selected library,
  or all enabled libraries when **All libraries** is selected.
* **All / MID / MOD/Tracker / Local** restricts the list to MIDI files,
  tracker modules, or tracks already on this computer.
* **Search online** (or Enter in the search box) sends the query to the sites
  that have their own search (The Mod Archive, Mirsoft, Aminet) and adds what
  they return to the catalog. Use it to reach beyond what a plain refresh
  indexed, for example anything on The Mod Archive that does not match the
  default "c64" query.
* The count on the right shows how many tracks are listed. Very large result
  sets are cut off at the first 5,000.

### Track list

* **Double-click** a track to play it. A remote track is downloaded to the
  stream cache first (a spinner shows in the first column) and then played;
  the next time it plays from the cache.
* Playing a track queues everything in the current list, so **Next**,
  **Previous** and automatic advance follow what you are looking at.
* Entries marked **ALBUM** are archives: a Mirsoft game or an Aminet package.
  **Open** downloads the archive and replaces the entry with the tracks
  inside it. Double-clicking an album opens it and plays its first track.
* **Save** downloads the track into your local library folder, in a
  sub-folder named after its game or collection. Tracks already on disk show
  **✓ local**.
* **Right-click** a row for Play, Save to library, Copy download URL and (for
  local tracks) Copy file path.

### Transport (bottom)

| Control | What it does |
|---|---|
| ⏮ | Previous track; restarts the current one if more than 3 seconds in |
| ▶ / ⏸ | Play or pause |
| ⏹ | Stop and return to the start |
| ⏭ | Next track in the queue |
| Seek bar | Drag or click to jump; elapsed and total time on either side |
| Volume | Slider with a stereo peak meter |
| 🔁 Loop | Repeat the current track instead of advancing |
| Subsong | Shown when a module has more than one subsong; pick one from the menu |
| Filter | Resampling filter for tracker modules: Default, None (nearest), Linear, Cubic, Sinc (8-tap) |
| Stereo | Stereo separation from 0 % (mono) through 100 % (as authored) to 200 % |

The indicator line shows, for tracker modules, the **order** position, the
**pattern** number, the **row**, and how many **channels** are sounding out
of the total. For MIDI it shows the sounding and used channel counts, and the
line under the title names the SoundFont in use. The scope draws the output
waveform and the small bars are per-channel levels.

Changes to volume, loop, filter and stereo separation are remembered: they
are written back to `libraries.json` about a second after you stop adjusting.

When a track ends the next one in the queue starts. At the end of the queue
playback stops.

### Keyboard

| Key | Action |
|---|---|
| Space | Play / pause |
| ← / → | Seek back / forward 5 seconds |
| Ctrl+F (⌘F on macOS) | Focus the search box |
| Ctrl+O (⌘O) | Open file |
| Ctrl+, (⌘,) | Open Settings |
| Enter (in the search box) | Search online |

Space and the arrow keys act on playback only when no text field has focus.

## Settings

Open with **⚙ Settings** or Ctrl/⌘+comma. Nothing changes until you press
**Save and apply**, which validates your changes, writes `libraries.json` and
reloads everything without restarting. Validation problems are listed at the
bottom and nothing is saved until they are fixed. **Cancel** discards your
edits. **Reload from disk** re-reads the file, for when you have edited it by
hand.

### General tab

**MIDI SoundFont**

* *Automatic*: use the downloaded General MIDI SoundFont if there is one,
  otherwise the built-in one.
* *Always the built-in chip-style SoundFont*: square, saw and triangle
  voices; no files needed.
* *This .sf2 file*: any SoundFont 2 file of your own.
* **Download GM SoundFont** fetches a full General MIDI font (GeneralUser GS,
  about 30 MB) from the address shown. Once downloaded, *Automatic* uses it.

**Local library**: the folder **Save** writes to. It is created if missing.

**Stream cache**: the size limit for downloaded tracks, how much is in use,
and **Clear cache**, which deletes streamed files but keeps the catalog and
anything you saved. The cache folder can be moved; leave it empty for the
system default.

**Playback defaults**: volume, loop, stereo separation and interpolation.

### Libraries tab

The list on the left holds every configured library; select one to edit it.

* **+ Add** creates a new library. Choose its **kind**, give it a name and
  id, and fill in the base URL or folder and the options for that kind
  (start paths, packages, default search, collection hint, import folder,
  platform id, max pages, max download size).
* **Remove** deletes the selected library and its cached catalog.
* **↑ / ↓** change the order shown in the sidebar.
* **Enabled** toggles a library without deleting it.
* **Restore the six defaults** replaces the list with the shipped libraries.

The kinds and their options are described in
[CONFIGURATION.md](CONFIGURATION.md#adding-a-source), and what each built-in
library actually does in [SOURCES.md](SOURCES.md).

## Command line

```
retro-music-player [OPTIONS] [FILE]
```

| Option | Meaning |
|---|---|
| *(none)* | Open the window |
| `FILE` or `--play <FILE>` | Open the window and start playing the file |
| `--config <PATH>` | Use this `libraries.json` instead of the default one |
| `--render <FILE> --out <WAV>` | Decode a file to a 48 kHz 16-bit stereo WAV without opening a window or audio device |
| `--seconds <N>` | With `--render`: stop after N seconds (default: the whole track, capped at 600 s) |
| `--soundfont <SF2>` | With `--render`: SoundFont for MIDI; `builtin` forces the built-in one (default: as configured) |
| `--list-sources` | Print the configured libraries (creates the default config if there is none; no network) |
| `-V`, `--version` | Print the version |
| `-h`, `--help` | Print help |

`--render` prints the title, format, duration, RMS and peak level. Exit
codes: 0 on success, 1 on an error, 2 for bad arguments, 3 if the rendered
audio is silent.

```sh
retro-music-player ~/Music/RetroTracks/turrican.mod
retro-music-player --render theme.mid --out theme.wav --soundfont builtin
retro-music-player --render tune.xm --out tune.wav --seconds 30
retro-music-player --list-sources
```

## Questions and problems

**MIDI sounds like a chiptune.** That is the built-in SoundFont, which is
generated from simple waveforms so that MIDI works with no downloads. For
sampled instruments use **Download GM SoundFont** in Settings or point the
player at your own `.sf2`.

**Amiga modules sound too wide on headphones.** Original Amiga hardware
panned channels hard left and right. Lower **Stereo** to somewhere between
30 % and 50 %.

**A module sounds harsher or duller than I remember.** Change **Filter**.
*Default* emulates the Amiga's output for `.mod` files; *None* is raw
sample-and-hold; *Sinc* is the smoothest.

**"No sound" bar at the top.** No audio output device could be opened, or it
was unplugged. Fix the device and press **Retry audio**.

**Mirsoft shows an error and 0 tracks.** mirsoft.info did not accept
connections when this version was developed (last checked 2026-12-26) and the
library could only be tested against saved copies of its pages. A refresh
shows "Reading Mirsoft game MIDIs (page 1)" for about 15 seconds and then
gives up with a connection timeout. If the site is reachable from your network
it should index; if not, the other libraries are unaffected. See
[SOURCES.md](SOURCES.md#2-mirsoft-world-of-game-music-c64128).

**Tiny Music says "not imported".** The collection is one bundle of roughly
750 MB, not individual files. Press **Import…** to download and unpack it
into `~/Music/RetroTracks/Tiny Music`. Its inner RAR archive needs `bsdtar`,
`tar`, `unrar`, `7z` or `unar`; macOS and Windows already have a suitable
`tar`.

**A library shows "showing the cached catalog".** The site could not be
reached or its page layout changed. You are seeing the last successful
index; tracks you already streamed still play from the cache.

**The app says the configuration file could not be loaded.** `libraries.json`
has a syntax or validation error. The message says what is wrong. Fix the
file and press **Retry**, or choose **Reset to defaults (keep a backup)**;
your old file is kept next to it as `libraries.json.bak`.

**Where are my files?**

| What | Where |
|---|---|
| Saved tracks | `~/Music/RetroTracks/<game or collection>/` (configurable) |
| Config | See [CONFIGURATION.md](CONFIGURATION.md#where-the-file-lives) |
| Stream cache and catalog | The per-OS cache directory, or the folder set in Settings |
| Downloaded SoundFont | `soundfonts/` in the per-OS data directory |

**Does it send anything about me anywhere?** No. It requests listing pages
and files from the configured sites with a generic user agent. There is no
telemetry or update check.
