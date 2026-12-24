# Vendored third-party code

Everything here is built by `../build.rs`; nothing needs to be installed on
the build machine beyond a C++17 compiler.

## libopenmpt 0.8.11

* Source: `libopenmpt-0.8.11+release.makefile.tar.gz` from
  <https://lib.openmpt.org/libopenmpt/download/>
* License: BSD 3-Clause (`libopenmpt/LICENSE`)
* Plays MOD, XM, IT, S3M and several dozen other module formats.

Kept from the release tarball: `common/`, `soundlib/`, `sounddsp/`, `src/`,
`libopenmpt/` (library sources and headers only), `build/svn_version/` and
the bundled fallback decoders `include/miniz`, `include/minimp3` and
`include/stb_vorbis` (each with its own license notice: MIT, CC0 and
MIT/public domain respectively).

Removed, because the library build does not use them: `openmpt123/`,
`examples/`, `test/`, `doc/`, `contrib/`, `bin/`, the build system
(`Makefile`, `build/make`, ...), player plugins and language bindings under
`libopenmpt/`, the unit-test sources (`src/mpt/**/tests`, `src/mpt/test`,
`src/mpt/main`) and `src/openmpt/soundfile_write`. No file that was kept is
modified.

### Updating

1. Unpack the new `+release.makefile` tarball.
2. Replace the directories listed above (apply the same removals).
3. Compare the `LIBOPENMPT_CXX_SOURCES` / `LIBOPENMPT_C_SOURCES` section of
   the new `Makefile` with `CXX_DIRS` / `C_SOURCES` in `build.rs`.
4. `cargo test -p retro-tracker`.

## HivelyTracker replayer

`hivelytracker/LICENSE` (BSD 3-Clause, Copyright (c) 2006-2018 Pete Gordon)
covers `src/hvl/replay.rs`, which is a Rust port of `hvl2wav/replay.c` from
<https://github.com/pete-gordon/hivelytracker> (commit `f393ca7`). No C code
from that project is compiled. The port exists because AHX/HVL files are
downloaded from the internet and the C replayer does not bounds-check what it
reads from the file; its output was verified bit-for-bit against the C
replayer (built with `-ffp-contract=off`) on real AHX and HVL tunes.
