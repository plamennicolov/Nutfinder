//! SolidCraft designs, read without SolidCraft.
//!
//! A design is a ZIP archive with the steps that make it (document.json) and, beside them, the finished shapes that
//! SolidCraft calculated from them (cache/model.json and cache/bodies.bin). These are exact: faces on surfaces, bounded
//! by edges on curves. So they become a STEP file here, and nothing has to be calculated again. The format is described
//! in docs/design-container.md and docs/native-brep.md of SolidCraft, https://github.com/tangency-labs/solidcraft.

mod brep;
mod values;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use crate::asm::Vector;
use crate::exact::{self, Document, Exact};
use crate::fusion::Package;
use crate::render;
use crate::scene::{Color, Rgb, Scene, Shape};
use crate::step::{cross, dot, Place, StepFile, HERE};
use brep::{Body, Brep};

type Res<T> = Result<T, String>;
/// As SolidCraft writes it: columns, not rows
type Columns = [[f64; 4]; 4];

const DAMAGED: &str = "The SolidCraft file is damaged";
const OTHER: &str = "This is not a SolidCraft file";
const NO_SHAPE: &str = "SolidCraft did not save the finished shape in this file. Open it in SolidCraft and save it again";
const OLD: &str = "An old version of SolidCraft saved this file. Open it in SolidCraft and save it again";
const EMPTY: &str = "There is no visible 3D shape in this file";
/// SolidCraft itself stops there
const MOST_COPIES: usize = 100_000;
/// Levels of components in components
const DEEPEST: usize = 100;
/// Bytes that the unpacked shapes may have
const MOST: usize = 2 << 30;
/// Properties that say something about a part, for the search
const PROPERTIES: [&str; 5] = ["project", "part_number", "description", "material", "finish"];

// ---- What the archive says ----

#[derive(Default, Deserialize)]
#[serde(default)]
struct Design {
    name: String,
    metadata: Value,
    components: Vec<Component>,
    occurrences: Vec<Occurrence>,
    features: Vec<Feature>,
    /// Steps from here on are not done
    marker: Option<usize>,
    configs: Configs,
    assembly: Assembly,
    body_components: HashMap<String, u64>,
    body_offsets: HashMap<String, Columns>,
    visibility: Visibility,
    browser_groups: Vec<Group>,
    appearances: Appearances,
    materials: HashMap<String, String>,
    user_materials: Vec<Material>,
    links: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct Component {
    #[serde(default)]
    name: String,
    #[serde(default)]
    metadata: Value,
}

/// A component in a place. The same component can be in many
#[derive(Deserialize)]
struct Occurrence {
    id: u64,
    component: u64,
    #[serde(default)]
    parent: u64,
    #[serde(default)]
    name: String,
    transform: Columns,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Feature {
    id: Value,
    component: u64,
    suppressed: bool,
    /// Only a pattern has this list
    occurrences: Value,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Configs {
    suppressed_occurrences: Vec<u64>,
    columns: Vec<Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Assembly {
    poses: Vec<Pose>,
}

/// Where a movable group has one of the components inside it
#[derive(Deserialize)]
struct Pose {
    occurrence: u64,
    #[serde(default)]
    through: Vec<u64>,
    inner: u64,
    transform: Columns,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Visibility {
    hidden_bodies: HashSet<String>,
    hidden_occurrences: Vec<Vec<u64>>,
    hidden_folders: HashSet<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Group {
    id: u64,
    component: u64,
    folder: String,
    parent: Option<u64>,
    /// Names of bodies, and numbers of other groups
    items: Vec<Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Appearances {
    bodies: HashMap<String, Look>,
    components: HashMap<u64, Look>,
    faces: Vec<FaceLook>,
}

#[derive(Clone, Copy, Deserialize)]
struct Look {
    color: Rgb,
}

#[derive(Deserialize)]
struct FaceLook {
    body: String,
    name: String,
    look: Look,
}

#[derive(Deserialize)]
struct Material {
    name: String,
    appearance: Option<Look>,
}

/// cache/model.json
#[derive(Deserialize)]
struct Saved {
    /// Pairs of a start and a length
    slices: Vec<(usize, usize)>,
    /// The first number of each is a slice
    bodies: Vec<Vec<Value>>,
    /// Newer versions pack the shapes, and write here how long they are unpacked
    #[serde(default)]
    unpacked: Value,
    #[serde(default)]
    linked_bodies_left_out: Value,
    model: Model,
}

#[derive(Deserialize)]
struct Model {
    #[serde(default)]
    model_bodies: Vec<ModelBody>,
    #[serde(default)]
    states: Vec<State>,
    #[serde(default)]
    features: Vec<Step>,
    #[serde(default)]
    names: Vec<Names>,
}

#[derive(Deserialize)]
struct ModelBody {
    body: usize,
    #[serde(default)]
    name: String,
    source_name: Option<String>,
    #[serde(default)]
    feature: Value,
    #[serde(default)]
    component: u64,
    #[serde(default)]
    transferred: bool,
    names: Option<usize>,
    imported: Option<Imported>,
}

#[derive(Deserialize)]
struct Imported {
    color: Option<[f64; 3]>,
    #[serde(default)]
    faces: Vec<(String, [f64; 3], f64)>,
}

/// The bodies after a step, as pairs of the first one and how many follow
#[derive(Deserialize)]
struct State {
    #[serde(default)]
    bodies: Vec<(usize, usize)>,
}

#[derive(Deserialize)]
struct Step {
    state: Option<usize>,
    #[serde(default)]
    skipped: bool,
    #[serde(default)]
    errored: Value,
}

#[derive(Deserialize)]
struct Names {
    #[serde(default)]
    faces: Vec<String>,
}

/// One of the shapes
#[derive(Deserialize)]
struct Stored {
    metadata: Looks,
    solid: Brep,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Looks {
    color: Option<[f64; 3]>,
    paint: Option<Paint>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Paint {
    faces: Vec<Painted>,
}

#[derive(Deserialize)]
struct Painted {
    face: usize,
    color: [f64; 3],
}

/// The beginning of a body that is only triangles
#[derive(Deserialize)]
struct MeshHead {
    positions: usize,
    triangles: usize,
    color: Option<[f64; 3]>,
}

// ---- Opening ----

fn package(data: &[u8]) -> Res<Package<'_>> {
    if data.starts_with(b"PK") {
        return Package::new(data).map_err(|_| DAMAGED.into());
    }
    // Before they became archives, and when somebody wants to compare them, designs are only their steps, as text
    let text = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data).trim_ascii_start();
    let names: [&[u8]; 2] = [b"\"solidcraft/", b"\"solvecraft/"]; // the second one is its name in the beginning
    let ours = text.starts_with(b"{") && names.iter().any(|name| memchr::memmem::find(text, name).is_some());
    Err(if ours { NO_SHAPE } else { OTHER }.into())
}

fn json<T: for<'a> Deserialize<'a>>(package: &mut Package, name: &str) -> Res<T> {
    serde_json::from_slice(&package.read(name)?).map_err(|e| format!("{name}: {e}"))
}

/// The packed shapes begin with a list of copies: how many bytes are new, how many come from before, and from how far
fn unpacked(data: &[u8]) -> Option<Vec<u8>> {
    let (length, rest) = data.split_first_chunk()?;
    let (list, mut fresh) = rest.split_at_checked(usize::try_from(u64::from_le_bytes(*length)).ok()?)?;
    let mut list = list.iter();
    let mut out: Vec<u8> = Vec::with_capacity(fresh.len());
    while !list.as_slice().is_empty() {
        let mut number = || {
            let mut value = 0;
            for shift in (0..63).step_by(7) {
                let byte = *list.next()?;
                value |= usize::from(byte & 127) << shift;
                if byte < 128 {
                    return Some(value);
                }
            }
            None
        };
        let (new, again, back) = (number()?, number()?, number()?);
        let (first, others) = fresh.split_at_checked(new)?;
        out.extend(first);
        fresh = others;
        if out.len().checked_add(again)? > MOST {
            return None;
        }
        let start = out.len().checked_sub(back).filter(|_| back > 0 || again == 0)?;
        for i in start..start + again {
            out.push(out[i]); // what is copied can be a part of the copy
        }
    }
    out.extend(fresh);
    Some(out)
}

/// The name that people gave to the parts, and what they wrote about them
pub fn texts(data: &[u8]) -> Res<Vec<String>> {
    let mut package = package(data)?;
    let design: Design = json(&mut package, "document.json")?;
    let mut out = vec![design.name];
    let mut described = |about: &Value| {
        out.extend(PROPERTIES.iter().filter_map(|p| Some(about.get(p)?.as_str()?.to_string())));
    };
    described(&design.metadata);
    design.components.iter().for_each(|c| described(&c.metadata));
    out.extend(design.components.into_iter().map(|c| c.name));
    out.extend(design.occurrences.into_iter().map(|o| o.name));
    if let Ok(saved) = json::<Saved>(&mut package, "cache/model.json") {
        for body in shown(&saved.model) {
            out.push(body.source_name.as_ref().unwrap_or(&body.name).clone());
        }
    }
    Ok(out)
}

/// The bodies after the last step that worked
fn shown(model: &Model) -> Vec<&ModelBody> {
    let failed = |step: &Step| !matches!(step.errored, Value::Null | Value::Bool(false));
    let last = model.features.iter().rev().filter(|s| !s.skipped && !failed(s)).find_map(|s| s.state);
    let Some(state) = last.and_then(|s| model.states.get(s)) else { return Vec::new() };
    state.bodies.iter().filter_map(|&(first, count)| model.model_bodies.get(first..first.checked_add(count)?))
        .flatten().collect()
}

// ---- Places ----

fn rows(m: &Columns) -> Place {
    std::array::from_fn(|r| std::array::from_fn(|c| m[c][r]))
}

fn times(a: &Place, b: &Place) -> Place {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..4).map(|k| a[r][k] * b[k][c]).sum()))
}

/// Whether nothing is stretched or mirrored
fn rigid(m: &Place) -> bool {
    let axis = |c: usize| -> Vector { [m[0][c], m[1][c], m[2][c]] };
    let (x, y, z) = (axis(0), axis(1), axis(2));
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    m.iter().flatten().all(|v| v.is_finite()) && near(dot(x, x), 1.0) && near(dot(y, y), 1.0) && near(dot(x, y), 0.0)
        && cross(x, y).iter().zip(z).all(|(a, b)| near(*a, b))
}

/// A component where it stands: the numbers of the occurrences it is in, from the outside
struct Placed {
    path: Vec<u64>,
    place: Place,
}

impl Design {
    /// Occurrences that a step or a variant of the design switched off
    fn inactive(&self) -> HashSet<u64> {
        let marker = self.marker.unwrap_or(usize::MAX);
        let mut out: HashSet<u64> = self.features.iter().enumerate().filter(|(i, f)| *i >= marker || f.suppressed)
            .filter_map(|(_, f)| f.occurrences.as_array()).flatten().filter_map(Value::as_u64).collect();
        let columns = self.configs.columns.iter().filter_map(|c| c.get("suppress_occurrence")?.as_u64());
        out.extend(columns.filter(|id| self.configs.suppressed_occurrences.contains(id)));
        out
    }

    /// Every component in all its places
    fn placed(&self) -> HashMap<u64, Vec<Placed>> {
        let inactive = self.inactive();
        let mut inside: HashMap<u64, Vec<&Occurrence>> = HashMap::new();
        for each in self.occurrences.iter().filter(|o| !inactive.contains(&o.id)) {
            inside.entry(each.parent).or_default().push(each);
        }
        let mut out: HashMap<u64, Vec<Placed>> = HashMap::new();
        let mut count = 0;
        let mut open = vec![(0, Vec::new(), HERE)];
        while let Some((component, path, place)) = open.pop() {
            count += 1;
            if path.len() < DEEPEST && count < MOST_COPIES {
                for each in inside.get(&component).into_iter().flatten().rev() {
                    let mut path = path.clone();
                    path.push(each.id);
                    let place = times(&place, &rows(self.pose(&path, each)));
                    open.push((each.component, path, place));
                }
            }
            out.entry(component).or_default().push(Placed { path, place });
        }
        out
    }

    fn pose<'a>(&'a self, path: &[u64], each: &'a Occurrence) -> &'a Columns {
        let above = &path[..path.len() - 1];
        let follows = |through: &[u64], path: &[u64]| {
            let mut rest = path.iter();
            through.iter().all(|id| rest.any(|p| p == id))
        };
        for (i, id) in above.iter().enumerate() {
            let fitting = self.assembly.poses.iter()
                .filter(|p| p.occurrence == *id && p.inner == each.id && follows(&p.through, &above[i + 1..]));
            if let Some(pose) = fitting.max_by_key(|p| p.through.len()) {
                return &pose.transform;
            }
        }
        &each.transform
    }

    /// The component that a body belongs to
    fn owner(&self, body: &ModelBody) -> u64 {
        if body.transferred || body.source_name.is_some() {
            return body.component;
        }
        let made = || self.features.iter().find(|f| f.id == body.feature).map(|f| f.component);
        self.body_components.get(&body.name).copied().or_else(made).unwrap_or(0)
    }

    // ---- What is visible ----

    /// The way to the first place of a component, where its bodies have their plain names
    fn first(&self, mut component: u64) -> Vec<u64> {
        let mut path = Vec::new();
        while let Some(each) = self.occurrences.iter().find(|o| component != 0 && o.component == component) {
            path.insert(0, each.id);
            component = each.parent;
            if path.len() > DEEPEST {
                break;
            }
        }
        path
    }

    fn is_hidden(&self, body: &ModelBody, component: u64, path: &[u64]) -> bool {
        let hidden = &self.visibility;
        if hidden.hidden_occurrences.iter().any(|h| !h.is_empty() && path.starts_with(h)) {
            return true;
        }
        let ids = path.iter().map(u64::to_string).collect::<Vec<_>>().join("/");
        if !hidden.hidden_bodies.is_empty() {
            let known = if path == self.first(component) {
                hidden.hidden_bodies.contains(&body.name)
            } else {
                let names: Vec<_> = path.iter().filter_map(|id| self.occurrences.iter().find(|o| o.id == *id))
                    .map(|o| o.name.as_str()).collect();
                // If the names do not tell the copies apart, there are numbers instead
                hidden.hidden_bodies.contains(&format!("{} ({})", body.name, names.join("/")))
                    || hidden.hidden_bodies.contains(&format!("{}@occ[{ids}]", Value::from(body.name.as_str())))
            };
            if known {
                return true;
            }
        }
        if hidden.hidden_folders.is_empty() {
            return false;
        }
        let scope = if path.is_empty() { "c0".to_string() } else { format!("o:{ids}") };
        if hidden.hidden_folders.contains(&format!("{scope}/bodies")) {
            return true;
        }
        let name = body.source_name.as_ref().unwrap_or(&body.name);
        let mut group = self.browser_groups.iter()
            .find(|g| g.component == component && g.folder == "bodies" && g.items.iter().any(|i| i == name));
        for _ in 0..DEEPEST {
            let Some(found) = group else { break };
            if hidden.hidden_folders.contains(&format!("{scope}/g{}", found.id)) {
                return true;
            }
            group = self.browser_groups.iter().find(|g| Some(g.id) == found.parent);
        }
        false
    }

    // ---- Colours ----

    /// The colour of a body, if it has one. `own`: from the file that it was imported from
    fn color(&self, name: &str, component: u64, own: Option<Rgb>) -> Option<Rgb> {
        let looks = &self.appearances;
        let given = looks.bodies.get(name).or_else(|| looks.components.get(&component).filter(|_| component != 0));
        given.map(|l| l.color).or(own).or_else(|| {
            let material = self.materials.get(name)?;
            match self.user_materials.iter().find(|m| m.name == *material) {
                Some(found) => found.appearance.map(|l| l.color),
                None => material_color(material),
            }
        })
    }

    /// The colours of single faces
    fn face_colors(&self, name: &str, body: &ModelBody, faces: &[String], paint: Option<&Paint>) -> HashMap<usize, Rgb> {
        let mut out = HashMap::new();
        if !self.appearances.bodies.contains_key(name) {
            match (paint, &body.imported) {
                (Some(paint), _) => out.extend(paint.faces.iter().map(|f| (f.face, bytes(f.color)))),
                (None, Some(imported)) => {
                    for (face, color, _) in &imported.faces {
                        out.extend(pieces(faces, face).map(|i| (i, bytes(*color))));
                    }
                }
                _ => {}
            }
        }
        for given in self.appearances.faces.iter().filter(|f| f.body == name) {
            out.extend(pieces(faces, &given.name).map(|i| (i, given.look.color)));
        }
        out
    }
}

/// The faces with this name. Where a later step cut a face, its pieces have something added to the name
fn pieces<'a>(faces: &'a [String], name: &'a str) -> impl Iterator<Item = usize> + 'a {
    let fits = move |face: &str| face.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with('#'));
    faces.iter().enumerate().filter(move |(_, face)| fits(face)).map(|(i, _)| i)
}

fn bytes(color: [f64; 3]) -> Rgb {
    color.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// The materials that SolidCraft comes with
fn material_color(name: &str) -> Option<Rgb> {
    Some(match name {
        "Steel" => [158, 164, 172],
        "Stainless Steel" => [186, 191, 198],
        "Aluminum" => [204, 208, 214],
        "Brass" => [208, 172, 88],
        "Copper" => [204, 122, 80],
        "Titanium" => [150, 148, 158],
        "Cast Iron" => [104, 104, 110],
        "ABS Plastic" => [222, 222, 216],
        "PLA" => [110, 160, 222],
        "Nylon" => [236, 230, 214],
        "Polycarbonate" => [196, 216, 232],
        "Oak" => [190, 146, 92],
        "Glass" => [170, 208, 218],
        _ => return None,
    })
}

// ---- Shapes ----

fn mesh(data: &[u8]) -> Option<(Shape, Option<Rgb>)> {
    let (length, rest) = data.split_first_chunk()?;
    let (head, rest) = rest.split_at_checked(u32::from_le_bytes(*length) as usize)?;
    let head: MeshHead = serde_json::from_slice(head).ok()?;
    let (points, rest) = rest.split_at_checked(head.positions.checked_mul(24)?)?;
    let triangles = rest.get(..head.triangles.checked_mul(12)?)?;
    let shape = Shape {
        points: points.as_chunks::<8>().0.as_chunks::<3>().0.iter().map(|p| p.map(f64::from_le_bytes)).collect(),
        triangles: triangles.as_chunks::<4>().0.as_chunks::<3>().0.iter().map(|t| t.map(u32::from_le_bytes)).collect(),
        ..Shape::default()
    };
    let known = shape.triangles.iter().flatten().all(|i| (*i as usize) < shape.points.len());
    let known = known && shape.points.iter().flatten().all(|v| v.is_finite());
    known.then(|| (shape, head.color.map(bytes)))
}

pub fn read(data: &[u8], folder: &Path) -> Res<Exact> {
    let mut package = package(data)?;
    if !package.names.iter().any(|n| n == "document.json") {
        return Err(OTHER.into());
    }
    let design: Design = json(&mut package, "document.json")?;
    if !["cache/model.json", "cache/bodies.bin"].iter().all(|part| package.names.iter().any(|n| n == part)) {
        return Err(NO_SHAPE.into());
    }
    let saved: Saved = json(&mut package, "cache/model.json")?;
    let mut shapes = package.read("cache/bodies.bin")?;
    if !saved.unpacked.is_null() {
        shapes = unpacked(&shapes).ok_or(DAMAGED)?;
    }
    let mut file = StepFile::new(1.0)?;
    let (mut scene, mut edges, mut copies) = (Scene::default(), Vec::new(), Vec::new());
    let (mut missing, mut old, mut visible) = (0, false, false);
    let places = design.placed();
    for body in shown(&saved.model) {
        let owner = design.owner(body);
        let offset = design.body_offsets.get(&body.name).filter(|_| !body.transferred).map_or(HERE, rows);
        let here: Vec<Place> = places.get(&owner).into_iter().flatten()
            .filter(|p| !design.is_hidden(body, owner, &p.path)).map(|p| times(&p.place, &offset)).collect();
        if here.is_empty() {
            continue;
        }
        visible = true;
        let slice = saved.bodies.get(body.body).and_then(|b| saved.slices.get(usize::try_from(b.first()?.as_u64()?).ok()?));
        let slice = slice.and_then(|&(start, length)| shapes.get(start..start.checked_add(length)?)).ok_or(DAMAGED)?;
        let (kind, content) = slice.split_at_checked(8).ok_or(DAMAGED)?;
        let name = body.source_name.as_ref().unwrap_or(&body.name);
        let imported = body.imported.as_ref().and_then(|i| i.color).map(bytes);
        match kind {
            b"SCBREP05" => {
                let stored: Stored = values::read(content)?;
                let faces = body.names.and_then(|n| saved.model.names.get(n)).map_or(&[][..], |n| &n.faces);
                let share = |color: Rgb| color.map(|v| f64::from(v) / 255.0);
                let colors = design.face_colors(name, body, faces, stored.metadata.paint.as_ref())
                    .into_iter().map(|(face, color)| (face, share(color))).collect();
                let mut writing = Body::new(&stored.solid, &colors, &mut file.writer);
                let items = writing.write()?;
                missing += writing.missing;
                if let Some(color) = design.color(name, owner, stored.metadata.color.map(bytes).or(imported)) {
                    for item in &items {
                        file.writer.paint(*item, share(color))?;
                    }
                }
                if items.is_empty() {
                    continue;
                }
                let part = file.part(items);
                for place in here {
                    if rigid(&place) {
                        copies.push((part, place));
                    } else {
                        missing += stored.solid.faces.len();
                    }
                }
            }
            b"SCMESH01" => {
                let (mut shape, own) = mesh(content).ok_or(DAMAGED)?;
                shape.color = design.color(name, owner, own.or(imported)).map_or(Color::None, Color::One);
                edges.push(render::outlines(&shape));
                let number = scene.shapes.len();
                scene.shapes.push(shape);
                scene.placed.extend(here.iter().map(|m| (number, std::array::from_fn(|i| m[i / 4][i % 4]))));
            }
            _ => {
                old = true;
                missing += 1;
            }
        }
    }
    let links = if matches!(saved.linked_bodies_left_out, Value::Null | Value::Bool(false)) { 0 } else { design.links.len() };
    let solid = match file.finish(&copies)? {
        Some(step) => {
            let mut document = Document::new()?;
            document.step(step.as_bytes())?;
            Some(document.finish(folder)?)
        }
        None => None,
    };
    if solid.is_none() && scene.placed.is_empty() {
        return Err(if old { OLD } else if visible { DAMAGED } else { EMPTY }.into());
    }
    let found = if scene.placed.is_empty() { solid.unwrap_or_default() } else { exact::together(scene, &edges, solid)? };
    Ok(Exact { missing: found.missing + missing as i64, links, ..found })
}
