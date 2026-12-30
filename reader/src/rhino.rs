//! Rhino files, through openNURBS. See cpp/rhino.cpp for what is taken from them.
//!
//! Surfaces for which the file has no triangles are calculated: they come back as a new Rhino file, which goes through
//! cadmpeg like a SolidWorks part.

use std::ffi::{c_char, c_void, CStr};

use opennurbs as _; // else it is not linked

use crate::cadmpeg::Cadmpeg;
use crate::exact::{together, Document, Exact, Matrix};
use crate::scene::{Color, Rgb, Scene, Shape};

#[repr(C)]
struct Sink {
    context: *mut c_void,
    shape: extern "C" fn(*mut c_void, *const f64, *const f32, usize, *const u32, usize, *const f64, usize, *const u8),
    place: extern "C" fn(*mut c_void, usize, *const f64, i64),
    name: extern "C" fn(*mut c_void, *const c_char),
    bare: extern "C" fn(*mut c_void, *const c_void, usize, i64),
}

extern "C" {
    fn nf_rhino(data: *const u8, size: usize, sink: *const Sink) -> f64;
}

#[derive(Default)]
struct Found {
    scene: Scene,
    /// The edges of each shape
    edges: Vec<Vec<[f64; 6]>>,
    faces: i64,
    names: Vec<String>,
    /// A Rhino file with the surfaces that have no triangles, and how many there are
    bare: Option<(Vec<u8>, i64)>,
}

// SAFETY of the four: nf_rhino passes back the context it got, a `Found` that nobody else uses meanwhile, and pointers to
// as many numbers as it says, which stay there during the call
fn found<'a>(context: *mut c_void) -> &'a mut Found {
    unsafe { &mut *context.cast() }
}

fn list<T: Clone>(data: *const T, count: usize) -> Vec<T> {
    if count == 0 { Vec::new() } else { unsafe { std::slice::from_raw_parts(data, count) }.to_vec() }
}

#[allow(clippy::too_many_arguments)] // C++ calls it
extern "C" fn shape(context: *mut c_void, points: *const f64, normals: *const f32, count: usize, triangles: *const u32,
        triangle_count: usize, lines: *const f64, line_count: usize, color: *const u8) {
    let found = found(context);
    let rgb: Rgb = unsafe { *color.cast() };
    // Black and grey are what Rhino gives everything at first
    let colored = rgb.iter().max().unwrap_or(&0) - rgb.iter().min().unwrap_or(&0) >= 12;
    found.scene.shapes.push(Shape {
        points: list(points.cast(), count),
        normals: list(normals.cast(), count),
        triangles: list(triangles.cast(), triangle_count),
        color: if colored { Color::One(rgb) } else { Color::None },
    });
    found.edges.push(list(lines.cast(), line_count));
}

extern "C" fn place(context: *mut c_void, shape: usize, matrix: *const f64, faces: i64) {
    let found = found(context);
    found.scene.placed.push((shape, unsafe { *matrix.cast::<Matrix>() }));
    found.faces += faces;
}

extern "C" fn name(context: *mut c_void, text: *const c_char) {
    let text = unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned();
    let names = &mut found(context).names;
    if !names.contains(&text) {
        names.push(text);
    }
}

extern "C" fn bare(context: *mut c_void, data: *const c_void, size: usize, faces: i64) {
    found(context).bare = Some((list(data.cast(), size), faces));
}

/// The model, and whether the file says which unit it has. Without one, its numbers are taken as they are
pub fn read(data: &[u8], cadmpeg: &Cadmpeg) -> Result<(Exact, bool), String> {
    let mut found = Found::default();
    let sink = Sink { context: (&raw mut found).cast(), shape, place, name, bare };
    let scale = unsafe { nf_rhino(data.as_ptr(), data.len(), &sink) };
    if scale < 0.0 {
        return Err("The Rhino file could not be read".into());
    }
    let calculated = found.bare.as_ref().and_then(|(file, _)| {
        let step = cadmpeg.step(file, "3dm", 0).ok()?;
        let mut document = Document::new(false).ok()?;
        document.step(&step).ok()?;
        document.finish(cadmpeg.folder).ok()
    });
    let bare = found.bare.as_ref().map_or(0, |b| b.1);
    let missing = calculated.as_ref().map_or(bare, |c| c.missing.max(bare - c.faces));
    if found.scene.placed.is_empty() {
        return match calculated {
            Some(exact) => Ok((Exact { missing, names: found.names, ..exact }, scale > 0.0)),
            None if bare > 0 => Err("The surfaces in this file could not be read".into()),
            None => Err("There is no visible 3D shape in this file".into()),
        };
    }
    let whole = together(found.scene, &found.edges, calculated)?;
    Ok((Exact { faces: found.faces + whole.faces, volume: None, missing, names: found.names, ..whole }, scale > 0.0))
}
