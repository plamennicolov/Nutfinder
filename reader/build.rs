//! Compiles the C++ layers over OpenCASCADE and openNURBS. OCCT_ROOT is the folder that OpenCASCADE was installed to.

use std::env;
use std::path::PathBuf;

const LIBRARIES: [&str; 22] = [
    "TKDESTEP", "TKDEIGES", "TKDEGLTF", "TKRWMesh", "TKXCAF", "TKXSBase", "TKDE", "TKVCAF", "TKCAF", "TKLCAF", "TKCDF",
    "TKMesh", "TKShHealing", "TKTopAlgo", "TKGeomAlgo", "TKBRep", "TKGeomBase", "TKG3d", "TKG2d", "TKV3d", "TKMath",
    "TKernel",
];

fn main() {
    println!("cargo:rerun-if-changed=cpp");
    let mut rhino = cc::Build::new();
    rhino.cpp(true).std("c++20").file("cpp/rhino.cpp").warnings(false).define("ON_CMAKE_BUILD", None);
    rhino.include(env::var_os("DEP_OPENNURBS_ROOT").unwrap());
    if rhino.get_compiler().is_like_msvc() {
        rhino.flag("/EHsc").define("NOMINMAX", None).define("WIN64", None).define("UNICODE", None).define("_UNICODE", None);
    }
    rhino.compile("rhino");
    println!("cargo:rerun-if-env-changed=OCCT_ROOT");
    let root = PathBuf::from(env::var_os("OCCT_ROOT").expect("OCCT_ROOT must name the folder with OpenCASCADE"));
    let headers = root.join("include").join("opencascade");
    let mut build = cc::Build::new();
    build.cpp(true).std("c++17").file("cpp/exact.cpp").warnings(false);
    if build.get_compiler().is_like_msvc() {
        build.include(headers).flag("/EHsc").define("NOMINMAX", None).define("_USE_MATH_DEFINES", None);
    } else {
        build.flag("-isystem").flag(headers.to_str().unwrap());
    }
    let check = env::var_os("CARGO_FEATURE_CHECK").is_some();
    if check {
        build.define("NF_CHECK", None);
    }
    build.compile("exact");
    println!("cargo:rustc-link-search=native={}", root.join("lib").display());
    for name in LIBRARIES {
        println!("cargo:rustc-link-lib=dylib={name}");
    }
    if check {
        println!("cargo:rustc-link-lib=dylib=TKPrim");
    }
    if env::var("CARGO_CFG_UNIX").is_ok() {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", root.join("lib").display());
    }
}
