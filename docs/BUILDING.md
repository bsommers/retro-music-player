# Building and packaging

Retro Music Player is a Rust workspace. Everything it needs to decode audio is
compiled from source in the repository (libopenmpt is vendored and built by
`crates/retro-tracker/build.rs`), so there is no cmake step and no system audio
library to install beyond what your OS needs to open a sound device and a window.

## Prerequisites

| | Rust | C/C++ compiler | Extra packages |
|---|---|---|---|
| **macOS** | stable, via [rustup](https://rustup.rs) | Xcode Command Line Tools (`xcode-select --install`) | none |
| **Linux** | stable, via rustup | GCC or Clang with C++17 | see below |
| **Windows** | stable, via rustup (MSVC toolchain) | Visual Studio Build Tools with "Desktop development with C++" | none |

The workspace declares Rust 1.80 as its minimum; development and CI use current stable.

### Linux packages

Debian / Ubuntu:

```sh
sudo apt-get install build-essential pkg-config libasound2-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
  libx11-dev libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libgl1-mesa-dev libegl1-mesa-dev
```

Fedora:

```sh
sudo dnf install gcc-c++ pkgconf-pkg-config alsa-lib-devel \
  libxkbcommon-devel libxkbcommon-x11-devel wayland-devel \
  libX11-devel libxcb-devel mesa-libGL-devel mesa-libEGL-devel
```

Arch:

```sh
sudo pacman -S --needed base-devel pkgconf alsa-lib \
  libxkbcommon libxkbcommon-x11 wayland libx11 libxcb mesa
```

The ALSA headers and `pkg-config` are required at build time. The windowing and
GL packages are mostly needed at run time; a normal desktop install already has
them. The file-open dialog uses the XDG desktop portal, so a portal backend
(present on GNOME, KDE and most other desktops) is needed for that dialog.

## Build, run, test

```sh
cargo build --release                 # binary: target/release/retro-music-player
cargo run --release                   # launch the app
cargo test --workspace                # full test suite; no network or sound card needed
```

The first build compiles libopenmpt (about 20 seconds on a recent laptop) and
SQLite. Debug builds work, and the decoders are still compiled with
optimisation, so `cargo run` without `--release` is usable for development.

Useful command-line modes:

```sh
retro-music-player --version
retro-music-player song.xm                        # open a file on launch
retro-music-player --render song.mod --out song.wav   # decode to WAV without a window or sound card
```

Tests that talk to the real music sites are marked `#[ignore]`. Run them on
purpose with `cargo test -p retro-library -- --ignored`.

## Packaging

All packages land in `dist/` (git-ignored). None of the scripts needs `sudo`.

### macOS

```sh
scripts/package-macos.sh              # host architecture
scripts/package-macos.sh --universal  # arm64 + x86_64 (needs both rustup targets)
scripts/package-macos.sh --target x86_64-apple-darwin
scripts/package-macos.sh --no-dmg     # only the .app
```

Produces `dist/Retro Music Player.app` and
`dist/retro-music-player-<version>-macos-<arch>.dmg`. The app is ad-hoc signed,
not notarized: on another Mac, Gatekeeper will block the first launch of a
downloaded copy until you right-click the app and choose **Open** (or run
`xattr -dr com.apple.quarantine "/Applications/Retro Music Player.app"`).
Distributing without that step needs a Developer ID signature and notarization.

For a universal build, install both targets first:

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
```

### Linux

```sh
scripts/package-linux.sh
```

Produces `dist/retro-music-player-<version>-linux-<arch>.tar.gz` containing the
binary, a `.desktop` entry, icons and `install.sh`. To install for the current
user:

```sh
tar xzf retro-music-player-*-linux-*.tar.gz
cd retro-music-player-*/
./install.sh              # installs under ~/.local; ./install.sh --uninstall removes it
```

If `appimagetool` is on your `PATH`, the script also writes an AppImage; if not,
it says so and carries on. The binary links against the system glibc, so build
on the oldest distribution you want to support.

### Windows

```powershell
powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1
```

Produces `dist\retro-music-player-<version>-windows-<arch>.zip`, a portable
folder with the `.exe`. Unzip anywhere and run it.

### Icons

`assets/icon.svg`, `.png`, `.icns` and `.ico` are generated from one pixel-grid
description in `scripts/make_icons.py`. Regenerate them with
`scripts/make-icons.sh` (needs [`uv`](https://docs.astral.sh/uv/) or a Python
with Pillow).

## Continuous integration and releases

- `.github/workflows/ci.yml` builds and tests the workspace on Ubuntu, macOS
  and Windows for every push to `main` and every pull request.
- `.github/workflows/release.yml` runs when a `v*` tag is pushed. It runs the
  packaging script on each OS and attaches the results to a GitHub Release:
  a universal `.dmg`, a Linux `.tar.gz` and `.AppImage`, and a Windows `.zip`.
  The Linux job installs a pinned, checksum-verified `appimagetool`.
- The same workflow can be started by hand as a packaging dry run. It builds
  the packages and keeps them as workflow artifacts without publishing.

```sh
gh workflow run release.yml --ref main          # dry run, nothing published
git tag -a v0.1.1 -m "Retro Music Player 0.1.1" && git push origin v0.1.1
```

After a release, update the download links in `site/index.html`, which name
the version.

## What has and has not been verified

Development happened on macOS (Apple silicon). On that machine the workspace
builds, the tests pass, and `scripts/package-macos.sh` (host and `--universal`)
produces an `.app` and `.dmg` whose arm64 and x86_64 binaries both run.

The Linux and Windows build paths, `scripts/package-linux.sh` and
`scripts/package-windows.ps1` were written without a Linux or Windows machine
at hand. They are exercised by CI; treat the CI status on `main` as the source
of truth for those platforms, and expect the first fixes to land there.

## Troubleshooting

**macOS: C++ errors about `std::filesystem` or aligned allocation being
unavailable.** libopenmpt needs a deployment target of at least 10.15. The
packaging script and CI set this; for a plain cargo build targeting Intel, set
it yourself:

```sh
MACOSX_DEPLOYMENT_TARGET=10.15 cargo build --release --target x86_64-apple-darwin
```

**macOS: the linker cannot find the SDK.** Point the toolchain at a complete
SDK with `sudo xcode-select -s /Applications/Xcode.app` or reinstall the
Command Line Tools with `xcode-select --install`.

**Linux: `alsa-sys` fails with "The system library `alsa` required by crate
`alsa-sys` was not found".** Install the ALSA development headers and
`pkg-config` (`libasound2-dev pkg-config` on Debian/Ubuntu, `alsa-lib-devel` on
Fedora, `alsa-lib` on Arch).

**Linux: the app starts but there is no window, or it exits with a GL/EGL
error.** Install your distribution's Mesa GL/EGL and libxkbcommon packages
(listed above). Over SSH or in a container without a display, only the
`--render` mode works.

**Linux: undefined references when linking libopenmpt.** `build.rs` links
`pthread` and `m` and depends on library ordering for GNU ld. This path is
verified only by CI; if it fails on your toolchain, please open an issue with
the linker output.

**Windows: errors compiling the vendored C++.** Use the MSVC Rust toolchain
(`rustup default stable-msvc`) with the Visual Studio C++ Build Tools.
`build.rs` passes `/bigobj /utf-8 /EHsc` and links `ole32`, `rpcrt4` and
`user32`; like the Linux path, these settings are verified only by CI. MinGW is
not a tested configuration.

**No sound device (servers, CI).** The app falls back to a silent engine so the window still works; `--render`
and the test suite never open a device.

**`cargo build --locked` complains that `Cargo.lock` needs updating.** A
dependency was changed without committing the lock file. Run `cargo build` once
without `--locked` and commit the updated `Cargo.lock`.
