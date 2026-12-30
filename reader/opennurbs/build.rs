//! Compiles openNURBS, the free library of Rhino's makers. OPENNURBS_ROOT is the folder with its source.

use std::path::{Path, PathBuf};
use std::{env, fs};

/// The files of openNURBS that only include others, or need OpenGL
const LEFT_OUT: [&str; 5] = [
    "opennurbs_gl.cpp", "opennurbs_precompiledheader.cpp", "opennurbs_unicode_cp932.cpp", "opennurbs_unicode_cp949.cpp",
    "opennurbs_userdata_obsolete.cpp",
];

fn sources(folder: &Path, ending: &str) -> Vec<PathBuf> {
    let files = fs::read_dir(folder).unwrap_or_else(|e| panic!("{}: {e}", folder.display()));
    let mut out: Vec<PathBuf> = files.map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == ending))
        .collect();
    out.sort();
    out
}

fn main() {
    println!("cargo:rerun-if-env-changed=OPENNURBS_ROOT");
    let root = PathBuf::from(env::var_os("OPENNURBS_ROOT").expect("OPENNURBS_ROOT must name the source of openNURBS"));
    let windows = env::var("CARGO_CFG_WINDOWS").is_ok();
    let base = || {
        let mut build = cc::Build::new();
        // With it, the library for a debug build exceeds the 4 GB that lib.exe of Microsoft can write
        build.debug(false);
        build.warnings(false).extra_warnings(false).define("Z_PREFIX", None).define("MY_ZCALLOC", None);
        build
    };
    println!("cargo:root={}", root.display());
    let mut library = base();
    library.cpp(true).std("c++20").include(&root).define("ON_CMAKE_BUILD", None);
    library.define("ON_COMPILING_OPENNURBS", None).define("OPENNURBS_EXPORTS", None);
    if windows {
        // Else the names of its files, with the folder on this PC, stay in the program
        library.flag(format!("/d1trimfile:{}\\", root.display()));
        library.define("WIN64", None).define("UNICODE", None).define("_UNICODE", None).flag("/EHsc").flag("/bigobj");
    }
    library.files(sources(&root, "cpp").into_iter().filter(|p| !LEFT_OUT.iter().any(|n| p.ends_with(n))));
    if windows {
        library.compile("opennurbs");
        for name in ["shlwapi", "usp10", "rpcrt4", "ole32", "gdi32", "user32", "advapi32", "shell32"] {
            println!("cargo:rustc-link-lib={name}");
        }
    } else { // Windows has these two itself
        library.include(root.join("freetype263/include")).include(root.join("android_uuid")).compile("opennurbs");
        let fonts = root.join("freetype263");
        let list = fs::read_to_string(fonts.join("CMakeLists.txt")).unwrap();
        base().include(fonts.join("include")).define("FT2_BUILD_LIBRARY", None)
            .files(list.lines().map(str::trim).filter(|l| l.starts_with("src/")).map(|l| fonts.join(l))).compile("fonts");
        let parts = ["copy", "gen_uuid", "isnull", "pack", "parse", "unpack", "unparse", "uuid_time"];
        base().files(parts.map(|n| root.join("android_uuid").join(n).with_extension("c"))).compile("identifiers");
    }
    // The gz files are for reading files, which is not needed
    let packing = sources(&root.join("zlib"), "c").into_iter()
        .filter(|p| !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("gz")));
    base().files(packing).compile("nurbszlib");
}
