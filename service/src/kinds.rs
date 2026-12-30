//! The kinds of files in the gallery.

use std::path::Path;

/// The names of the kinds for the interface and the search, and the endings of their files
pub const KINDS: [(&str, &[&str]); 17] = [
    ("step", &["step", "stp"]),
    ("iges", &["igs", "iges"]),
    ("brep", &["brep", "brp"]),
    ("stl", &["stl"]),
    ("3mf", &["3mf"]),
    ("obj", &["obj"]),
    ("ply", &["ply"]),
    ("revo", &["rvproj", "revox"]),
    ("solidworks", &["sldprt", "sldasm", "slddrw", "sldblk"]),
    ("fusion", &["f3d", "f3z"]),
    ("solidcraft", &["sc", "scprt", "scasm", "solidcraft"]),
    ("freecad", &["fcstd"]),
    ("inventor", &["ipt", "iam"]),
    ("rhino", &["3dm"]),
    ("blend", &["blend"]),
    ("dxf", &["dxf"]),
    ("pdf", &["pdf"]),
];

/// The ending of a file in lower case, without the dot
pub fn ending(path: &str) -> String {
    Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

pub fn endings(kind: &str) -> &'static [&'static str] {
    KINDS.iter().find(|(name, _)| *name == kind).map_or(&[], |(_, endings)| endings)
}

pub fn kind_of(ending: &str) -> Option<&'static str> {
    KINDS.iter().find(|(_, endings)| endings.contains(&ending)).map(|(name, _)| *name)
}

pub fn is_known(ending: &str) -> bool {
    kind_of(ending).is_some()
}

/// Scans in projects of Revo Metro and Revo Scan. These come from their project, see revo.rs
pub fn is_scan(ending: &str) -> bool {
    endings("revo").contains(&ending)
}

/// Flat files, with pages
pub fn is_sheet(ending: &str) -> bool {
    matches!(ending, "dxf" | "pdf")
}

/// Files that take long to open. Their 3D copies are made ahead
pub fn is_slow(ending: &str) -> bool {
    !is_sheet(ending) && !is_scan(ending) && !matches!(ending, "stl" | "obj" | "ply" | "3mf" | "slddrw" | "sldblk")
        && is_known(ending)
}

/// Files with exact shapes that can be saved as a STEP file
pub fn is_convertible(ending: &str) -> bool {
    matches!(ending, "sldprt" | "sldasm" | "ipt" | "iam") || ["iges", "brep", "freecad", "fusion", "solidcraft"].iter().any(|k| endings(k).contains(&ending))
}

/// Files that can hold names of parts
pub fn is_named(ending: &str) -> bool {
    matches!(ending, "step" | "stp" | "f3d" | "f3z" | "3mf" | "sc" | "scprt" | "scasm" | "solidcraft")
}
