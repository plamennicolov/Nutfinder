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
    fn nf_new(names: bool) -> *mut Raw;
    fn nf_free(document: *mut Raw);
    fn nf_error(document: *const Raw) -> *const c_char;
    fn nf_step(document: *mut Raw, data: *const u8, size: usize) -> bool;
    fn nf_iges(document: *mut Raw, path: *const c_char) -> bool;
    fn nf_brep(document: *mut Raw, data: *const u8, size: usize) -> bool;
    fn nf_part(document: *mut Raw, data: *const u8, size: usize) -> i64;
    fn nf_component(document: *mut Raw, part: i64, matrix: *const f64) -> bool;
    fn nf_keep(document: *mut Raw, data: *const u8, size: usize) -> i64;
    fn nf_place(document: *mut Raw, shape: i64, matrix: *const f64, colors: *const u8, count: usize, name: *const c_char)
        -> bool;
    fn nf_finish(document: *mut Raw, path: *const c_char, facts: *mut Facts) -> bool;
    fn nf_surfaces(document: *mut Raw) -> bool;
    fn nf_measure(document: *mut Raw, out: *mut Measure) -> bool;
    fn nf_write(document: *mut Raw, name: *const c_char, data: *mut *const u8, size: *mut usize) -> bool;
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
    /// Holes, cuts or welds made in the assembly itself are missing
    pub cuts: bool,
}

/// What tells whether two models are the same, however they are stored
#[repr(C)]
#[derive(Debug, Default)]
pub struct Measure {
    pub solids: i64,
    /// Open ones, which belong to no solid
    pub surfaces: i64,
    /// Of the CAD model, in all copies of a part
    pub faces: i64,
    /// Solids that are not closed, or whose faces do not fit together
    pub broken: i64,
    /// Of the solids, in cubic millimetres
    pub volume: f64,
    pub area: f64,
    pub low: [f64; 3],
    pub high: [f64; 3],
}

impl Measure {
    pub fn size(&self) -> [f64; 3] {
        std::array::from_fn(|i| self.high[i] - self.low[i])
    }

    /// Whether size, place, volume, surface and number of bodies agree. Some faces are cut in two or joined on the way,
    /// so these may differ
    pub fn agrees(&self, other: &Self) -> bool {
        let near = |a: f64, b: f64, share: f64| (a - b).abs() <= 1e-3 + share * a.abs().max(b.abs());
        let longest = self.size().into_iter().fold(0.0, f64::max);
        let corners = self.low.iter().chain(&self.high).zip(other.low.iter().chain(&other.high));
        // A face can be cut in two when it is read again, and the area of odd ones is not exact
        self.solids == other.solids && self.surfaces == other.surfaces && near(self.volume, other.volume, 1e-4)
            && near(self.area, other.area, 1e-3) && corners.into_iter().all(|(a, b)| (a - b).abs() <= 1e-3 + 1e-4 * longest)
    }
}

/// A model that is being put together. Every error is a text for the person using the app
pub struct Document(*mut Raw);

// SAFETY of all calls below: the document was made by nf_new and lives until it is dropped; data and length belong
// together; and the C++ side keeps no pointer after a call
impl Document {
    /// `names`: whether the parts keep their names, which only a STEP file needs
    pub fn new(names: bool) -> Result<Self, String> {
        let raw = unsafe {
            nf_quiet();
            nf_new(names)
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
    pub fn place(&mut self, shape: i64, place: Option<&Matrix>, colors: &[[u8; 3]], name: &str) -> Result<(), String> {
        let (matrix, name) = (place.map_or(std::ptr::null(), |m| m.as_ptr()), c_name(name));
        self.check(unsafe { nf_place(self.0, shape, matrix, colors.as_ptr().cast(), colors.len(), name.as_ptr()) })
    }

    /// Leave out points and edges that belong to no surface
    pub fn only_surfaces(&mut self) -> Result<(), String> {
        let fine = unsafe { nf_surfaces(self.0) };
        self.check(fine)
    }

    pub fn measure(&mut self) -> Result<Measure, String> {
        let mut out = Measure::default();
        let fine = unsafe { nf_measure(self.0, &mut out) };
        self.check(fine).map(|()| out)
    }

    /// The model as a STEP file. `name`: of the whole
    pub fn write(&mut self, name: &str) -> Result<Vec<u8>, String> {
        let (name, mut data, mut size) = (c_name(name), std::ptr::null(), 0);
        let fine = unsafe { nf_write(self.0, name.as_ptr(), &mut data, &mut size) };
        self.check(fine)?;
        // nf_write left this many bytes there, and the document still exists
        Ok(unsafe { std::slice::from_raw_parts(data, size) }.to_vec())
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

/// A file as it was read, before anything is made of it
#[derive(Default)]
pub struct Loaded {
    /// None if there are only triangles
    pub document: Option<Document>,
    /// Bodies that are only triangles, in millimetres, and the edges of each shape
    pub meshes: (Scene, Vec<Vec<[f64; 6]>>),
    /// Faces that could not be read
    pub missing: i64,
    /// Of the parts, where they were read
    pub names: Vec<String>,
    /// Parts that are in other files, which were not found
    pub links: usize,
    /// Holes, cuts or welds made in the assembly itself are missing
    pub cuts: bool,
}

impl Loaded {
    pub fn new(document: Document) -> Self {
        Self { document: Some(document), ..Self::default() }
    }

    /// Triangles and edges, for the 3D view
    pub fn finish(self, folder: &Path) -> Result<Exact, String> {
        let solid = self.document.map(|d| d.finish(folder)).transpose()?;
        let (scene, edges) = self.meshes;
        let found = if scene.placed.is_empty() { solid.unwrap_or_default() } else { together(scene, &edges, solid)? };
        Ok(Exact { missing: found.missing + self.missing, names: self.names, links: self.links, cuts: self.cuts, ..found })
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

/// Without the zeros, which end a text in C
fn c_name(name: &str) -> CString {
    CString::new(name.replace('\0', "")).unwrap_or_default()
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
