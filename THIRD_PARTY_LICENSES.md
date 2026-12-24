# Third-party licences

Retro Music Player itself is licensed under the [Apache License 2.0](LICENSE).
This file lists what it is built from and what it can download at your
request. Nothing below is incompatible with distributing the player under
Apache-2.0; the points that need care are called out in
[Things to know](#things-to-know).

## Vendored source (compiled into the binary)

| Component | Version | Licence | Where | Notes |
|---|---|---|---|---|
| libopenmpt | 0.8.11 | BSD-3-Clause | `crates/retro-tracker/vendor/libopenmpt/` | Official `+release.makefile` tarball, trimmed; no kept file is modified. Licence: `vendor/libopenmpt/LICENSE`. |
| miniz | bundled with libopenmpt | MIT | `vendor/libopenmpt/include/miniz/` | Used instead of system zlib. |
| minimp3 | bundled with libopenmpt | CC0-1.0 | `vendor/libopenmpt/include/minimp3/` | Used instead of mpg123 (MP3-compressed samples in MO3 modules). |
| stb_vorbis | bundled with libopenmpt | MIT or public domain (dual) | `vendor/libopenmpt/include/stb_vorbis/` | Used instead of libogg/libvorbis. The licence text is at the end of `stb_vorbis.c`. |
| HivelyTracker replayer | commit `f393ca7` | BSD-3-Clause | `crates/retro-tracker/src/hvl/replay.rs` | A Rust **port** of `hvl2wav/replay.c`, Copyright (c) 2006-2018 Pete Gordon. No C from that project is compiled. Licence: `crates/retro-tracker/vendor/hivelytracker/LICENSE`. |

BSD-3-Clause requires the copyright notice and licence text to accompany
binary distributions. The packaging scripts should ship `NOTICE`, this file,
and the two licence files named above next to the executable.

## Rust crates

The workspace resolves to roughly 410 third-party crates across all
platforms (most are platform-specific windowing/audio bindings pulled in by
`eframe` and `cpal`; any single target links a subset). The table groups them
by SPDX expression as reported by `cargo metadata`.

| Licence expression | Count | Examples |
|---|---:|---|
| `MIT OR Apache-2.0` (incl. `Apache-2.0 OR MIT`, `MIT/Apache-2.0`) | ~230 | serde, serde_json, regex, url, base64, sha2, zip, cc, directories, tempfile, egui, eframe, egui_extras |
| `MIT` | ~75 | rustysynth, rusqlite, ureq, delharc, rfd, lexopt, alsa-sys |
| `Unicode-3.0` | 18 | the `icu_*` crates used by `url`/`idna` |
| `Zlib OR Apache-2.0 OR MIT` (and permutations) | ~20 | bytemuck, glow, the `objc2-*` crates |
| `Apache-2.0` | 12 | cpal, winit, glutin |
| `Zlib` | 3 | foldhash, slotmap, zlib-rs |
| `ISC` | 3 | rustls-webpki, untrusted, libloading |
| `Unlicense` / `Unlicense OR MIT` | 4 | midly, memchr, aho-corasick |
| `BSL-1.0` | 2 | clipboard-win, error-code (Windows only) |
| `BSD-3-Clause` (alone or as an option) | 5 | subtle, moxcms, num_enum |
| `Apache-2.0 OR ISC OR MIT` | 1 | rustls |
| `ISC AND (Apache-2.0 OR ISC) ...` | 2 | aws-lc-rs, aws-lc-sys (TLS crypto backend; includes OpenSSL-derived code under Apache-2.0/ISC/MIT/BSD-3-Clause) |
| `Apache-2.0 AND ISC` | 1 | ring |
| `CDLA-Permissive-2.0` | 1 | webpki-roots (Mozilla's CA certificate list as data) |
| `MPL-2.0` | 1 | option-ext (via `directories`) |
| `(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0` | 1 | epaint_default_fonts (the fonts egui embeds) |
| `Apache-2.0 OR GPL-2.0-only` | 1 | self_cell (used under Apache-2.0) |
| `MIT OR Apache-2.0 OR LGPL-2.1-or-later` | 1 | r-efi (used under MIT/Apache-2.0) |

Direct dependencies and what they are for:

| Crate | Licence | Used by | Purpose |
|---|---|---|---|
| cpal | Apache-2.0 | retro-audio | Audio output (CoreAudio / ALSA / WASAPI) |
| cc | MIT OR Apache-2.0 | retro-tracker (build) | Compiles vendored libopenmpt |
| rustysynth | MIT | retro-midi | SoundFont synthesizer |
| midly | Unlicense | retro-midi | MIDI file parser |
| ureq (+ rustls) | MIT OR Apache-2.0 | retro-library | HTTP client |
| rusqlite (bundled SQLite) | MIT (SQLite: public domain) | retro-library | Catalog cache |
| delharc | MIT | retro-library | `.lha` / `.lzh` extraction |
| zip | MIT | retro-library | `.zip` extraction |
| serde, serde_json | MIT OR Apache-2.0 | retro-library | Config file |
| regex, url, base64, sha2, directories | MIT OR Apache-2.0 | retro-library | Parsing, URLs, cache keys, per-OS paths |
| eframe / egui, egui_extras | MIT OR Apache-2.0 | app | GUI |
| rfd | MIT | app | Native file dialogs |
| lexopt | MIT | app | Command-line parsing |

To regenerate the full list:

```sh
cargo metadata --format-version 1 \
  | python3 -c 'import json,sys; [print(p["name"], p["version"], p.get("license")) for p in json.load(sys.stdin)["packages"] if p["source"]]'
```

`cargo install cargo-license` or `cargo-about` gives the same data with nicer
output if you already use them.

## Fonts embedded by the GUI toolkit

egui's default fonts (`epaint_default_fonts`) are compiled into the binary:
Ubuntu Light (Ubuntu Font Licence 1.0), Hack (MIT), Noto Emoji and
emoji-icon-font (OFL-1.1 / MIT). The Ubuntu Font Licence and OFL permit
embedding in an application.

## Generated at run time (not third-party)

The built-in "Retro Chip GM" SoundFont is synthesised by
`crates/retro-midi/src/builtin_sf2.rs` from mathematical waveforms. It
contains no sampled material from anyone else and is covered by the project's
Apache-2.0 licence.

## Downloaded on request (never shipped)

### GeneralUser GS SoundFont

`settings.soundfont_url` defaults to
`https://github.com/mrbumpy409/GeneralUser-GS/raw/main/GeneralUser-GS.sf2`
(GeneralUser GS by S. Christian Collins, about 31 MB). It is fetched only
when you press the fetch button in Settings; it is not in this repository and
is not part of any package built by the scripts here.

Its licence (`documentation/LICENSE.txt` in the upstream repository,
"GeneralUser GS v2.0.3, License v2.0") says, in summary:

* It may be used "without restriction for your own music creation, private or
  commercial", and "Please feel free to use it in your software projects, and
  to modify the SoundFont bank or its packaging to suit your needs." Bundling
  and redistribution are therefore permitted.
* The author states he "cannot be 100% sure where all of the samples
  originated", though none came from commercial sample products, and notes
  that this "may concern you if you intend to use GeneralUser GS in a
  commercial software product".
* "If you plan to feature GeneralUser GS on your own website, please do not
  link directly to my download files. Either link to my website, or provide
  your own local copy instead."

It is a custom permissive licence, not an OSI/SPDX one.

### Music

The player ships no music. Tracks fetched from VGMusic, Mirsoft, Aminet, The
Mod Archive or the Tiny Music collection belong to their authors and are
subject to each site's terms. See [docs/SOURCES.md](docs/SOURCES.md).

## Things to know

1. **GeneralUser GS direct link.** The default `soundfont_url` points at the
   file in the author's GitHub repository. The licence's request about not
   linking directly to download files is phrased for websites, and GitHub
   (not the author's server) carries the traffic, but a maintainer who wants
   to follow the spirit of it strictly can mirror the file (which the licence
   allows) and change the default URL. The sample-provenance caveat is the
   author's own and applies to anyone bundling the font commercially.
2. **MPL-2.0 (`option-ext`).** File-level copyleft. It is used unmodified as
   a normal dependency, which MPL-2.0 permits in an Apache-2.0 program; if
   you ever modify that crate's source, the modified files stay MPL-2.0.
3. **No GPL/LGPL code is linked.** Crates offering GPL or LGPL as one option
   (`self_cell`, `r-efi`) are used under their permissive alternative.
   TimGM6mb, a smaller GM SoundFont, was deliberately not chosen as the
   default because it is GPL-2.0.
4. **Attribution in binaries.** BSD-3-Clause (libopenmpt, HivelyTracker,
   `subtle`), MIT and ISC all require their notices to accompany binary
   distributions.
