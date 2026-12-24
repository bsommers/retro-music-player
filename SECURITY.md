# Security policy

## Reporting a vulnerability

Please report security problems privately through GitHub's
"Report a vulnerability" button on the
[Security tab](https://github.com/bsommers/retro-music-player/security/advisories/new)
rather than in a public issue. Include the file or URL that triggers the
problem if you can share it, the platform, and the version (`--version`).

This is a volunteer project; expect an acknowledgement within about a week.
Only the latest release is supported with fixes.

## What the player does with untrusted data

The player downloads web pages, archives, modules and MIDI files from
third-party sites and parses them. That is its main attack surface.

| Input | Handling |
|---|---|
| HTML listings | Parsed with regular expressions into plain records. Pages are capped at 8 MB. Only `http`/`https` links are followed. Nothing from a page is executed. |
| Downloads | Size-capped per source (`max_download_mb`, 128 MB for a single track), written through a `.part` file. A download that turns out to be an HTML error page is rejected. |
| Archives (`.lha`, `.zip`) | Member names are never used as output paths; the destination is chosen by the app. One member is capped at 256 MB and listing stops at 100,000 entries. |
| File names | Passed through `sanitize_file_name` before anything is written to the library folder: path components, control characters and reserved Windows names are removed. Existing different files are never overwritten. |
| AHX / HVL modules | Decoded by a memory-safe Rust replayer with a bounds-checked loader, fuzz-style tested against corrupted files. |
| MIDI files | Parsed by `midly` and rendered by `rustysynth`, both safe Rust. |
| MOD / XM / IT / S3M and other modules | Decoded by vendored **libopenmpt 0.8.11, which is C++**. This is the one place where a malformed file reaches native code. libopenmpt is fuzzed upstream and widely deployed, but vulnerabilities in it would apply here; updating the vendored copy is the fix. |
| SoundFonts | Loaded by `rustysynth` (safe Rust). A fetched font is checked for the RIFF `sfbk` header. |
| Tiny Music bundle | The inner RAR is handed to an external extractor already on your system (`bsdtar`, `tar`, `unrar`, `7z`, `unar`), which unpacks into a scratch directory; only regular music files are then moved into the import folder, and symlinks are discarded. The security of that step is that of the extractor. |

## Network behaviour

* The player contacts only the hosts configured in `libraries.json`, the
  hosts those sites' download links point at (for example
  `api.modarchive.org`, Dropbox for the Tiny Music bundle), and
  `settings.soundfont_url` when you ask for a SoundFont.
* It has no telemetry, analytics, crash reporting or update check.
* TLS uses rustls with the bundled Mozilla root store. One default source,
  retrospekt.com.au, is only available over plain `http`; its page and
  anything it links to over `http` could be altered in transit.
* The user agent is `Mozilla/5.0 (compatible; RetroMusicPlayer/<version>)`.
  No personal data is sent.

## Files written

Only under the config directory, the cache directory, the data directory
(`soundfonts/`), `settings.local_library_path`, and a curated collection's
`import_path`. See [docs/CONFIGURATION.md](docs/CONFIGURATION.md) for the
locations per OS.
