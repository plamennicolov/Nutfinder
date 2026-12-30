//! Fusion designs (F3D) and assemblies of several designs (F3Z).
//!
//! A design holds the solids of each component in a file of its own (see asm.rs), and a list of objects that says which
//! of those solids still exist, how components are nested and where each copy of a component stands. Like the solids,
//! that list was first described by the ezf3d project (MIT licence, see NOTICE.md); the parts it left open are worked
//! out here.

use std::collections::HashMap;
use std::io::{Cursor, Read};

use serde_json::Value;
use zip::{CompressionMethod, ZipArchive};

use crate::asm::{array, part};
use crate::solids::{self, Part};
use crate::step::{Place, HERE};

type Res<T> = Result<T, String>;
type Color = [f64; 3];

const MOST_COPIES: usize = 20_000;
/// Levels of components in components
const DEEPEST: usize = 200;
/// How many numbers the versions of the file format write before the name of a list
const FORMATS: [usize; 3] = [4, 2, 6];
/// Bytes that one unpacked entry may have
const MOST: u64 = 2 << 30;
/// Length of a name such as 11111111-2222-3333-4444-555555555555
const GUID: usize = 36;

// ---- Reading bytes ----

fn number(data: &[u8], at: usize) -> Res<usize> {
    Ok(u32::from_le_bytes(array(data, at)?) as usize)
}

fn long(data: &[u8], at: usize) -> Res<u64> {
    Ok(u64::from_le_bytes(array(data, at)?))
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn number(&mut self) -> Res<usize> {
        self.at += 4;
        number(self.data, self.at - 4)
    }

    /// Step over a counted list
    fn skip(&mut self, size: usize) -> Res<()> {
        let count = self.number()?;
        self.at += size * count;
        Ok(())
    }

    fn bytes(&mut self, width: usize) -> Res<&'a [u8]> {
        let size = self.number()? * width;
        if size > 2000 {
            return Err("a text is too long".into());
        }
        self.at += size;
        part(self.data, self.at - size, size)
    }

    fn text(&mut self) -> Res<&'a str> {
        std::str::from_utf8(self.bytes(1)?).map_err(|e| e.to_string())
    }
}

/// Text with two bytes for each letter
fn wide(raw: &[u8]) -> String {
    let units: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&units)
}

/// Whether `text` starts with a name like 11111111-2222-3333-4444-555555555555, or with its first part only
fn is_guid(text: &[u8], length: usize, upper: bool) -> bool {
    text.len() >= 2 * length && text[..2 * length].as_chunks::<2>().0.iter().enumerate().all(|(i, c)| {
        c[1] == 0 && match i {
            8 | 13 | 18 | 23 => c[0] == b'-',
            _ => matches!(c[0], b'0'..=b'9' | b'a'..=b'f') || upper && matches!(c[0], b'A'..=b'F'),
        }
    })
}

/// All such names in lower case letters
fn guids(raw: &[u8]) -> Vec<String> {
    let (mut out, mut at) = (Vec::new(), 0);
    while at + 2 * GUID <= raw.len() {
        if is_guid(&raw[at..], GUID, false) {
            out.push(wide(&raw[at..at + 2 * GUID]));
            at += 2 * GUID;
        } else {
            at += 1;
        }
    }
    out
}

// ---- The list of objects ----

type Things<'a> = HashMap<u64, &'a [u8]>;
type Bodies = Vec<(u64, u64)>;

fn is_identifier(text: &str) -> bool {
    text.starts_with(|c: char| c.is_alphabetic() || c == '_') && text.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// The objects of a design and their numbers in the order of the file
fn objects<'a>(meta: &[u8], bulk: &'a [u8]) -> Res<(Things<'a>, Vec<u64>)> {
    let mut r = Reader { data: meta, at: 0 };
    r.text()?;
    r.number()?;
    r.bytes(2)?;
    let start = r.at;
    let known = |r: &mut Reader| -> Res<bool> {
        let (kind, owner) = (r.text()?, r.text()?);
        Ok(is_identifier(kind) && (owner.is_empty() || is_identifier(owner)))
    };
    if !FORMATS.iter().any(|words| {
        r.at = start + 4 * words;
        known(&mut r).unwrap_or(false)
    }) {
        return Err("unknown version".into());
    }
    r.at += 8;
    for _ in 0..r.number()? {
        r.text()?;
        r.text()?;
        r.number()?;
        r.text()?;
        r.skip(8)?;
    }
    r.skip(8)?;
    let mut places = HashMap::new();
    while r.at + 4 <= meta.len() {
        let n = r.number()?;
        if n == 0 || r.at + 16 * n > meta.len() {
            break;
        }
        for i in 0..n {
            places.insert(long(meta, r.at + 16 * i)?, long(meta, r.at + 16 * i + 8)?);
        }
        r.at += 16 * n;
    }
    let mut r = Reader { data: bulk, at: 0 };
    r.text()?;
    let body = bulk.get(r.at + 8..).unwrap_or_default();
    let mut order: Vec<(u64, usize)> =
        places.into_iter().map(|(k, at)| (at.min(body.len() as u64) as usize, k)).map(|(at, k)| (k, at)).collect();
    order.sort_by_key(|&(k, at)| (at, k));
    let ends = order.iter().skip(1).map(|o| o.1).chain([body.len()]);
    let things = order.iter().zip(ends).map(|(&(k, at), end)| (k, &body[at..end])).collect();
    Ok((things, order.into_iter().map(|o| o.0).collect()))
}

/// The objects that an object mentions, as (place in its bytes, number)
fn links(raw: &[u8], known: &Things) -> Vec<(usize, u64)> {
    let (mut out, mut at) = (Vec::new(), 0);
    while at + 9 <= raw.len() {
        if raw[at] == 1 {
            let number = u64::from_le_bytes(raw[at + 1..at + 9].try_into().unwrap());
            if known.contains_key(&number) {
                out.push((at, number));
                at += 8;
            }
        }
        at += 1;
    }
    out
}

fn numbers(raw: &[u8], known: &Things) -> Vec<u64> {
    links(raw, known).into_iter().map(|(_, k)| k).collect()
}

/// A place, unless it is not one: the turn must keep all sizes
fn matrix(raw: &[u8], at: usize) -> Option<Place> {
    let raw = part(raw, at, 128).ok()?;
    let v: Vec<f64> = raw.as_chunks::<8>().0.iter().map(|c| f64::from_le_bytes(*c)).collect();
    let m: Place = std::array::from_fn(|r| std::array::from_fn(|c| v[4 * r + c]));
    let turn = |a: usize, b: usize| (0..3).map(|i| m[a][i] * m[b][i]).sum::<f64>();
    let good = v.iter().all(|v| v.abs() < 1e9)
        && (0..9).all(|i| (turn(i / 3, i % 3) - f64::from(u8::from(i % 4 == 0))).abs() <= 1e-6);
    good.then_some(m)
}

/// (object of the first position, where it is now), or None for other objects and for copies in other components. The
/// design keeps every position that a copy of a component has had in its history.
fn moves(raw: &[u8], known: &Things) -> Option<(u64, Place)> {
    if raw.len() < 23 || raw[..18].iter().any(|&b| b != 0) || raw[18] != 3 {
        return None;
    }
    // One number for each level. Only copies in the design itself are of interest
    let at = 27;
    if number(raw, 19).ok()? != 1 || *raw.get(at)? != 1 || *raw.get(at + 15)? != 1 {
        return None;
    }
    let (now, count) = (number(raw, at + 26).ok()?, number(raw, at + 30).ok()?);
    if !(now < count && count < 10_000) {
        return None;
    }
    let (mut at, mut first, mut place) = (at + 34, None, None);
    for _ in 0..=now {
        let here = long(raw, at + 3).ok()?;
        if raw[at + 2] != 1 || !known.contains_key(&here) {
            return None;
        }
        first = first.or(Some(here));
        // Only the last one has to make sense
        let same = *raw.get(at + 13)? != 0;
        place = (!same).then_some(at + 14);
        at += if same { 14 } else { 142 };
    }
    Some((first?, place.map_or(Some(HERE), |at| matrix(raw, at))?))
}

/// What a copy is made from
#[derive(Clone)]
enum Component {
    Own(u64),
    /// In another design. The names by which it can be found
    Linked(Vec<String>),
}

/// The components of one design
struct Tree<'a> {
    things: Things<'a>,
    /// Every component and the objects it mentions
    components: Vec<(u64, Vec<u64>)>,
    instances: Vec<u64>,
    /// Object of the first position of a copy: where it is now
    moved: HashMap<u64, Place>,
}

impl<'a> Tree<'a> {
    fn new(meta: &[u8], bulk: &'a [u8]) -> Res<Self> {
        let (things, order) = objects(meta, bulk)?;
        let listed = |name: &str| -> Vec<u64> {
            let start = [&(name.len() as u32).to_le_bytes(), name.as_bytes()].concat();
            order.iter().rfind(|k| things[k].starts_with(&start)).map(|k| numbers(things[k], &things)).unwrap_or_default()
        };
        let mut components: Vec<(u64, Vec<u64>)> = Vec::new();
        for c in listed("ComponentsRoot") {
            if !components.iter().any(|(k, _)| *k == c) {
                components.push((c, numbers(things[&c], &things)));
            }
        }
        let instances = listed("ComponentInstancesRoot").into_iter().filter(|&k| k != 0).collect();
        let moved = order.iter().filter_map(|k| moves(things[k], &things)).collect();
        Ok(Self { components, instances, moved, things })
    }

    fn mentions(&self, component: u64) -> &[u64] {
        self.components.iter().find(|(k, _)| *k == component).map(|(_, m)| m.as_slice()).unwrap_or_default()
    }

    /// The name of the file with the solids of a component, and (number in that file, object) of each body
    fn solids(&self, component: u64) -> Res<Option<(String, Bodies)>> {
        for boxed in self.mentions(component) {
            let inside = numbers(self.things[boxed], &self.things);
            for blob in &inside {
                let raw = self.things[blob];
                let Some(name) = blob_name(raw) else { continue };
                let mut at = 6;
                if raw[at] == 1 && long(raw, at + 1).is_ok_and(|k| k != 0 && self.things.contains_key(&k)) {
                    at += 11;
                }
                let count = number(raw, at)?;
                let list = part(raw, at + 4, 16 * count).map_err(|_| "list of bodies")?;
                let mut bodies = Bodies::new();
                for i in 0..count {
                    let (key, body) = (long(list, 16 * i)?, long(list, 16 * i + 8)?);
                    if !inside.contains(&body) {
                        continue;
                    }
                    match bodies.iter_mut().find(|(k, _)| *k == key) {
                        Some(known) => known.1 = body,
                        None => bodies.push((key, body)),
                    }
                }
                return Ok(Some((name, bodies)));
            }
        }
        Ok(None)
    }

    /// (component, list of children it belongs to, place)
    fn place(&self, instance: u64) -> Res<(Component, Option<u64>, Place)> {
        let raw = self.things[&instance];
        let found = links(raw, &self.things);
        for &(at, component) in found.iter().rev().filter(|(_, k)| self.components.iter().any(|(c, _)| c == k)) {
            let linked = raw.get(at + 9) == Some(&1) && raw.get(at + 19..at + 23) == Some(&[0x24, 0, 0, 0]);
            let here = at + if linked { 60 } else { 11 };
            let (place, end) = match raw.get(here) {
                None => continue,
                Some(1) => (HERE, here + 1),
                Some(_) => match matrix(raw, here + 1) {
                    Some(place) => (place, here + 129),
                    None => continue,
                },
            };
            let component = if linked { Component::Linked(guids(raw)) } else { Component::Own(component) };
            return Ok((component, found.iter().find(|(p, _)| *p >= end).map(|(_, k)| *k), place));
        }
        Err("place of a component".into())
    }

    /// False for a body whose eye symbol is switched off
    fn shown(&self, body: u64) -> bool {
        let mut mark = (-1f64).to_le_bytes().repeat(4);
        mark.extend(1f32.to_le_bytes());
        self.things[&body].windows(2 + mark.len()).find(|w| w[0] == 1 && w[1] < 2 && w[2..] == mark).is_none_or(|w| w[1] == 1)
    }

    /// The colour of a body, or None if it looks like its material. `looks` has the colours by name
    fn color(&self, body: u64, looks: &HashMap<String, Color>) -> Option<Color> {
        let raw = self.things[&body];
        let mut color = None;
        for (at, _) in links(raw, &self.things) {
            // The last one counts
            if at < 16 || raw.get(at + 9..at + 11) != Some(&[0, 0]) || raw.get(at + 11).is_none_or(|&b| b > 1) {
                continue;
            }
            let Ok(size) = number(raw, at + 12) else { continue };
            let size = 2 * size;
            if !(72..2000).contains(&size) || !is_guid(&raw[at + 16..], 9, true) {
                continue;
            }
            let name = wide(&raw[at + 16..raw.len().min(at + 16 + size)]);
            let own: Color = std::array::from_fn(|i| f32::from_le_bytes(array(raw, at - 16 + 4 * i).unwrap()).into());
            let strength = f32::from_le_bytes(array(raw, at - 4).unwrap());
            let valid = own.iter().all(|v| (0.0..=1.0).contains(v)) && (0.0..=1.0).contains(&strength);
            color = if raw[at + 11] == 1 && valid { Some(own) } else { looks.get(name.trim_end_matches('$')).copied() };
        }
        color
    }
}

/// The name of a file with solids in an object, such as BREP.11111111-2222-3333-4444-555555555555.smbh
fn blob_name(raw: &[u8]) -> Option<String> {
    let start: Vec<u8> = b"BREP.".iter().flat_map(|&b| [b, 0]).collect();
    let length = 5 + GUID + 4;
    raw.windows(2 * length).enumerate().filter(|(_, w)| w.starts_with(&start)).find_map(|(at, w)| {
        let name = wide(w);
        let middle = &name.as_bytes()[5..];
        let good = name.len() == length && name.ends_with(".smb")
            && middle[..GUID].iter().all(|b| b.is_ascii_hexdigit() || *b == b'-');
        let more = raw.get(at + 2 * length..at + 2 * length + 2) == Some(b"h\0");
        good.then(|| if more { name + "h" } else { name })
    })
}

// ---- The package ----

/// The files in an F3D, F3Z or material library
pub struct Package<'a> {
    zip: ZipArchive<Cursor<&'a [u8]>>,
    pub names: Vec<String>,
}

impl<'a> Package<'a> {
    pub fn new(data: &'a [u8]) -> Res<Self> {
        let zip = ZipArchive::new(Cursor::new(data)).map_err(|_| "The Fusion file is damaged")?;
        let names = zip.file_names().filter_map(|n| Some(n.ok()?.into_owned())).collect();
        Ok(Self { zip, names })
    }

    fn has(&self, name: &str) -> bool {
        self.names.iter().any(|n| n == name)
    }

    pub fn read(&mut self, name: &str) -> Res<Vec<u8>> {
        let failed = |e: zip::result::ZipError| e.to_string();
        let index = self.zip.index_for_name(name).ok_or_else(|| format!("{name} is missing"))?;
        let mut out = Vec::new();
        let mut entry = self.zip.by_index_raw(index).map_err(failed)?;
        if entry.size() > MOST {
            return Err("too large".into());
        }
        // Fusion packs with Zstandard
        if entry.compression() == CompressionMethod::ZSTD {
            let mut packed = Vec::new();
            entry.read_to_end(&mut packed).map_err(|e| e.to_string())?;
            let mut unpack = ruzstd::decoding::StreamingDecoder::new(&packed[..]).map_err(|e| e.to_string())?;
            unpack.by_ref().take(MOST).read_to_end(&mut out).map_err(|e| e.to_string())?;
        } else {
            drop(entry);
            self.zip.by_index(index).map_err(failed)?.take(MOST).read_to_end(&mut out).map_err(|e| e.to_string())?;
        }
        Ok(out)
    }
}

/// {name: colour} from the library of materials in a design. It is a package in the package, and its table is cut into
/// pages of equal size.
fn appearances(data: &[u8]) -> Res<HashMap<String, Color>> {
    let mut out = HashMap::new();
    let mut package = Package::new(data)?;
    let Some(table) = package.names.iter().find(|n| n.ends_with("/InstanceProperties.bin")).cloned() else { return Ok(out) };
    let table = package.read(&table)?;
    let size = number(&table, 0)?;
    if size < 16 {
        return Ok(out);
    }
    let mut entries: Vec<Vec<u8>> = Vec::new();
    for at in (16..table.len().saturating_sub(7)).step_by(size) {
        let (used, first) = (u16::from_le_bytes(array(&table, at + 4)?), u16::from_le_bytes(array(&table, at + 6)?));
        if first != 0 || entries.is_empty() {
            entries.push(Vec::new());
        }
        let end = table.len().min(at + 8 + usize::from(used));
        entries.last_mut().unwrap().extend(&table[at + 8..end]);
    }
    for entry in &entries {
        let read = || -> Res<(String, String, Color)> {
            let mut r = Reader { data: entry, at: 0 };
            let (kind, name, title) = (r.text()?, r.text()?, r.text()?);
            r.text()?;
            let at = r.at + match kind { // place of the colour
                "PrismOpaqueSchema" | "PrismMetalSchema" => 8,
                "PrismLayeredSchema" => 62,
                _ => return Err("another kind".into()),
            };
            let mut color = [0.0; 3];
            for (i, v) in color.iter_mut().enumerate() {
                *v = f64::from_le_bytes(array(entry, at + 8 * i)?);
            }
            Ok((name.into(), title.into(), color))
        };
        let Ok((name, title, color)) = read() else { continue };
        // A material brings an appearance of its own along, which nobody chose
        if !title.contains("physmat_aspects") && color.iter().all(|v| (0.0..=1.0).contains(v)) {
            out.insert(name.strip_suffix("_Post2015").unwrap_or(&name).into(), color);
        }
    }
    Ok(out)
}

/// The names of the lists of objects in an F3D file: x[Active]/x Design x/MetaStream.dat
fn is_list(name: &str) -> bool {
    let mut parts = name.rsplit('/');
    parts.next() == Some("MetaStream.dat") && parts.next().is_some_and(|p| p.contains("Design"))
        && parts.next().is_some_and(|p| p.ends_with("[Active]"))
}

/// The list of objects in an F3D file
struct List {
    folder: String,
    meta: Vec<u8>,
    bulk: Vec<u8>,
}

impl List {
    fn new(package: &mut Package) -> Res<Self> {
        let list = package.names.iter().filter(|n| is_list(n)).min().cloned();
        let list = list.ok_or("There is no design in this Fusion file")?;
        let (meta, bulk) = (package.read(&list)?, package.read(&list.replace("MetaStream", "BulkStream"))?);
        Ok(Self { folder: list.split('/').next().unwrap_or("").into(), meta, bulk })
    }

    fn tree(&self) -> Res<Tree<'_>> {
        Tree::new(&self.meta, &self.bulk)
    }
}

/// The contents of all F3D files in a file, the main one first, and their names in the package
fn designs(data: &[u8]) -> Res<(Vec<Vec<u8>>, Vec<String>)> {
    let mut package = Package::new(data)?;
    let mut inner: Vec<String> = package.names.iter().filter(|n| n.to_lowercase().ends_with(".f3d")).cloned().collect();
    if inner.is_empty() {
        return Ok((vec![data.to_vec()], inner));
    }
    let top = package.read("Manifest.json").ok().and_then(|m| serde_json::from_slice::<Value>(&m).ok());
    let top = top.as_ref().and_then(|m| m["root"].as_str());
    inner.sort_by_key(|n| Some(n.as_str()) != top);
    Ok((inner.iter().map(|n| package.read(n)).collect::<Res<_>>()?, inner))
}

/// One F3D file
struct File<'a> {
    list: &'a List,
    tree: Tree<'a>,
    children: HashMap<u64, Vec<(Component, Place)>>,
    roots: Vec<(Component, Place)>,
    looks: HashMap<String, Color>,
}

impl<'a> File<'a> {
    fn new(list: &'a List, package: &mut Package) -> Res<Self> {
        let tree = list.tree()?;
        let mut looks = HashMap::new();
        for name in package.names.clone().into_iter().filter(|n| n.ends_with(".protein")) {
            // The shapes do not depend on it
            looks.extend(package.read(&name).and_then(|data| appearances(&data)).unwrap_or_default());
        }
        let (mut children, mut roots) = (HashMap::<u64, Vec<_>>::new(), Vec::new());
        for &instance in &tree.instances {
            let (component, owner, mut place) = tree.place(instance)?;
            let parent = owner.and_then(|o| tree.components.iter().find(|(_, m)| m.contains(&o))).map(|(c, _)| *c);
            if parent.is_none() || parent == tree.components.first().map(|(c, _)| *c) {
                // moved after it was placed
                let moved = links(tree.things[&instance], &tree.things).iter().find_map(|(_, k)| tree.moved.get(k));
                place = moved.copied().unwrap_or(place);
            }
            match parent {
                None => roots.push((component, place)),
                Some(parent) => children.entry(parent).or_default().push((component, place)),
            }
        }
        Ok(Self { list, tree, children, roots, looks })
    }

    fn part(&self, package: &mut Package, component: u64) -> Res<Option<Part>> {
        let Some((blob, bodies)) = self.tree.solids(component)? else { return Ok(None) };
        let path = format!("{}/Breps.BlobParts/{blob}", self.list.folder);
        let keys: solids::Keys = bodies.into_iter().filter(|(_, body)| self.tree.shown(*body))
            .filter_map(|(key, body)| Some((key.try_into().ok()?, self.tree.color(body, &self.looks)))).collect();
        if keys.is_empty() || !package.has(&path) {
            return Ok(None);
        }
        Ok(Some(Part { data: package.read(&path)?, keys }))
    }
}

/// {name that an assembly gives to a link: name of the linked F3D file in the package}
fn roles(description: &Value) -> HashMap<String, String> {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let mut out = HashMap::new();
    for graph in list(&description["designDescription"]["designGraphs"]) {
        let things = list(&graph["designObjects"]);
        // Fusion writes numbers as ids. Text is fine too, as long as both ends of a link write it the same way
        let files: HashMap<String, &str> =
            things.iter().filter_map(|o| Some((o.get("id")?.to_string(), o["relativePath"].as_str()?))).collect();
        for relation in things.iter().flat_map(|t| list(&t["references"])).flat_map(|r| list(&r["relationships"])) {
            let (role, id) = (relation["metadata"]["neutronRole"].as_str(), relation.get("id"));
            if let (Some(role), Some(file)) = (role, id.and_then(|id| files.get(&id.to_string()))) {
                out.insert(role.into(), (*file).into());
            }
        }
    }
    out
}

fn together(above: &Place, own: &Place) -> Place {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..4).map(|i| above[r][i] * own[i][c]).sum()))
}

/// Everything in a file, put together from its designs
struct Whole<'a, 'z> {
    files: Vec<File<'a>>,
    packages: Vec<Package<'z>>,
    /// Name by which other designs refer to a component: (file, component)
    linked: HashMap<String, (usize, u64)>,
    parts: Vec<Part>,
    known: HashMap<(usize, u64), Option<usize>>,
    copies: Vec<(usize, Place)>,
    /// Copies of designs that are not in the file
    missing: usize,
}

impl Whole<'_, '_> {
    fn put(&mut self, file: usize, component: &Component, place: &Place, above: &mut Vec<(usize, u64)>) -> Res<()> {
        let key = match component {
            Component::Own(component) => (file, *component),
            Component::Linked(names) => match names.iter().find_map(|n| self.linked.get(n)) {
                Some(&known) => known,
                None => {
                    self.missing += 1;
                    return Ok(());
                }
            },
        };
        if above.contains(&key) || above.len() > DEEPEST || self.copies.len() > MOST_COPIES {
            return Ok(());
        }
        let known = match self.known.get(&key) {
            Some(&known) => known,
            None => {
                let part = self.files[key.0].part(&mut self.packages[key.0], key.1)?;
                let number = part.is_some().then_some(self.parts.len());
                self.parts.extend(part);
                self.known.insert(key, number);
                number
            }
        };
        self.copies.extend(known.map(|part| (part, *place)));
        above.push(key);
        for (child, own) in self.files[key.0].children.get(&key.1).cloned().unwrap_or_default() {
            self.put(key.0, &child, &together(place, &own), above)?;
        }
        above.pop();
        Ok(())
    }
}

/// A design as a STEP file, with the number of faces that could not be translated and of linked designs not in the file
pub struct Step {
    pub data: String,
    pub missing: usize,
    pub links: usize,
}

pub fn step(data: &[u8]) -> Res<Step> {
    let (designs, names) = designs(data)?;
    let mut packages = designs.iter().map(|d| Package::new(d)).collect::<Res<Vec<_>>>()?;
    let lists = packages.iter_mut().map(List::new).collect::<Res<Vec<_>>>()?;
    let files = lists.iter().zip(&mut packages).map(|(l, p)| File::new(l, p)).collect::<Res<Vec<_>>>()?;
    let mut linked = HashMap::new();
    for (i, file) in files.iter().enumerate() {
        for (component, _) in &file.tree.components {
            for name in guids(file.tree.things[component]) {
                linked.entry(name).or_insert((i, *component));
            }
        }
    }
    // Older packages have no description, or a different one
    let description = Package::new(data)?.read("DesignDescription.json").ok();
    let description = description.and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or(Value::Null);
    for (role, name) in roles(&description) {
        let file = names.iter().position(|n| *n == name);
        if let Some((file, Some((Component::Own(component), _)))) = file.map(|i| (i, files[i].roots.first())) {
            linked.entry(role).or_insert((file, *component));
        }
    }
    let roots = files[0].roots.clone();
    let mut whole = Whole { files, packages, linked, parts: Vec::new(), known: HashMap::new(), copies: Vec::new(), missing: 0 };
    for (component, place) in &roots {
        whole.put(0, component, place, &mut Vec::new())?;
    }
    let (written, missing) = solids::write(&whole.parts, &whole.copies)?;
    Ok(Step { data: written.ok_or("There is no solid in this design")?, missing, links: whole.missing })
}

/// Texts in the objects of components and their bodies. The names that the owner gave them are among these
pub fn texts(data: &[u8]) -> Res<Vec<String>> {
    let mut out = Vec::new();
    for design in designs(data)?.0 {
        let list = List::new(&mut Package::new(&design)?)?;
        let tree = list.tree()?;
        for (component, _) in &tree.components {
            texts_in(tree.things[component], &mut out);
            for (_, body) in tree.solids(*component)?.map(|s| s.1).unwrap_or_default() {
                texts_in(tree.things[&body], &mut out);
            }
        }
    }
    Ok(out)
}

/// Each text begins with its length, and has two bytes for each letter
fn texts_in(raw: &[u8], out: &mut Vec<String>) {
    let mut at = 0;
    while at + 9 < raw.len() {
        let size = number(raw, at).unwrap_or(0);
        if (3..=crate::names::LONGEST).contains(&size) {
            if let Ok(letters) = part(raw, at + 4, 2 * size) {
                let text = wide(letters);
                if text.chars().all(|c| c < '\u{530}' && !c.is_control() && (c == ' ' || !c.is_whitespace()) && c != '\u{ad}') {
                    out.push(text);
                    at += 4 + 2 * size;
                    continue;
                }
            }
        }
        at += 1;
    }
}
