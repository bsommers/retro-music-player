# Configuration: `libraries.json`

Everything the player knows about its libraries, SoundFont, cache and
playback defaults is in one JSON file. It is created with the defaults on
first run, loaded at startup, and rewritten when you change settings in the
app. You can also edit it by hand and reload it from the Settings window
without restarting.

## Where the file lives

| OS | Default path |
|---|---|
| macOS | `~/Library/Application Support/RetroMusicPlayer/libraries.json` |
| Linux | `~/.config/retromusicplayer/libraries.json` (or `$XDG_CONFIG_HOME/retromusicplayer/`) |
| Windows | `%APPDATA%\RetroMusicPlayer\config\libraries.json` |

Pass `--config <path>` on the command line to use a different file.

Related directories (not configurable unless noted):

| Purpose | macOS | Linux | Windows |
|---|---|---|---|
| Cache (`catalog.sqlite`, `files/`); override with `settings.cache_dir` | `~/Library/Caches/RetroMusicPlayer` | `~/.cache/retromusicplayer` | `%LOCALAPPDATA%\RetroMusicPlayer\cache` |
| Fetched SoundFonts (`soundfonts/`) | `~/Library/Application Support/RetroMusicPlayer` | `~/.local/share/retromusicplayer` | `%APPDATA%\RetroMusicPlayer\data` |

## How the file is handled

* **Validation.** The file is validated on load and before every save. All
  problems are reported together, each naming the library or setting at
  fault.
* **A broken file is never overwritten.** If `libraries.json` exists but does
  not parse or validate, the app reports the error and leaves the file
  exactly as it is. Regenerating the defaults is an explicit action and keeps
  your old file next to the new one as `libraries.json.bak` (`.bak.2`, ... if
  that exists).
* **Atomic saves.** Saving writes a temporary file, syncs it and renames it
  over the old one, so a crash cannot leave a half-written config.
* **Unknown or missing fields.** Every field has a default, so a partial file
  is valid. Option fields that are unset are not written back.
* **Paths.** A leading `~` expands to your home directory in every path
  field.

## The default file

This is exactly what a fresh install writes:

```json
{
  "version": 1,
  "settings": {
    "soundfont_path": null,
    "soundfont_url": "https://github.com/mrbumpy409/GeneralUser-GS/raw/main/GeneralUser-GS.sf2",
    "cache_dir": null,
    "cache_limit_mb": 1024,
    "local_library_path": "~/Music/RetroTracks",
    "playback": {
      "volume": 0.8,
      "loop": false,
      "stereo_separation": 100,
      "interpolation": "default"
    }
  },
  "libraries": [
    {
      "id": "vgmusic-c64",
      "name": "VGMusic Commodore 64/128",
      "kind": "midi_directory",
      "base_url": "https://vgmusic.com",
      "description": "Fan-sequenced MIDI files of classic C64/128 game soundtracks.",
      "enabled": true,
      "options": {
        "start_paths": [
          "/music/computer/commodore/commodore/"
        ]
      }
    },
    {
      "id": "mirsoft-c64",
      "name": "Mirsoft World of Game Music (C64/128)",
      "kind": "midi_and_mod_archive",
      "base_url": "https://mirsoft.info",
      "description": "Searchable archive of C64 game MIDIs and tracker modules.",
      "enabled": true,
      "options": {
        "platform_id": 18,
        "max_pages": 10,
        "max_download_mb": 64
      }
    },
    {
      "id": "aminet-c64-midi",
      "name": "Aminet C64 MIDI Packages",
      "kind": "archive_package",
      "base_url": "https://aminet.net",
      "description": "Classic Amiga-era C64 MIDI bundles.",
      "enabled": true,
      "options": {
        "packages": [
          "mods/misc/C64_MID.lha"
        ],
        "max_download_mb": 64
      }
    },
    {
      "id": "modarchive",
      "name": "The Mod Archive",
      "kind": "tracker_archive",
      "base_url": "https://modarchive.org",
      "description": "Primary repository for .mod, .xm, .it, .s3m, and .ahx tracker modules and C64 SID covers.",
      "enabled": true,
      "options": {
        "search_query": "c64",
        "max_pages": 3
      }
    },
    {
      "id": "tiny-music",
      "name": "Tiny Music Curated Tracker Collection",
      "kind": "curated_collection",
      "base_url": "http://retrospekt.com.au",
      "description": "Curated highlights across MOD, XM, IT, and S3M formats.",
      "enabled": true,
      "options": {
        "collection_hint": "tiny-music",
        "import_path": "~/Music/RetroTracks/Tiny Music",
        "max_download_mb": 1536
      }
    },
    {
      "id": "local",
      "name": "Local Library Directory",
      "kind": "local_folder",
      "path": "~/Music/RetroTracks",
      "description": "Tracks saved on this computer.",
      "enabled": true
    }
  ]
}
```

## Top level

| Field | Type | Default | Meaning |
|---|---|---|---|
| `version` | integer | `1` | Schema version. A file with a higher version than the build understands is rejected, not half-read. |
| `settings` | object | see below | Application settings. |
| `libraries` | array | the six above | Library sources, shown in this order. |

## `settings`

| Field | Type | Default | Valid values | Meaning |
|---|---|---|---|---|
| `soundfont_path` | string or `null` | `null` | a path, `"builtin"`, or `null` | SoundFont (`.sf2`) used for MIDI. `null` means automatic: use a previously fetched font if there is one, otherwise the built-in font. The special value `"builtin"` always uses the built-in font, even when a fetched one exists. |
| `soundfont_url` | string | GeneralUser GS URL | `http(s)` URL, or empty | Where the "fetch SoundFont" action downloads from. |
| `cache_dir` | string or `null` | `null` | a path, or `null` | Directory for the catalog database and streamed files. `null` selects the per-OS cache directory. |
| `cache_limit_mb` | integer | `1024` | 16 to 1048576 | Upper bound for streamed files. Least-recently-used files are deleted to stay under it. |
| `local_library_path` | string | `~/Music/RetroTracks` | non-empty path | Where "save to library" puts files. Created if missing. |
| `playback` | object | see below | | Playback defaults applied at startup. |

### `settings.playback`

| Field | Type | Default | Valid values | Meaning |
|---|---|---|---|---|
| `volume` | number | `0.8` | 0.0 to 1.0 | Output volume. |
| `loop` | boolean | `false` | | Loop the current track instead of ending. |
| `stereo_separation` | integer | `100` | 0 to 200 | 0 is mono, 100 is as authored, 200 is the widest. For Amiga modules 100 is already the hard left/right split of the original hardware; values around 30 to 50 are easier on headphones. |
| `interpolation` | string | `"default"` | `default`, `nearest`, `linear`, `cubic`, `sinc` | Resampling filter for tracker modules. `default` lets libopenmpt choose per module and keeps its Amiga resampler for `.mod`; `nearest` is the raw, unfiltered sound; `sinc` is the cleanest. Has no effect on MIDI or AHX. |

## `libraries[]`

Fields common to every source:

| Field | Type | Required | Meaning |
|---|---|---|---|
| `id` | string | yes | Unique key. Letters, digits, `-` and `_` only. Cached catalogs are stored under it, so renaming an id discards that source's cache. |
| `name` | string | yes | Display name. |
| `kind` | string | yes | One of the six kinds below. |
| `base_url` | string | remote kinds | Site root (or reference page). Must be `http` or `https` with a host. |
| `path` | string | `local_folder` | Folder to scan. |
| `description` | string | no | Free text shown in the UI. |
| `enabled` | boolean | no (default `true`) | Disabled sources stay in the file but are left out of search and are not refreshed. |
| `options` | object | depends on kind | Per-kind settings, below. |

### `options` by kind

| Option | Type | Used by | Required | Meaning |
|---|---|---|---|---|
| `start_paths` | array of strings | `midi_directory` | yes (at least one) | Listing pages to read, relative to `base_url`. |
| `search_query` | string | `tracker_archive` (required), `midi_and_mod_archive` | see left | The query a plain refresh runs. The Mod Archive cannot be listed without one. |
| `packages` | array of strings | `archive_package` | no, but a refresh needs at least one | Package paths relative to `base_url`, e.g. `mods/misc/C64_MID.lha`. |
| `platform_id` | integer | `midi_and_mod_archive` | no (default 18) | Mirsoft platform id. 18 is Commodore 64/128. |
| `max_pages` | integer, 1 to 500 | paged listings | no (default 3 for `tracker_archive`, 10 for `midi_and_mod_archive`) | Stop after this many result pages. |
| `collection_hint` | string | `curated_collection` | no | Follow the first same-site link whose URL contains this text to find the collection's page. Without it, `base_url` itself is treated as the collection page. |
| `import_path` | string | `curated_collection` | yes | Folder the collection is imported into and indexed from. |
| `max_download_mb` | integer, at least 1 | archive and bundle downloads | no (default 64) | Cap for a single archive or bundle download. |

## Adding a source

You can add sources in the Settings window or by appending objects to
`libraries`. One example per kind follows. The scraping kinds are written for
the specific sites they are named after; see
[SOURCES.md](SOURCES.md) for what each expects.

### `midi_directory`: another VGMusic section

```json
{
  "id": "vgmusic-amiga",
  "name": "VGMusic Amiga",
  "kind": "midi_directory",
  "base_url": "https://vgmusic.com",
  "description": "Amiga game MIDIs.",
  "enabled": true,
  "options": { "start_paths": ["/music/computer/commodore/amiga/"] }
}
```

Several pages can be listed in `start_paths`; each is one request per
refresh. The page must use VGMusic's table layout (game header rows followed
by rows with a `.mid` link).

### `midi_and_mod_archive`: another Mirsoft platform

```json
{
  "id": "mirsoft-amiga",
  "name": "Mirsoft World of Game Music (Amiga)",
  "kind": "midi_and_mod_archive",
  "base_url": "https://mirsoft.info",
  "enabled": true,
  "options": { "platform_id": 1, "max_pages": 5, "max_download_mb": 64 }
}
```

`platform_id` is the value of `id_platform` in the site's own listing URLs
when you pick a platform there; 18 is the only id confirmed by this project,
so check the number for any other platform (the `1` above is a placeholder
for illustration).

### `archive_package`: more Aminet packages

```json
{
  "id": "aminet-picks",
  "name": "Aminet picks",
  "kind": "archive_package",
  "base_url": "https://aminet.net",
  "enabled": true,
  "options": {
    "packages": ["mods/misc/C64_MID.lha", "mods/misc/SomeOtherPack.lha"],
    "max_download_mb": 32
  }
}
```

Each package path is the part of the Aminet URL after the host. `.lha`,
`.lzh` and `.zip` are understood. To discover packages, use site search on an
Aminet source in the app and expand a result.

### `tracker_archive`: a different Mod Archive query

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

Each page is 40 results and one request.

### `curated_collection`: a page that links to music

```json
{
  "id": "my-collection",
  "name": "A collection page",
  "kind": "curated_collection",
  "base_url": "https://example.org/music",
  "enabled": true,
  "options": {
    "import_path": "~/Music/RetroTracks/My Collection",
    "max_download_mb": 512
  }
}
```

Direct links on the page to playable files or to `.zip`/`.lha` archives are
indexed as remote tracks and albums. If the page only links to a shared
folder (Dropbox is understood), the collection has to be imported as one
bundle into `import_path`. Anything already in `import_path` is indexed as
local tracks.

### `local_folder`: another folder on disk

```json
{
  "id": "old-mods",
  "name": "Old module collection",
  "kind": "local_folder",
  "path": "~/Music/Modules",
  "enabled": true
}
```

The folder is scanned recursively (16 levels, hidden entries and symlinked
directories skipped) and created if it does not exist.

## SoundFonts

MIDI needs a SoundFont. The player resolves one in this order:

1. If `settings.soundfont_path` is `"builtin"`: the built-in font, always.
2. The file at `settings.soundfont_path`, if set and it exists.
3. The newest `.sf2` previously fetched into the data directory's
   `soundfonts/` folder.
4. The built-in "Retro Chip GM" font, generated in memory: pulse, saw,
   triangle and noise voices for all 128 General MIDI programs plus a drum
   kit. It needs no file and no download.

If the selected file turns out not to be a valid SoundFont, the app shows a
warning and plays with the built-in font.

To use realistic instruments, either set `soundfont_path` to any `.sf2` you
have, or use the fetch action in Settings, which downloads `soundfont_url`
(by default GeneralUser GS, about 31 MB), checks that it is a SoundFont, and
uses it from then on (with `soundfont_path` left at `null`). To go back to
the chip sound, set `soundfont_path` to `"builtin"`, or choose "Always the
built-in chip-style SoundFont" in Settings, which writes the same value.

Only uncompressed SoundFont 2 (`.sf2`) files are supported; `.sf3` is
rejected with an error. See
[THIRD_PARTY_LICENSES.md](../THIRD_PARTY_LICENSES.md#generaluser-gs-soundfont)
for GeneralUser GS's licence.

## Cache

Two things are cached under the cache directory:

* `catalog.sqlite`: the track listings of every source, with the time of the
  last successful refresh and the last error. This is what search reads and
  what is shown, marked stale, when a site is unreachable. It is small and is
  not subject to `cache_limit_mb`. Removing a source from the config removes
  its rows.
* `files/`: tracks and archives downloaded for streaming. After each
  download the least-recently-used files are deleted until the total is under
  `cache_limit_mb`. Settings shows the current usage and can clear it.

Files you save to the library, and imported collections, live in your music
folder and are never evicted.

## Validation errors

| Message | Cause |
|---|---|
| `config version N is newer than this build understands (1)` | The file was written by a newer version. |
| `library #N has no id` | Empty `id`. |
| `library id 'x' may only contain letters, digits, '-' and '_'` | Invalid characters in `id`. |
| `library id 'x' is used more than once` | Duplicate `id`. |
| `library 'x' has no name` | Empty `name`. |
| `library 'x' needs 'base_url'` (or `'path'`, `'options.start_paths'`, `'options.search_query'`, `'options.import_path'`) | A field required for that kind is missing. |
| `library 'x': '...' is not a usable URL (...)` | Not `http`/`https`, or no host. |
| `setting '...': ...` | A setting or option is out of range (`cache_limit_mb`, `playback.volume`, `playback.stereo_separation`, `playback.interpolation`, `options.max_pages`, `options.max_download_mb`, ...). |
