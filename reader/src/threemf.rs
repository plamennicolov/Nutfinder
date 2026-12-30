//! 3MF files: a ZIP archive with one or more models in XML.

use std::collections::HashMap;
use std::io::{Cursor, Read};

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use zip::ZipArchive;

use crate::exact::Matrix;
use crate::scene::{times, Color, Scene, Shape, IDENTITY};

const MODEL: &str = "http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel";
const DAMAGED: &str = "The 3MF file is damaged";
/// Levels of objects in objects
const DEEPEST: usize = 40;
/// Copies of objects
const MOST: usize = 1_000_000;

type Result<T> = std::result::Result<T, String>;
type Archive<'a> = ZipArchive<Cursor<&'a [u8]>>;
/// The model inside the archive, and the number of the object there
type Key = (String, String);

#[derive(Default)]
struct Object {
    shape: Option<usize>,
    components: Vec<(Key, Matrix)>,
}

#[derive(Default)]
struct Reading {
    objects: HashMap<Key, Object>,
    items: Vec<(Key, Matrix)>,
    /// Models still to be read, because an object in another one needs them
    models: Vec<String>,
    unit: Option<String>,
    scene: Scene,
}

/// The model, and its unit
pub fn read(data: &[u8]) -> Result<(Scene, &'static str)> {
    let mut archive = Archive::new(Cursor::new(data)).map_err(|e| e.to_string())?;
    let mut found = Reading { models: vec![root(&mut archive)], ..Reading::default() };
    let mut next = 0;
    while next < found.models.len() {
        let name = found.models[next].clone();
        // A part can be missing: then only its objects are
        match entry(&mut archive, &name) {
            Some(text) => found.model(&name, &text, next == 0)?,
            None if next == 0 => return Err(DAMAGED.into()),
            None => {}
        }
        next += 1;
    }
    for (key, place) in std::mem::take(&mut found.items) {
        found.place(&key, &place, 0)?;
    }
    let unit = match found.unit.as_deref() {
        Some("micron") => "micron",
        Some("centimeter") => "cm",
        Some("inch") => "in",
        Some("foot") => "ft",
        Some("meter") => "m",
        _ => "mm",
    };
    Ok((found.scene, unit))
}

/// Names in the archive can differ in case from how they are written elsewhere
fn entry(archive: &mut Archive, name: &str) -> Option<Vec<u8>> {
    let index = (0..archive.len()).find(|&i| archive.name_for_index(i).is_some_and(|n| n.is_ok_and(|n| part(&n) == name)))?;
    let mut out = Vec::new();
    archive.by_index(index).ok()?.read_to_end(&mut out).ok()?;
    Some(out)
}

fn part(name: &str) -> String {
    name.trim_matches('/').to_lowercase()
}

/// The name of the main model
fn root(archive: &mut Archive) -> String {
    let text = entry(archive, "_rels/.rels").unwrap_or_default();
    let mut xml = Reader::from_reader(&text[..]);
    while let Ok(event) = xml.read_event() {
        match event {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "Relationship" => {
                if attribute(&e, "Type").is_some_and(|t| t == MODEL) {
                    if let Some(target) = attribute(&e, "Target") {
                        return part(&target);
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    "3d/3dmodel.model".into()
}

fn attribute(element: &BytesStart, name: &str) -> Option<String> {
    let found = element.attributes().with_checks(false).flatten().find(|a| a.key.local_name().as_ref() == name)?;
    Some(quick_xml::escape::unescape(&found.value).map_or_else(|_| found.value.to_string(), |t| t.into_owned()))
}

/// Three numbers of a corner or a triangle. There are millions of them, so this must be quick
fn three<T: std::str::FromStr + Copy + Default>(element: &BytesStart, names: [&str; 3]) -> Result<[T; 3]> {
    let (mut out, mut found) = ([T::default(); 3], 0);
    for a in element.attributes().with_checks(false).flatten() {
        if let Some(i) = names.iter().position(|n| *n == a.key.as_ref()) {
            out[i] = a.value.trim().parse().map_err(|_| DAMAGED)?;
            found |= 1 << i;
        }
    }
    if found == 7 { Ok(out) } else { Err(DAMAGED.into()) }
}

/// Four rows of three numbers in the file, but three rows of four here
fn matrix(element: &BytesStart) -> Result<Matrix> {
    let Some(text) = attribute(element, "transform") else { return Ok(IDENTITY) };
    let v: Vec<f64> = text.split_whitespace().map_while(|w| w.parse().ok()).collect();
    if v.len() != 12 {
        return Err(DAMAGED.into());
    }
    Ok(std::array::from_fn(|i| v[i % 4 * 3 + i / 4]))
}

impl Reading {
    fn model(&mut self, name: &str, text: &[u8], main: bool) -> Result<()> {
        let mut xml = Reader::from_reader(text);
        let mut object: Option<Key> = None;
        let mut shape = Shape::default();
        loop {
            match xml.read_event().map_err(|e| format!("{DAMAGED}: {e}"))? {
                Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                    "vertex" => shape.points.push(three(&e, ["x", "y", "z"])?),
                    "triangle" => shape.triangles.push(three(&e, ["v1", "v2", "v3"])?),
                    "model" if main => self.unit = attribute(&e, "unit"),
                    "object" => {
                        let key = (name.to_string(), attribute(&e, "id").ok_or(DAMAGED)?);
                        self.objects.entry(key.clone()).or_default();
                        object = Some(key);
                    }
                    "component" => {
                        let to = (self.target(&e, name), matrix(&e)?);
                        if !self.models.contains(&to.0.0) {
                            self.models.push(to.0.0.clone());
                        }
                        if let Some(object) = object.as_ref().and_then(|k| self.objects.get_mut(k)) {
                            object.components.push(to);
                        }
                    }
                    "item" if main => {
                        let to = (self.target(&e, name), matrix(&e)?);
                        if !self.models.contains(&to.0.0) {
                            self.models.push(to.0.0.clone());
                        }
                        self.items.push(to);
                    }
                    _ => {}
                },
                Event::End(e) if e.local_name().as_ref() == "object" => {
                    let shape = std::mem::take(&mut shape);
                    if shape.triangles.iter().flatten().any(|&i| i as usize >= shape.points.len()) {
                        return Err(DAMAGED.into());
                    }
                    if let Some(object) = object.take().and_then(|k| self.objects.get_mut(&k)) {
                        if !shape.triangles.is_empty() {
                            object.shape = Some(self.scene.shapes.len());
                            self.scene.shapes.push(Shape { color: Color::None, ..shape });
                        }
                    }
                }
                Event::Eof => return Ok(()),
                _ => {}
            }
        }
    }

    /// The object that a component or an item stands for. It can be in another model of the archive
    fn target(&self, element: &BytesStart, name: &str) -> Key {
        let model = attribute(element, "path").map_or_else(|| name.to_string(), |p| part(&p));
        (model, attribute(element, "objectid").unwrap_or_default())
    }

    fn place(&mut self, key: &Key, place: &Matrix, depth: usize) -> Result<()> {
        if depth > DEEPEST || self.scene.placed.len() > MOST {
            return Err(DAMAGED.into());
        }
        let Some(object) = self.objects.get(key) else { return Ok(()) };
        self.scene.placed.extend(object.shape.map(|shape| (shape, *place)));
        for (key, inner) in object.components.clone() {
            self.place(&key, &times(place, &inner), depth + 1)?;
        }
        Ok(())
    }
}
