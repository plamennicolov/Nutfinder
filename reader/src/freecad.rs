//! The shapes that FreeCAD keeps in an FCStd file.
//!
//! The file is a ZIP archive. Document.xml describes the objects, GuiDocument.xml what is visible and in which colour,
//! and every shape is an OpenCASCADE file of its own. So nothing has to be calculated again, and FreeCAD is not needed.

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};

use roxmltree::Node;
use zip::ZipArchive;

use crate::exact::{Document, Loaded, Matrix};

const GROUPS: [&str; 5] =
    ["App::Part", "App::DocumentObjectGroup", "PartDesign::Body", "Assembly::AssemblyObject", "App::LinkGroup"];
/// Planes without an end and the like, only for constructing
const AIDS: [&str; 6] = ["PartDesign::Plane", "PartDesign::Line", "PartDesign::Point", "PartDesign::CoordinateSystem",
    "Part::Datum", "Part::LocalCoordinateSystem"];
/// What FreeCAD gives everything at first
const UNCOLOURED: [u8; 3] = [204, 204, 204];
/// Levels of parts in parts
const DEEPEST: usize = 40;
const UNREADABLE: &str = "The FreeCAD file could not be read";
const IDENTITY: Matrix = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.];

type Archive<'a> = ZipArchive<Cursor<&'a [u8]>>;

struct Item<'a> {
    kind: &'a str,
    properties: HashMap<&'a str, Node<'a, 'a>>,
}

impl<'a> Item<'a> {
    /// The first element inside a property, which holds its value
    fn first(&self, property: &str) -> Option<Node<'a, 'a>> {
        self.properties.get(property)?.children().find(Node::is_element)
    }

    fn value(&self, property: &str, attribute: &str) -> Option<&'a str> {
        self.first(property)?.attribute(attribute)
    }

    /// The objects that a property points to
    fn names(&self, property: &str) -> Vec<&'a str> {
        let Some(found) = self.properties.get(property) else { return Vec::new() };
        found.descendants().skip(1).filter(|x| x.has_tag_name("Link") || x.has_tag_name("XLink"))
            .filter_map(|x| [x.attribute("value"), x.attribute("name")].into_iter().flatten().find(|n| !n.is_empty()))
            .collect()
    }

    fn is_group(&self) -> bool {
        GROUPS.iter().any(|g| self.kind.starts_with(g)) || self.kind != "App::Link" && self.properties.contains_key("Group")
    }
}

/// The objects in their order. A name that comes twice counts once
struct Items<'a> {
    order: Vec<&'a str>,
    items: HashMap<&'a str, Item<'a>>,
}

impl<'a> Items<'a> {
    fn read(xml: &'a roxmltree::Document<'a>, list: &str, entry: &str, kinds: &HashMap<&str, &'a str>) -> Self {
        let (mut order, mut items) = (Vec::new(), HashMap::new());
        let root = xml.root_element();
        for x in elements(root, list).flat_map(|l| elements(l, entry)) {
            let Some(name) = x.attribute("name") else { continue };
            let properties = elements(x, "Properties").flat_map(|p| elements(p, "Property"))
                .filter_map(|p| Some((p.attribute("name")?, p))).collect();
            let kind = kinds.get(name).copied().unwrap_or("");
            if items.insert(name, Item { kind, properties }).is_none() {
                order.push(name);
            }
        }
        Self { order, items }
    }
}

fn elements<'a>(node: Node<'a, 'a>, name: &str) -> impl Iterator<Item = Node<'a, 'a>> {
    let name = name.to_string();
    node.children().filter(move |x| x.has_tag_name(name.as_str()))
}

struct Design<'a, 'z> {
    zip: Archive<'z>,
    document: Document,
    main: Items<'a>,
    views: Items<'a>,
    children: HashMap<&'a str, Vec<&'a str>>,
    /// Name of an object: the number of its shape, if it has one
    loaded: HashMap<&'a str, Option<i64>>,
    names: Vec<String>,
    shown: usize,
    links: usize,
}

pub fn read(data: &[u8], document: Document) -> Result<Loaded, String> {
    let mut zip = ZipArchive::new(Cursor::new(data)).map_err(|_| UNREADABLE)?;
    let main = text(&mut zip, "Document.xml").ok_or(UNREADABLE)?;
    let main = parse(&main).ok_or(UNREADABLE)?;
    // Without it the shapes are shown that no other object is made from
    let gui = text(&mut zip, "GuiDocument.xml").unwrap_or_default();
    let gui = parse(&gui);
    let kinds = elements(main.root_element(), "Objects").flat_map(|l| elements(l, "Object"))
        .filter_map(|x| Some((x.attribute("name")?, x.attribute("type").unwrap_or("")))).collect();
    let main = Items::read(&main, "ObjectData", "Object", &kinds);
    let views = match &gui {
        Some(gui) => Items::read(gui, "ViewProviderData", "ViewProvider", &HashMap::new()),
        None => Items { order: Vec::new(), items: HashMap::new() },
    };
    let children = main.items.iter().filter(|(_, item)| item.is_group())
        .map(|(name, item)| (*name, item.names("Group"))).collect();
    let mut design = Design { zip, document, main, views, children, loaded: HashMap::new(),
        names: Vec::new(), shown: 0, links: 0 };
    design.show_all()?;
    if design.shown == 0 {
        return Err("There is no visible 3D shape in this file".into());
    }
    let mut seen = HashSet::new();
    let names = design.names.into_iter().filter(|n| seen.insert(n.clone())).collect();
    Ok(Loaded { names, links: design.links, ..Loaded::new(design.document) })
}

fn parse(text: &str) -> Option<roxmltree::Document<'_>> {
    let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    roxmltree::Document::parse_with_options(text, options).ok()
}

fn bytes(zip: &mut Archive, name: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    zip.by_name(name).ok()?.read_to_end(&mut out).ok()?;
    Some(out)
}

fn text(zip: &mut Archive, name: &str) -> Option<String> {
    String::from_utf8(bytes(zip, name)?).ok()
}

impl<'a> Design<'a, '_> {
    fn show_all(&mut self) -> Result<(), String> {
        let inside: HashSet<&str> = self.children.values().flatten().copied().collect();
        let mut used = HashSet::new();
        if self.views.items.is_empty() {
            for (name, item) in &self.main.items {
                if !self.children.contains_key(name) {
                    used.extend(item.properties.keys().flat_map(|p| item.names(p)));
                }
            }
        }
        for name in self.main.order.clone() {
            if !inside.contains(name) && !used.contains(name) {
                self.show(name, None, &mut Vec::new(), 0, false)?;
            }
        }
        Ok(())
    }

    fn visible(&self, name: &str) -> bool {
        self.views.items.get(name).is_none_or(|v| v.value("Visibility", "value") != Some("false"))
    }

    /// `above`: the names of the groups that the object is in
    fn show(&mut self, name: &'a str, place: Option<Matrix>, above: &mut Vec<String>, depth: usize, forced: bool)
        -> Result<(), String> {
        let Some(item) = self.main.items.get(name) else { return Ok(()) };
        if AIDS.iter().any(|a| item.kind.starts_with(a)) || depth > DEEPEST || !forced && !self.visible(name) {
            return Ok(());
        }
        above.push(item.value("Label", "value").unwrap_or(name).to_string());
        let done = self.show_visible(name, place, above, depth);
        above.pop();
        done
    }

    fn show_visible(&mut self, name: &'a str, place: Option<Matrix>, above: &mut Vec<String>, depth: usize)
        -> Result<(), String> {
        let item = &self.main.items[name];
        if item.kind.starts_with("App::Link") && item.kind != "App::LinkGroup" {
            return self.link(name, place, above, depth);
        }
        let own = item.first("Placement").map(placement);
        // A body has the shape of its last step; the steps themselves are not shown again
        let whole = item.kind == "PartDesign::Body" || !self.children.contains_key(name);
        if let Some(shape) = if whole { self.shape(name) } else { None } {
            let colors = self.colors(name);
            self.document.place(shape, place.as_ref(), &colors, above.last().map_or(name, String::as_str))?;
            self.names.extend_from_slice(above);
            self.shown += 1;
        } else if let Some(children) = self.children.get(name).cloned() {
            let place = match own {
                Some(own) => Some(together(place, own)),
                None => place,
            };
            for child in children {
                self.show(child, place, above, depth + 1, false)?;
            }
        }
        Ok(())
    }

    fn link(&mut self, name: &'a str, place: Option<Matrix>, above: &mut Vec<String>, depth: usize)
        -> Result<(), String> {
        let item = &self.main.items[name];
        let Some(target) = item.first("LinkedObject") else { return Ok(()) };
        if target.attribute("file").is_some_and(|f| !f.is_empty()) {
            self.links += 1; // a part in another file
            return Ok(());
        }
        let target = [target.attribute("name"), target.attribute("value")].into_iter().flatten().find(|n| !n.is_empty());
        let Some((&target, linked)) = target.and_then(|t| self.main.items.get_key_value(t)) else { return Ok(()) };
        let own = if item.properties.contains_key("LinkPlacement") { "LinkPlacement" } else { "Placement" };
        let mut places = vec![match item.first(own) {
            Some(own) => Some(together(place, placement(own))),
            None => place,
        }];
        // The link's own place replaces that of the object, unless it says otherwise
        let replaced = if item.value("LinkTransform", "value") == Some("true") { None } else { linked.first("Placement") }
            .map(|p| inverted(placement(p)));
        let copies = item.value("ElementCount", "value").and_then(|n| n.parse::<i64>().ok()).unwrap_or(0);
        if copies > 0 {
            let list = item.value("PlacementList", "file").map(str::to_string);
            let first = places[0];
            places = self.places(list).into_iter().map(|p| Some(together(first, p))).collect();
        }
        for p in places {
            let p = match replaced {
                Some(back) => Some(together(p, back)),
                None => p,
            };
            self.show(target, p, above, depth + 1, true)?;
        }
        Ok(())
    }

    /// The places of the copies in an array of links: how many, then seven numbers for each
    fn places(&mut self, file: Option<String>) -> Vec<Matrix> {
        let Some(data) = file.and_then(|f| bytes(&mut self.zip, &f)) else { return Vec::new() };
        let Some((count, rest)) = data.split_first_chunk::<4>() else { return Vec::new() };
        let count = u32::from_le_bytes(*count) as usize;
        let size = rest.len().checked_div(count).unwrap_or(0);
        let number = |b: &[u8]| match b.len() {
            4 => f64::from(f32::from_le_bytes(b.try_into().unwrap())),
            _ => f64::from_le_bytes(b.try_into().unwrap()),
        };
        if size != 28 && size != 56 {
            return Vec::new();
        }
        rest.chunks_exact(size).take(count).map(|one| {
            let v: Vec<f64> = one.chunks_exact(size / 7).map(number).collect();
            matrix(v.try_into().unwrap())
        }).collect()
    }

    fn shape(&mut self, name: &'a str) -> Option<i64> {
        if let Some(known) = self.loaded.get(name) {
            return *known;
        }
        let data = self.main.items[name].value("Shape", "file").and_then(|f| bytes(&mut self.zip, f));
        let shape = data.and_then(|d| self.document.keep(&d).ok());
        self.loaded.insert(name, shape);
        shape
    }

    fn colors(&mut self, name: &str) -> Vec<[u8; 3]> {
        let Some(view) = self.views.items.get(name) else { return Vec::new() };
        let mut found = Vec::new();
        // A list of materials, of which the first is enough, or a list of colours
        for (key, start, all) in [("ShapeAppearance", 8, false), ("DiffuseColor", 4, true)] {
            let Some(data) = view.value(key, "file").and_then(|f| bytes(&mut self.zip, f)) else { continue };
            if data.len() >= start + 4 {
                let count = u32::from_le_bytes(data[..4].try_into().unwrap()) as usize;
                found = data[start..].as_chunks::<4>().0.iter().take(if all { count } else { count.min(1) })
                    .map(|c| u32::from_le_bytes(*c)).collect();
            }
            break;
        }
        if found.is_empty() {
            found.extend(view.value("ShapeColor", "value").and_then(|v| v.parse::<u32>().ok()));
        }
        let found: Vec<[u8; 3]> = found.into_iter().map(|c| [(c >> 24) as u8, (c >> 16) as u8, (c >> 8) as u8]).collect();
        if found.iter().all(|c| *c == UNCOLOURED) { Vec::new() } else { found }
    }
}

fn placement(x: Node) -> Matrix {
    matrix(["Px", "Py", "Pz", "Q0", "Q1", "Q2", "Q3"].map(|k| x.attribute(k).and_then(|v| v.parse().ok()).unwrap_or(0.0)))
}

/// A move, and a turn as a quaternion
fn matrix([px, py, pz, x, y, z, w]: [f64; 7]) -> Matrix {
    let length = x * x + y * y + z * z + w * w;
    if length == 0.0 {
        return [1., 0., 0., px, 0., 1., 0., py, 0., 0., 1., pz];
    }
    let s = 2.0 / length;
    [
        1.0 - s * (y * y + z * z), s * (x * y - z * w), s * (x * z + y * w), px,
        s * (x * y + z * w), 1.0 - s * (x * x + z * z), s * (y * z - x * w), py,
        s * (x * z - y * w), s * (y * z + x * w), 1.0 - s * (x * x + y * y), pz,
    ]
}

/// `second` inside of `first`
pub fn together(first: Option<Matrix>, second: Matrix) -> Matrix {
    let a = first.unwrap_or(IDENTITY);
    std::array::from_fn(|i| {
        let (row, column) = (i / 4 * 4, i % 4);
        let moved = if column == 3 { a[row + 3] } else { 0.0 };
        a[row] * second[column] + a[row + 1] * second[4 + column] + a[row + 2] * second[8 + column] + moved
    })
}

/// Of a turn and a move, without any scaling
fn inverted(m: Matrix) -> Matrix {
    let back = |c: usize| -(m[c] * m[3] + m[4 + c] * m[7] + m[8 + c] * m[11]);
    [m[0], m[4], m[8], back(0), m[1], m[5], m[9], back(1), m[2], m[6], m[10], back(2)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_and_its_inverse_cancel_out() {
        let place = matrix([1.0, 2.0, 3.0, 0.1, -0.7, 0.3, 0.6]);
        for (a, b) in together(Some(place), inverted(place)).iter().zip(IDENTITY) {
            assert!((a - b).abs() < 1e-12);
        }
    }

    #[test]
    fn a_quarter_turn() {
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let turn = matrix([5.0, 0.0, 0.0, 0.0, 0.0, half, half]); // about Z
        let moved = together(Some(turn), matrix([1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]));
        assert!((moved[3] - 5.0).abs() < 1e-12 && (moved[7] - 1.0).abs() < 1e-12);
    }
}
