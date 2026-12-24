//! Builds the vendored libopenmpt as a static library.
//!
//! This mirrors the `LIBOPENMPT_CXX_SOURCES` / `LIBOPENMPT_C_SOURCES` lists
//! of libopenmpt's own Makefile with every optional system dependency
//! switched off (`NO_ZLIB`, `NO_MPG123`, `NO_OGG`, `NO_VORBIS`), which makes
//! it fall back to the bundled miniz / minimp3 / stb_vorbis. The only build
//! requirement is therefore a C++17 compiler.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Directories whose `*.cpp` files make up libopenmpt (relative to the
/// vendored root). Keep in sync with the Makefile when updating the vendor
/// drop.
const CXX_DIRS: &[&str] = &[
    "src/openmpt/all",
    "src/openmpt/base",
    "src/openmpt/logging",
    "src/openmpt/random",
    "common",
    "src/openmpt/fileformat_base",
    "src/openmpt/soundbase",
    "src/openmpt/soundfile_data",
    "soundlib",
    "soundlib/plugins",
    "soundlib/plugins/dmo",
    "sounddsp",
    "libopenmpt",
];

const C_SOURCES: &[&str] = &[
    "include/miniz/miniz.c",
    "include/minimp3/minimp3.c",
    "include/stb_vorbis/stb_vorbis.c",
];

fn cpp_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("vendored libopenmpt is incomplete: {}: {e}", dir.display()))
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|ext| ext == "cpp"))
        .collect();
    files.sort();
    files
}

/// Settings shared by the C and the C++ half.
fn base_build(root: &Path, target_os: &str) -> cc::Build {
    let mut build = cc::Build::new();
    build
        .include(root)
        .include(root.join("src"))
        .include(root.join("common"))
        .include(root.join("include"))
        .include(root.join("build/svn_version"))
        .define("LIBOPENMPT_BUILD", None)
        .define("MPT_WITH_MINIZ", None)
        .define("MPT_WITH_MINIMP3", None)
        .define("MPT_WITH_STBVORBIS", None)
        .define("STB_VORBIS_NO_PULLDATA_API", None)
        .define("STB_VORBIS_NO_STDIO", None)
        // Third-party code: its warnings are not actionable here.
        .warnings(false)
        .extra_warnings(false);

    // An unoptimised mixer cannot keep up with real time, so the decoder is
    // always optimised, even in debug builds of the rest of the workspace.
    let opt = env::var("OPT_LEVEL").unwrap_or_default();
    if !matches!(opt.as_str(), "2" | "3" | "s" | "z") {
        build.opt_level(2);
    }
    build.debug(false);

    if target_os == "windows" {
        build
            .define("NOMINMAX", None)
            .define("UNICODE", None)
            .define("_UNICODE", None)
            .define("_CRT_SECURE_NO_WARNINGS", None);
    }
    build
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest_dir.join("vendor/libopenmpt");
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=vendor/libopenmpt");

    // C++ first: on GNU ld the library that *uses* symbols has to come
    // before the one that provides them.
    let mut cxx = base_build(&root, &target_os);
    cxx.cpp(true).std("c++17");
    if target_env == "msvc" {
        cxx.flag("/bigobj").flag("/utf-8").flag("/EHsc");
    } else {
        cxx.flag_if_supported("-fexceptions")
            .flag_if_supported("-frtti")
            .flag_if_supported("-fvisibility=hidden")
            .flag_if_supported("-pthread");
    }
    for dir in CXX_DIRS {
        cxx.files(cpp_files(&root.join(dir)));
    }
    cxx.compile("openmpt");

    let mut c = base_build(&root, &target_os);
    if target_env != "msvc" {
        c.flag_if_supported("-fvisibility=hidden");
    }
    for file in C_SOURCES {
        c.file(root.join(file));
    }
    c.compile("openmpt_deps");

    match target_os.as_str() {
        "windows" => {
            for lib in ["ole32", "rpcrt4", "user32"] {
                println!("cargo:rustc-link-lib=dylib={lib}");
            }
        }
        "macos" | "ios" => {}
        _ => {
            println!("cargo:rustc-link-lib=dylib=pthread");
            println!("cargo:rustc-link-lib=dylib=m");
        }
    }
}
