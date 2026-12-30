//! Exact shapes through OpenCASCADE, as a GLB model with its real edges.

use std::ffi::{c_char, CStr, CString};
use std::fs::File;
use std::path::Path;

use crate::glb;
use crate::gltf;
use crate::scene::{moved, Scene};

/// Three rows of four numbers: a turn and, in the last column, a move in millimetres
pub type Matrix = [f64; 12];

#[repr(C)]
struct Facts {
    faces: i64,
    missing: i64,
    volume: f64,
    lines: *const f64,
    segments: usize,
}

#[repr(C)]
struct Raw {
    _private: [u8; 0],
}

// See cpp/exact.cpp
extern "C" {
    fn nf_take_output() -> isize;
    fn nf_quiet();
    fn nf_new() -> *mut Raw;
    fn nf_free(document: *mut Raw);
    fn nf_error(document: *const Raw) -> *const c_char;
    fn nf_step(document: *mut Raw, data: *const u8, size: usize) -> bool;
    fn nf_iges(document: *mut Raw, path: *const c_char) -> bool;
    fn nf_brep(document: *mut Raw, data: *const u8, size: usize) -> bool;
    fn nf_part(document: *mut Raw, data: *const u8, size: usize) -> i64;
    fn nf_component(document: *mut Raw, part: i64, matrix: *const f64) -> bool;
    fn nf_keep(document: *mut Raw, data: *const u8, size: usize) -> i64;
    fn nf_place(document: *mut Raw, shape: i64, matrix: *const f64, colors: *const u8, count: usize) -> bool;
    fn nf_finish(document: *mut Raw, path: *const c_char, facts: *mut Facts) -> bool;
}

#[derive(Debug, Default)]
pub struct Exact {
    /// Triangles and edges, in metres
    pub glb: Vec<u8>,
    /// Faces of the CAD model, not triangles
    pub faces: i64,
    /// Faces that could not be turned into triangles
    pub missing: i64,
    /// In cubic millimetres. None if any part is an open surface
    pub volume: Option<f64>,
    /// Edges as pairs of points, in millimetres
    pub lines: Vec<[f64; 6]>,
    /// Of the parts, where they were read
    pub names: Vec<String>,
    /// Parts that are in other files, which were not found
    pub links: usize,
}

/// A model that is being put together. Every error is a text for the person using the app
pub struct Document(*mut Raw);

// SAFETY of all calls below: the document was made by nf_new and lives until it is dropped; data and length belong
// together; and the C++ side keeps no pointer after a call
impl Document {
    pub fn new() -> Result<Self, String> {
        let raw = unsafe {
            nf_quiet();
            nf_new()
        };
        if raw.is_null() {
            Err("OpenCASCADE could not start".into())
        } else {
            Ok(Self(raw))
        }
    }

    fn check(&self, fine: bool) -> Result<(), String> {
        if fine {
            return Ok(());
        }
        Err(unsafe { CStr::from_ptr(nf_error(self.0)) }.to_string_lossy().into_owned())
    }

    fn number(&self, found: i64) -> Result<i64, String> {
        self.check(found >= 0).map(|()| found)
    }

    pub fn step(&mut self, data: &[u8]) -> Result<(), String> {
        self.check(unsafe { nf_step(self.0, data.as_ptr(), data.len()) })
    }

    pub fn brep(&mut self, data: &[u8]) -> Result<(), String> {
        self.check(unsafe { nf_brep(self.0, data.as_ptr(), data.len()) })
    }

    /// OpenCASCADE can only read a file here, so it gets a copy in the work folder
    pub fn iges(&mut self, data: &[u8], folder: &Path) -> Result<(), String> {
        let copy = folder.join("model.igs");
        std::fs::write(&copy, data).map_err(|e| e.to_string())?;
        let path = c_path(&copy)?;
        let fine = unsafe { nf_iges(self.0, path.as_ptr()) };
        let _ = std::fs::remove_file(copy);
        self.check(fine)
    }

    /// Read a STEP file that is one part of an assembly. Returns its number, for `component`
    pub fn part(&mut self, data: &[u8]) -> Result<i64, String> {
        self.number(unsafe { nf_part(self.0, data.as_ptr(), data.len()) })
    }

    pub fn component(&mut self, part: i64, place: &Matrix) -> Result<(), String> {
        self.check(unsafe { nf_component(self.0, part, place.as_ptr()) })
    }

    /// Read a shape in OpenCASCADE's own format without showing it yet. Returns its number, for `place`
    pub fn keep(&mut self, data: &[u8]) -> Result<i64, String> {
        self.number(unsafe { nf_keep(self.0, data.as_ptr(), data.len()) })
    }

    /// `colors`: of its faces, or one for the whole shape, or none
    pub fn place(&mut self, shape: i64, place: Option<&Matrix>, colors: &[[u8; 3]]) -> Result<(), String> {
        let matrix = place.map_or(std::ptr::null(), |m| m.as_ptr());
        self.check(unsafe { nf_place(self.0, shape, matrix, colors.as_ptr().cast(), colors.len()) })
    }

    /// Make the triangles. OpenCASCADE writes them to a file: `folder` is the reader's own work folder
    pub fn finish(self, folder: &Path) -> Result<Exact, String> {
        let out = folder.join("model.glb");
        let path = c_path(&out)?;
        let mut facts = Facts { faces: 0, missing: 0, volume: f64::NAN, lines: std::ptr::null(), segments: 0 };
        let fine = unsafe { nf_finish(self.0, path.as_ptr(), &mut facts) };
        let model = std::fs::read(&out);
        let _ = std::fs::remove_file(out);
        self.check(fine)?;
        let lines = if facts.segments == 0 {
            Vec::new()
        } else {
            // nf_finish left this many segments of six numbers there, and the document still exists
            unsafe { std::slice::from_raw_parts(facts.lines.cast::<[f64; 6]>(), facts.segments) }.to_vec()
        };
        Ok(Exact {
            glb: glb::with_lines(&model.map_err(|e| e.to_string())?, &lines)?,
            faces: facts.faces,
            missing: facts.missing,
            volume: (!facts.volume.is_nan()).then_some(facts.volume),
            lines,
            ..Exact::default()
        })
    }
}

impl Drop for Document {
    fn drop(&mut self) {
        unsafe { nf_free(self.0) }
    }
}

/// Shapes that are only triangles, in millimetres, together with an exact model. `edges` are those of each shape
pub fn together(mut scene: Scene, edges: &[Vec<[f64; 6]>], solid: Option<Exact>) -> Result<Exact, String> {
    let mut lines = Vec::new();
    for (shape, place) in &mut scene.placed {
        lines.extend(edges[*shape].iter().map(|e| {
            let [a, b] = [[e[0], e[1], e[2]], [e[3], e[4], e[5]]].map(|p| moved(place, &p));
            [a[0], a[1], a[2], b[0], b[1], b[2]]
        }));
        *place = place.map(|v| v / 1000.0); // glTF is in metres
    }
    let Some(solid) = solid else {
        return Ok(Exact { glb: glb::with_lines(&scene.glb(), &lines)?, lines, ..Exact::default() });
    };
    let more = gltf::read(&solid.glb)?;
    let first = scene.shapes.len();
    scene.shapes.extend(more.shapes);
    scene.placed.extend(more.placed.into_iter().map(|(shape, place)| (first + shape, place)));
    lines.extend_from_slice(&solid.lines);
    Ok(Exact { glb: glb::with_lines(&scene.glb(), &lines)?, lines, volume: None, ..solid })
}

/// The standard output for the answers. Whatever OpenCASCADE prints goes to the error output from now on
pub fn take_output() -> Option<File> {
    let real = unsafe { nf_take_output() };
    if real == -1 {
        return None;
    }
    // Nobody else knows this handle, so the file may own it
    #[cfg(windows)]
    return Some(unsafe { std::os::windows::io::FromRawHandle::from_raw_handle(real as _) });
    #[cfg(not(windows))]
    return Some(unsafe { std::os::fd::FromRawFd::from_raw_fd(real as _) });
}

fn c_path(path: &Path) -> Result<CString, String> {
    let text = path.to_str().ok_or("The path of the work folder is not readable")?;
    CString::new(text).map_err(|e| e.to_string())
}

#[cfg(all(test, feature = "check"))]
mod tests {
    use super::*;

    extern "C" {
        fn nf_check_repair() -> *const c_char;
    }

    #[test]
    fn faces_that_the_mesher_leaves_out_are_repaired() {
        let wrong = unsafe { nf_check_repair() };
        assert!(wrong.is_null(), "{}", unsafe { CStr::from_ptr(wrong) }.to_string_lossy());
    }
}
