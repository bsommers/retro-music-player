# The built-in libraries

Retro Music Player ships with six libraries configured in `libraries.json`.
This page says how each one is indexed, what its limits are, and how well it
has been verified against the live site.

The player contains no music. It fetches the listing pages and files you ask
for, caches them on your machine, and plays them. Every track belongs to its
author and to the site that hosts it; each site's own terms apply to what you
download.

## Etiquette built into the client

All network access goes through one HTTP client (`retro-library/src/fetch.rs`):

* **Catalogs are cached.** A source is only contacted when you refresh it or
  run a site search. Browsing and the search bar read the local SQLite
  catalog.
* **Files are cached.** A streamed track or archive is downloaded once and
  reused until the cache limit evicts it.
* **Requests are spaced.** At least 350 ms between requests to the same host.
* **Paging is capped.** `options.max_pages` bounds how many result pages a
  refresh or search will walk (3 for The Mod Archive, 10 for Mirsoft by
  default).
* **Sizes are capped.** 8 MB per HTML page, 128 MB per single track,
  `options.max_download_mb` per archive (64 MB unless set).
* **Identification.** The user agent is
  `Mozilla/5.0 (compatible; RetroMusicPlayer/<version>)`. No personal data is
  sent.
* **Timeouts.** 15 s to connect, 30 s for a response to start, 60 s overall
  for a page and 45 minutes overall for a file download.

If a site cannot be reached or its page no longer parses, the previously
cached catalog is shown, marked stale, with the reason. Only a source that
has never been indexed shows an error instead.

## Status at a glance

| Library | `kind` | Indexed as | Site search | Verified live |
|---|---|---|---|---|
| VGMusic Commodore 64/128 | `midi_directory` | individual `.mid` files | no (local filter) | yes: 317 tracks listed, one streamed |
| Mirsoft World of Game Music | `midi_and_mod_archive` | one zip "album" per game | yes | **no**: host unreachable (connect timeout, re-checked 2026-12-26); tested on archived snapshots only |
| Aminet C64 MIDI Packages | `archive_package` | members of configured packages | yes (music packages) | yes: `C64_MID.lha` indexed, member extracted |
| The Mod Archive | `tracker_archive` | individual modules | yes | yes: 85 tracks for "c64", one streamed |
| Tiny Music | `curated_collection` | local files after import | no | page located; full import not run |
| Local Library Directory | `local_folder` | files on disk | no | n/a |

"Verified live" refers to the `#[ignore]`d smoke tests in
`crates/retro-library/tests/live.rs`, run once from the development machine
in December 2026. Sites change; see [TESTING.md](TESTING.md) for how to
re-run them.

## 1. VGMusic Commodore 64/128

* **Config:** `kind: midi_directory`, `base_url: https://vgmusic.com`,
  `options.start_paths: ["/music/computer/commodore/commodore/"]`.
* **How it is indexed.** The Commodore page is one static HTML table. A row
  with `class="gameheader"` starts a game; each following row is one file
  with a relative `.mid` link, a size in bytes and the sequencer's name. One
  request indexes the whole section. The game becomes the track's
  collection, the sequencer its author.
* **Search.** VGMusic has no search endpoint that this provider uses; the
  search bar filters the cached listing.
* **Limits.** Only the pages listed in `start_paths` are read. Add other
  VGMusic directory paths to index other platforms.

## 2. Mirsoft World of Game Music (C64/128)

* **Config:** `kind: midi_and_mod_archive`, `base_url: https://mirsoft.info`,
  `options.platform_id: 18` (Commodore 64/128), `max_pages: 10`,
  `max_download_mb: 64`.
* **How it is indexed.** Two listings are read, `gamemids-archive.php` and
  `gamemods-archive.php`, filtered with `id_platform=18`, 50 rows per page.
  Each row is a *game*, not a tune: title, composer, size and a download link
  to a zip of that game's files. Entries are therefore stored as archive
  "albums". Expanding one downloads its zip and lists the MIDIs or modules
  inside.
* **Download tokens.** The download link's `data` parameter is base64 of a
  PHP-serialised pair: the entry id and the time the page was rendered. The
  provider stores the entry id and rebuilds the token with the current time
  when a download is requested.
* **Search.** The site's free-text field is used for site search, still
  restricted to the configured platform.
* **Status: not verified against the live server.** The host has been
  unreachable from the development machine every time it was tried. The last
  check, on 2026-12-26: `mirsoft.info` and `www.mirsoft.info` resolve to one
  address, which accepts no TCP connection on port 80 or 443 and does not
  answer ping, so `http://` and `https://` both end in a connect timeout
  while other sites answer normally. No HTTP status, redirect or page was
  ever received, so there is no live markup to compare the parser with. The
  Wayback Machine holds a capture of the listing from June 2026, so the site
  may be up for other networks or at other times.
* **What is tested.** The parser, pager and token code were written from, and
  are tested against, archived snapshots of the real pages (saved as
  `fixtures/mirsoft_gamemids.html` and `mirsoft_gamemods.html`). Listing with
  the platform filter, the rebuilt download token and the contents of a real
  zip have never run end to end against mirsoft.info.
* **What you see when it is unreachable.** A refresh shows "Reading Mirsoft
  game MIDIs (page 1)" for the 15 s connect timeout, then stops: the first
  network failure ends the refresh without asking for the second listing.
  The library is marked **error** (hover for the reason, `timeout: connect`)
  with 0 tracks, or **cached** if an earlier refresh succeeded. Nothing is
  retried until the next start or a manual refresh, and the other libraries
  are unaffected. `mirsoft_lists_c64_archives_and_expands_one` in
  `tests/live.rs` is the check to re-run when the site answers.

## 3. Aminet C64 MIDI Packages

* **Config:** `kind: archive_package`, `base_url: https://aminet.net`,
  `options.packages: ["mods/misc/C64_MID.lha"]`, `max_download_mb: 64`.
* **Where the package really is.** `C64_MID.lha` lives at
  `https://aminet.net/mods/misc/C64_MID.lha` (directory `mods/misc`, not
  `mods/midi`). It is 81 KB and holds nine `.mid` files compressed with
  `-lh5-`.
* **How it is indexed.** On refresh each configured package is downloaded
  into the file cache and its playable members are listed (`.lha`/`.lzh` via
  the `delharc` crate, `.zip` via `zip`). Each member becomes a track that
  refers back to the archive; playing one extracts just that member.
* **Search.** Aminet's `search?query=` is used for site search. Results are
  kept only when the package is under `mods/`, since the rest of Aminet is
  not music. Search hits are archive entries; expand one to see its tracks.
* **Limits.** Aminet modules packed with Amiga-only crunchers inside the
  archive are not decrunched; only members with a recognised music extension
  are listed.

## 4. The Mod Archive

* **Config:** `kind: tracker_archive`, `base_url: https://modarchive.org`,
  `options.search_query: "c64"`, `max_pages: 3`.
* **How it is indexed.** The Mod Archive cannot be listed without a query,
  so a refresh runs the configured `search_query` through the site's HTML
  search (`index.php?request=search&query=...&search_type=filename_or_songtitle`),
  40 results per page, up to `max_pages` pages. No API key is used. Each
  result gives the module id, file name, format and song title; the download
  is `https://api.modarchive.org/downloads.php?moduleid=<id>`, which serves
  the raw module.
* **Search.** Site search sends your query to the same endpoint and merges
  the results into the cached catalog.
* **Limits.** With the defaults a refresh indexes at most 120 modules for
  "c64". Raise `max_pages` or change `search_query` to widen it, keeping in
  mind that every page is a request to a volunteer-run site.

## 5. Tiny Music Curated Tracker Collection

* **Config:** `kind: curated_collection`,
  `base_url: http://retrospekt.com.au`, `options.collection_hint: "tiny-music"`,
  `import_path: "~/Music/RetroTracks/Tiny Music"`, `max_download_mb: 1536`.
* **What is actually there.** retrospekt.com.au is an http-only WordPress
  site. Tiny Music is a blog post whose only download is a Dropbox shared
  folder. Requested as a direct download it is one zip of about 746 MB that
  wraps a 731 MB RAR of roughly 1,000 modules, plus a Windows player. There
  are no per-file links, so the collection cannot be indexed or streamed
  track by track.
* **How it works in the player.**
  1. Anything already in the import folder is indexed as local tracks.
  2. If the collection page had direct links to music files or
     `.zip`/`.lha` archives, those would be indexed as remote tracks (this
     path exists for other collections published that way).
  3. Otherwise a refresh reports that the collection has not been imported
     and names the bundle. Importing is a separate, explicit action: it
     downloads the bundle, unpacks the music files into the import folder
     under sanitised names, ignores everything else, and indexes the folder.
* **The RAR needs an external tool.** The outer zip is read natively. For the
  inner RAR the importer tries `bsdtar`, `tar`, `unrar`, `7z`, `7zz` and
  `unar` in that order. macOS and Windows 10/11 ship a `tar` that reads RAR;
  on Linux install `libarchive-tools` (bsdtar), `unrar`, `7zip` or `unar`.
  Without one, the import stops with instructions and leaves the RAR in the
  import folder so you can extract it by hand and refresh.
* **Automatic refresh.** This is the only source flagged as heavy
  (`LibrarySource::is_heavy`), meaning a front end should not refresh or
  import it unprompted.
* **Status.** The collection page was found and the bundle link resolved
  from the live site. The import itself is tested only with a small mocked
  zip-in-zip bundle; a full 746 MB import has not been run. macOS `tar` was
  confirmed by hand to list the real RAR.

## 6. Local Library Directory

* **Config:** `kind: local_folder`, `path: "~/Music/RetroTracks"`.
* **How it is indexed.** A recursive scan for files with a supported
  extension (or an Amiga-style prefix such as `mod.songname`). Hidden entries
  and symlinked directories are skipped; depth is limited to 16 levels and
  the scan stops at 200,000 files. The folder is created if missing.
* **Saving.** "Save to library" writes to `settings.local_library_path`
  under a sub-folder named after the track's game or collection. With the
  defaults that is the same folder this source scans, so saved tracks appear
  here after a refresh.

## Adding your own

Any of the six kinds can be instantiated again with a different URL or
folder. [CONFIGURATION.md](CONFIGURATION.md#adding-a-source) has an example
for each. The scraping kinds are written for the sites above: a
`midi_directory` works for other VGMusic sections, an `archive_package` for
any Aminet package path, a `tracker_archive` for other Mod Archive queries.
A different site with different markup needs a new provider in
`crates/retro-library/src/sources/`.
