//! One CAD file as a thumbnail, basic facts and a GLB model for the 3D view.

use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::cadmpeg::Cadmpeg;
use crate::exact::{Document, Exact, Loaded};
use crate::scene::{self, rounded, Scene, Shape};
use crate::sheets::{Part, Sheet};
use crate::{blender, freecad, fusion, gltf, mesh, outline, picture, render, rhino, scans, solidcraft, threemf};

/// The size of a thumbnail
const SIDE: u32 = 768;
/// Names of the parts in a file, kept for the search
const NAMES: usize = 500;
/// Bytes at the beginning of a BLEND file, with its small picture. Blender reads the rest itself
const BLEND_START: u64 = 1 << 20;
/// Triangles. A PLY file with more of them is a scan, and no part that was drawn
const ROUGH: usize = 100_000;
/// Letters of the reason why only a picture can be shown
const REASON: usize = 300;

#[derive(Deserialize)]
pub struct Request {
    /// The CAD file. It is only ever read, in one go and closed before the work begins
    pub source: PathBuf,
    /// The kind of file, in lower case and without the dot
    pub ext: String,
    /// It belongs to a project of a 3D scanner, and is in millimetres
    #[serde(default)]
    pub scan: bool,
    /// A picture of a scan, to show if the scan cannot be read
    pub preview: Option<PathBuf>,
    /// The program for SolidWorks and Inventor files
    pub cadmpeg: Option<PathBuf>,
    pub blender: Option<PathBuf>,
    /// Only the names of the parts inside, not the shape
    #[serde(default)]
    pub names: bool,
    /// Why the shape is not to be read. It can be known already, for example because it crashed the reader
    pub failed: Option<String>,
    /// Of a PDF file with more pages, they are only counted
    pub most_pages: Option<usize>,
    /// The sizes of the pages of a flat file, and nothing else
    #[serde(default)]
    pub pages: bool,
    /// A part of a flat file as a PNG file, and nothing else
    pub draw: Option<Part>,
    /// The source is a thumbnail to turn counter-clockwise by this many quarters, and nothing else
    pub quarters: Option<usize>,
    /// The file as a STEP file, and nothing else
    #[serde(default)]
    pub step: bool,
    /// Which files to make
    #[serde(default)]
    pub picture: bool,
    #[serde(default)]
    pub model: bool,
}

#[derive(Default)]
pub struct Answer {
    pub facts: Map<String, Value>,
    pub picture: Vec<u8>,
    /// The same in the other styles, see render::Styles: without outlines, and two wireframes. Empty if it has no lines
    pub styles: [Vec<u8>; 3],
    pub model: Vec<u8>,
}

pub fn not_opened(e: &std::io::Error) -> String {
    match e.kind() {
        ErrorKind::NotFound => "The file is no longer there".to_string(),
        _ => format!("The file could not be opened: {e}"),
    }
}

fn beginning(path: &Path, most: u64) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    File::open(path).and_then(|f| f.take(most).read_to_end(&mut data)).map_err(|e| not_opened(&e))?;
    Ok(data)
}

pub fn whole(path: &Path) -> Result<Vec<u8>, String> {
    beginning(path, u64::MAX)
}

/// The file, or as much of it as is needed here
pub fn contents(request: &Request) -> Result<Vec<u8>, String> {
    beginning(&request.source, if request.ext == "blend" { BLEND_START } else { u64::MAX })
}

/// If only a picture stored in the file can be shown, the answer says so
pub fn convert(request: &Request, folder: &Path) -> Result<Answer, String> {
    let ext = request.ext.as_str();
    if Sheet::is_one(ext) {
        return sheet(request);
    }
    let large = if ext == "ply" { scans::thin(&request.source, &scans::LIMITS) } else { Ok(None) };
    let data = match large {
        Ok(Some(scan)) => return thinned(request, scan),
        Ok(None) => contents(request)?,
        Err(_) => Vec::new(),
    };
    let closed = matches!(ext, "slddrw" | "sldblk");
    let reason = if closed {
        "There is no picture stored in this file, and its shape is in a closed format".to_string()
    } else {
        let found = match (&request.failed, large) {
            (Some(reason), _) => Err(reason.clone()),
            (_, Err(reason)) => Err(reason),
            _ => shape(request, &data, folder),
        };
        match found {
            Ok(answer) => return Ok(answer),
            // What starts with a small letter is about the inside of the file, and says little alone
            Err(e) if !e.starts_with(|c: char| c.is_lowercase()) => e,
            Err(e) => format!("The file could not be read ({e})"),
        }
    };
    let found = match &request.preview {
        _ if !request.picture => None,
        Some(path) => std::fs::read(path).ok().and_then(|p| picture::png(&p)),
        None => picture::stored(&data, ext),
    };
    let Some(found) = found else { return Err(reason) };
    let found = picture::smaller(found, SIDE);
    let mut facts = Map::from_iter([("picture_only".to_string(), json!(true))]);
    if !closed && ext != "3mf" { // there, it is a file for a printer, which has no shape
        facts.insert("reason".into(), json!(reason.chars().take(REASON).collect::<String>()));
    }
    let picture = picture::webp(found.as_raw(), found.width(), found.height())?;
    Ok(Answer { facts, picture, ..Answer::default() })
}

fn sheet(request: &Request) -> Result<Answer, String> {
    let sheet = Sheet::new(contents(request)?, &request.ext)?;
    if request.ext == "pdf" && request.most_pages.is_some_and(|most| sheet.count() > most) {
        let facts = Map::from_iter([("sheet".to_string(), json!(true)), ("pages".to_string(), json!(sheet.count()))]);
        return Ok(Answer { facts, ..Answer::default() });
    }
    let picture = if request.picture {
        picture::webp(sheet.thumbnail(SIDE)?.as_raw(), SIDE, SIDE)?
    } else {
        Vec::new()
    };
    Ok(Answer { facts: sheet.facts()?, picture, ..Answer::default() })
}

/// A scan that is too large to show whole
fn thinned(request: &Request, scan: scans::Thin) -> Result<Answer, String> {
    let mut facts = Map::new();
    facts.insert("size".into(), json!(scan.size.map(rounded)));
    facts.insert("unit".into(), json!(request.scan.then_some("mm")));
    facts.insert("parts".into(), json!(1));
    facts.insert("triangles".into(), json!(scan.triangles));
    if scan.triangles == 0 {
        facts.insert("points".into(), json!(scan.points));
    }
    facts.insert("thinned".into(), json!(true));
    let mut scene = Scene { scan: true, ..Scene::default() };
    scene.add(scan.shape);
    let model = if request.model { scene.glb() } else { Vec::new() };
    let parts = scene.parts(1.0);
    facts.insert("outline".into(), json!(outline::points(&parts)));
    let (picture, styles) = thumbnail(request, &parts, None, true)?;
    Ok(Answer { facts, picture, styles, model })
}

fn shape(request: &Request, data: &[u8], folder: &Path) -> Result<Answer, String> {
    match request.ext.as_str() {
        "stl" => triangles(request, mesh::stl(data)?, None),
        "obj" => triangles(request, mesh::obj(data)?, None),
        "ply" => {
            let mut scene = mesh::ply(data)?;
            scene.scan = request.scan || scene.shapes.iter().all(|s| {
                s.triangles.is_empty() || s.triangles.len() > ROUGH && !s.normals.is_empty()
            });
            triangles(request, scene, request.scan.then_some("mm"))
        }
        "glb" => Ok(Answer { facts: facts(&gltf::read(data)?.parts(1.0), None)?, ..Answer::default() }),
        "3mf" => threemf::read(data).and_then(|(scene, unit)| triangles(request, scene, Some(unit))),
        "blend" => {
            let (glb, found) = blender::export(request.blender.as_deref(), &request.source, folder)?;
            let parts = gltf::read(&glb)?.parts(if found.real_units { 1000.0 * found.scale } else { 1.0 });
            let mut facts = facts(&parts, found.real_units.then_some("mm"))?;
            facts.extend(scene::volume(&parts).map(|v| ("volume".to_string(), json!(rounded(v)))));
            let (picture, styles) = thumbnail(request, &parts, None, false)?;
            Ok(Answer { facts, picture, styles, model: glb })
        }
        _ => {
            let (exact, unit) = exact(request, data, folder)?;
            let parts = gltf::read(&exact.glb)?.parts(1000.0); // glTF is in metres
            let mut facts = facts(&parts, unit.then_some("mm"))?;
            let mut add = |name: &str, value: Value| facts.insert(name.into(), value);
            if exact.faces > 0 {
                add("faces", json!(exact.faces));
            }
            if exact.missing > 0 {
                add("missing_faces", json!(exact.missing));
            }
            if exact.links > 0 {
                add("missing_links", json!(exact.links));
            }
            if exact.cuts {
                add("missing_cuts", json!(true));
            }
            if !exact.names.is_empty() {
                add("names", json!(&exact.names[..exact.names.len().min(NAMES)]));
            }
            let volume = if exact.faces > 0 { exact.volume } else { scene::volume(&parts) };
            if let Some(volume) = volume.filter(|v| v.is_finite() && *v != 0.0) {
                add("volume", json!(rounded(volume)));
            }
            let lines = (!exact.lines.is_empty()).then_some(&exact.lines[..]);
            let (picture, styles) = thumbnail(request, &parts, lines, false)?;
            Ok(Answer { facts, picture, styles, model: exact.glb })
        }
    }
}

/// The exact shape in a file, if it is of a kind that has one. `names`: with those of the parts, for a STEP file
fn load(request: &Request, data: &[u8], folder: &Path, names: bool) -> Result<Loaded, String> {
    let mut document = Document::new(names)?;
    match request.ext.as_str() {
        "step" | "stp" => document.step(data)?,
        "igs" | "iges" => document.iges(data, folder)?,
        "brep" | "brp" => document.brep(data)?,
        "fcstd" => return freecad::read(data, document),
        "sc" | "scprt" | "scasm" | "solidcraft" => return solidcraft::read(data, document),
        "f3d" | "f3z" => {
            let found = fusion::step(data)?;
            document.step(found.data.as_bytes())?;
            return Ok(Loaded { missing: found.missing as i64, links: found.links, ..Loaded::new(document) });
        }
        "sldprt" | "sldasm" | "ipt" | "iam" => {
            let cadmpeg = Cadmpeg { program: request.cadmpeg.as_deref(), folder };
            return cadmpeg.read(data, &request.ext, &request.source, document);
        }
        ext => return Err(format!("Unsupported file type {ext}")),
    }
    Ok(Loaded::new(document))
}

/// Also says if the size is known: only a Rhino file can have no unit
fn exact(request: &Request, data: &[u8], folder: &Path) -> Result<(Exact, bool), String> {
    if request.ext == "3dm" {
        return rhino::read(data, &Cadmpeg { program: request.cadmpeg.as_deref(), folder });
    }
    Ok((load(request, data, folder, false)?.finish(folder)?, true))
}

/// The file as a STEP file, which is read again and compared with what was in the file. It is the model of the answer, and
/// the facts say what is wrong with it. Never the STEP file that cadmpeg writes: that one can be broken without a word
pub fn step(request: &Request, folder: &Path) -> Result<Answer, String> {
    let loaded = load(request, &whole(&request.source)?, folder, true)?;
    let mut document = loaded.document.ok_or("This file holds only triangles, which cannot become exact surfaces")?;
    document.only_surfaces()?;
    let before = document.measure()?;
    let name = request.source.file_stem().unwrap_or_default().to_string_lossy();
    let model = document.write(&name)?;
    drop(document); // a large one leaves no room for the second
    let mut again = Document::new(false)?;
    let after = again.step(&model).and_then(|()| again.measure()).map_err(|_| "The shape in this file is damaged. A STEP \
        file made from it could not be read again, so nothing was saved")?;
    let facts = json!({
        "solids": after.solids, "surfaces": after.surfaces, "broken": after.broken, "changed": !before.agrees(&after),
        "missing_faces": loaded.missing, "missing_links": loaded.links, "missing_cuts": loaded.cuts,
        "meshes": loaded.meshes.0.placed.len(), "size": after.size().map(rounded), "volume": rounded(after.volume),
    });
    let Value::Object(facts) = facts else { unreachable!() };
    Ok(Answer { facts, model, ..Answer::default() })
}

fn triangles(request: &Request, scene: Scene, unit: Option<&str>) -> Result<Answer, String> {
    let (model, scan) = (if request.model { scene.glb() } else { Vec::new() }, scene.scan);
    let parts = scene.parts(1.0);
    let mut facts = facts(&parts, unit)?;
    facts.extend(scene::volume(&parts).map(|v| ("volume".to_string(), json!(rounded(v)))));
    let (picture, styles) = thumbnail(request, &parts, None, scan)?;
    Ok(Answer { facts, picture, styles, model })
}

fn facts(parts: &[Shape], unit: Option<&str>) -> Result<Map<String, Value>, String> {
    if parts.is_empty() {
        return Err("The file contains no surfaces or points".into());
    }
    let mut facts = scene::facts(parts, unit)?;
    facts.insert("outline".into(), json!(outline::points(parts)));
    Ok(facts)
}

/// The picture, and the same in the other styles
fn thumbnail(request: &Request, parts: &[Shape], edges: Option<&[[f64; 6]]>, scan: bool) -> Result<(Vec<u8>, [Vec<u8>; 3]), String> {
    if !request.picture {
        return Ok(Default::default());
    }
    let made = render::styles(parts, SIDE, edges, scan)?;
    let file = |pixels: &[u8]| if pixels.is_empty() { Ok(Vec::new()) } else { picture::webp(pixels, SIDE, SIDE) };
    Ok((file(&made.lines)?, [file(&made.plain)?, file(&made.wire)?, file(&made.hidden)?]))
}

/// Draw one triangle, to find out if the graphics card works. A broken driver can crash the process
pub fn check() -> Result<Answer, String> {
    let triangle = Shape { points: vec![[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]], triangles: vec![[0, 1, 2]],
        ..Shape::default() };
    render::render(&[triangle], 64, None, false).map(|_| Answer::default())
}
