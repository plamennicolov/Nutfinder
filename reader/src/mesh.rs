//! STL, OBJ and PLY files.

use std::collections::HashMap;
use std::io::Read;

use rustc_hash::FxHashMap;

use crate::scene::{merged, Color, Point, Rgb, Scene, Shape};

pub const DAMAGED: &str = "The file is damaged";
const INCOMPLETE: &str = "The file is incomplete";

type Result<T> = std::result::Result<T, String>;

pub fn stl(data: &[u8]) -> Result<Scene> {
    let count = data.get(80..84).map_or(0, |n| u32::from_le_bytes([n[0], n[1], n[2], n[3]]) as usize);
    let whole = 84 + 50 * count;
    let mut scene = Scene::default();
    if data.len() != whole {
        for points in text_solids(data)? {
            scene.add(merged(&points));
        }
        if !scene.shapes.is_empty() {
            return Ok(scene);
        }
        if count > 0 && data.len() < whole && !data.starts_with(b"solid") {
            return Err("The file is incomplete".into());
        }
    }
    if count > 0 && data.len() >= whole {
        let number = |b: &[u8]| f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let points: Vec<Point> = data[84..whole].as_chunks::<50>().0.iter()
            .flat_map(|t| [12, 24, 36].map(|at| [0, 4, 8].map(|i| number(&t[at + i..])))).collect();
        scene.add(merged(&points));
    }
    Ok(scene)
}

/// The corners of the triangles of each solid in a text file
fn text_solids(data: &[u8]) -> Result<Vec<Vec<Point>>> {
    let mut out = Vec::new();
    let mut points = Vec::new();
    for line in data.split(|c| matches!(c, b'\n' | b'\r')) {
        let mut words = words(line);
        while let Some(word) = words.next() {
            if word.eq_ignore_ascii_case(b"vertex") {
                let mut next = || words.next().and_then(number).ok_or(DAMAGED);
                points.push([next()?, next()?, next()?]);
            } else if word.eq_ignore_ascii_case(b"solid") {
                break; // its name can be anything
            } else if word.eq_ignore_ascii_case(b"endsolid") {
                out.push(std::mem::take(&mut points));
                break;
            }
        }
    }
    out.push(points);
    out.retain(|p| p.len() >= 3);
    Ok(out)
}

fn words(line: &[u8]) -> impl Iterator<Item = &[u8]> {
    line.split(u8::is_ascii_whitespace).filter(|w| !w.is_empty())
}

fn number(word: &[u8]) -> Option<f64> {
    std::str::from_utf8(word).ok()?.parse().ok()
}

/// The triangles of a polygon: all start in its first corner
pub fn fan<T: Copy>(polygon: &[T]) -> impl Iterator<Item = [T; 3]> + '_ {
    (2..polygon.len()).map(|i| [polygon[0], polygon[i - 1], polygon[i]])
}

/// The numbers of a point and a normal
type Corner = (u32, Option<u32>);

/// Triangles with the same material become one shape. The materials are in other files, which are not read
pub fn obj(data: &[u8]) -> Result<Scene> {
    let text = String::from_utf8_lossy(data).replace("\\\r\n", " ").replace("\\\n", " ");
    let (mut points, mut normals, mut colors) = (Vec::<Point>::new(), Vec::<[f32; 3]>::new(), Vec::<Point>::new());
    let mut groups: Vec<Vec<[Corner; 3]>> = vec![Vec::new()];
    let (mut known, mut group) = (HashMap::from([("", 0)]), 0);
    let mut polygon = Vec::new();
    for line in text.lines() {
        let line = line.trim_start();
        let mut words = line.split_ascii_whitespace();
        match words.next() {
            Some("v") => {
                let v: Vec<f64> = words.map_while(|w| w.parse().ok()).collect();
                points.push(*v.first_chunk().ok_or(DAMAGED)?);
                if let Some(color) = v.get(3..6) {
                    colors.push([color[0], color[1], color[2]]);
                }
            }
            Some("vn") => {
                let v: Vec<f32> = words.map_while(|w| w.parse().ok()).collect();
                normals.push(*v.first_chunk().ok_or(DAMAGED)?);
            }
            Some("usemtl") => {
                let next = groups.len();
                group = *known.entry(line[6..].trim()).or_insert(next);
                if group == next {
                    groups.push(Vec::new());
                }
            }
            Some("f") => {
                polygon.clear();
                for word in words.take_while(|w| !w.starts_with('#')) {
                    let mut parts = word.split('/');
                    polygon.push((index(parts.next(), points.len()), index(parts.nth(1), normals.len())));
                }
                // One face with a corner that is not there does not spoil the others
                let whole: Option<Vec<_>> = polygon.iter().map(|&(point, normal)| point.map(|p| (p, normal))).collect();
                groups[group].extend(whole.iter().flat_map(|corners| fan(corners)));
            }
            _ => {}
        }
    }
    let mut scene = Scene::default();
    // Colours are from 0 to 1, but some programs write them up to 255
    let most = if colors.iter().flatten().any(|v| *v > 1.0) { 1.0 } else { 255.0 };
    let colors: Vec<Rgb> = if colors.len() == points.len() {
        colors.iter().map(|c| c.map(|v| (v * most).round() as u8)).collect()
    } else {
        Vec::new()
    };
    if groups.iter().all(Vec::is_empty) {
        let color = if colors.is_empty() { Color::None } else { Color::Points(colors) };
        scene.add(Shape { points, color, ..Shape::default() });
        return Ok(scene);
    }
    for group in groups.iter().filter(|g| !g.is_empty()) {
        let smooth = group.iter().flatten().all(|c| c.1.is_some());
        let mut shape = Shape::default();
        let mut each = Vec::new();
        let mut known: FxHashMap<(u32, Option<u32>), u32> = FxHashMap::default();
        for triangle in group {
            shape.triangles.push(triangle.map(|(point, normal)| {
                let normal = normal.filter(|_| smooth);
                *known.entry((point, normal)).or_insert_with(|| {
                    shape.points.push(points[point as usize]);
                    shape.normals.extend(normal.map(|n| normals[n as usize]));
                    each.extend(colors.get(point as usize));
                    shape.points.len() as u32 - 1
                })
            }));
        }
        if !each.is_empty() {
            shape.color = Color::Points(each);
        }
        scene.add(shape);
    }
    Ok(scene)
}

/// Numbers in an OBJ file start at 1, and negative ones count back from the last line read
fn index(word: Option<&str>, count: usize) -> Option<u32> {
    let n: i64 = word?.parse().ok()?;
    let n = if n < 0 { n + count as i64 } else { n - 1 };
    (0..count as i64).contains(&n).then_some(n as u32)
}

#[derive(Clone, Copy, PartialEq)]
enum Kind { I8, U8, I16, U16, I32, U32, I64, U64, F32, F64 }

impl Kind {
    fn new(name: &str) -> Result<Self> {
        Ok(match name {
            "char" | "int8" => Self::I8,
            "uchar" | "uint8" => Self::U8,
            "short" | "int16" => Self::I16,
            "ushort" | "uint16" => Self::U16,
            "int" | "int32" => Self::I32,
            "uint" | "uint32" => Self::U32,
            "int64" => Self::I64,
            "uint64" => Self::U64,
            "float" | "float32" => Self::F32,
            "double" | "float64" => Self::F64,
            _ => return Err(format!("Unknown kind of number in the file: {name}")),
        })
    }

    /// A colour of this kind as a screen gets it
    fn color(self, v: f64) -> u8 {
        (match self {
            Self::F32 | Self::F64 => v * 255.0,
            Self::U16 => v / 257.0,
            _ => v,
        }).round() as u8
    }
}

/// The numbers after the header of a PLY file, one by one
pub enum Numbers<'a, R> {
    /// Lines, and what is left of the current one
    Text(Box<dyn Iterator<Item = &'a [u8]> + 'a>, Box<dyn Iterator<Item = &'a [u8]> + 'a>),
    Binary { data: R, big: bool },
}

impl<R: Read> Numbers<'_, R> {
    /// Go to the next element. In a text it has a line, which can hold more than the header says
    fn start(&mut self) -> Result<()> {
        if let Self::Text(lines, line) = self {
            *line = Box::new(words(lines.next().ok_or(INCOMPLETE)?));
        }
        Ok(())
    }

    fn next(&mut self, kind: Kind) -> Result<f64> {
        let (data, big) = match self {
            Self::Text(_, line) => return number(line.next().ok_or(INCOMPLETE)?).ok_or_else(|| DAMAGED.into()),
            Self::Binary { data, big } => (data, *big),
        };
        macro_rules! take {
            ($t:ty) => {{
                let mut bytes = [0; size_of::<$t>()];
                data.read_exact(&mut bytes).map_err(|_| INCOMPLETE)?;
                (if big { <$t>::from_be_bytes(bytes) } else { <$t>::from_le_bytes(bytes) }) as f64
            }};
        }
        Ok(match kind {
            Kind::I8 => take!(i8),
            Kind::U8 => take!(u8),
            Kind::I16 => take!(i16),
            Kind::U16 => take!(u16),
            Kind::I32 => take!(i32),
            Kind::U32 => take!(u32),
            Kind::I64 => take!(i64),
            Kind::U64 => take!(u64),
            Kind::F32 => take!(f32),
            Kind::F64 => take!(f64),
        })
    }
}

/// What a number in a PLY file is for
#[derive(Clone, Copy)]
enum Use { Axis(usize), Normal(usize), Color(usize), Corners, Nothing }

struct Property {
    /// The kind of number that says how long the list is, if it is one
    list: Option<Kind>,
    kind: Kind,
    purpose: Use,
}

pub struct Element {
    pub name: String,
    pub count: usize,
    properties: Vec<Property>,
    /// Whether it has a direction and a colour
    pub smooth: bool,
    pub colored: bool,
}

pub fn ply(data: &[u8]) -> Result<Scene> {
    let header = Header::new(data)?;
    let rest = &data[header.length..];
    let mut numbers = match header.order {
        Order::Text => {
            let lines = rest.split(|c| matches!(c, b'\n' | b'\r')).filter(|l| !l.trim_ascii().is_empty());
            Numbers::Text(Box::new(lines), Box::new(std::iter::empty()))
        }
        Order::Little | Order::Big => Numbers::Binary { data: rest, big: header.order == Order::Big },
    };
    let mut shape = Shape::default();
    let (mut point_colors, mut colors) = (Vec::new(), Vec::new());
    let mut row = Row::default();
    for element in &header.elements {
        for _ in 0..element.count {
            element.read(&mut numbers, &mut row)?;
            if element.name == "vertex" {
                shape.points.push(row.at);
                shape.normals.extend(element.smooth.then_some(row.normal));
                point_colors.extend(element.colored.then_some(row.color));
            } else if element.name == "face" {
                let before = shape.triangles.len();
                shape.triangles.extend(fan(&row.polygon));
                if element.colored {
                    colors.resize(colors.len() + shape.triangles.len() - before, row.color);
                }
            }
        }
    }
    if shape.triangles.iter().flatten().any(|&i| i as usize >= shape.points.len()) {
        return Err(DAMAGED.into());
    }
    shape.color = if !colors.is_empty() {
        Color::Triangles(colors)
    } else if !point_colors.is_empty() {
        Color::Points(point_colors)
    } else {
        Color::None
    };
    let mut scene = Scene::default();
    scene.add(shape);
    Ok(scene)
}

/// What one line of a list in a PLY file says
#[derive(Default)]
pub struct Row {
    pub at: Point,
    pub normal: [f32; 3],
    pub color: Rgb,
    pub polygon: Vec<u32>,
}

impl Element {
    pub fn read<R: Read>(&self, numbers: &mut Numbers<R>, row: &mut Row) -> Result<()> {
        row.polygon.clear();
        numbers.start()?;
        for property in &self.properties {
            let count = property.list.map_or(Ok(1.0), |kind| numbers.next(kind))?;
            for _ in 0..count as usize {
                let v = numbers.next(property.kind)?;
                match property.purpose {
                    Use::Axis(i) => row.at[i] = v,
                    Use::Normal(i) => row.normal[i] = v as f32,
                    Use::Color(i) => row.color[i] = property.kind.color(v),
                    Use::Corners if v >= 0.0 && v < f64::from(u32::MAX) => row.polygon.push(v as u32),
                    Use::Corners => return Err(DAMAGED.into()),
                    Use::Nothing => {}
                }
            }
        }
        Ok(())
    }
}

#[derive(PartialEq)]
pub enum Order { Text, Little, Big }

/// What the start of a PLY file says
pub struct Header {
    pub elements: Vec<Element>,
    pub order: Order,
    pub length: usize,
}

impl Header {
    pub fn new(data: &[u8]) -> Result<Self> {
        let mut rest = data;
        let mut elements: Vec<Element> = Vec::new();
        let mut format = String::new();
        if !data.starts_with(b"ply") {
            return Err("This is not a PLY file".into());
        }
        loop {
            let end = rest.iter().position(|c| *c == b'\n').ok_or(DAMAGED)?;
            let line = String::from_utf8_lossy(&rest[..end]);
            rest = &rest[end + 1..];
            let words: Vec<&str> = line.split_ascii_whitespace().collect();
            match words[..] {
                ["end_header", ..] => break,
                ["format", name, ..] => format = name.to_string(),
                ["element", name, count] => {
                    let count = count.parse().map_err(|_| DAMAGED)?;
                    elements.push(Element { name: name.to_string(), count, properties: Vec::new(), smooth: false, colored: false });
                }
                ["property", ref kinds @ .., name] => {
                    let (list, kind) = match *kinds {
                        [kind] => (None, kind),
                        ["list", count, kind] => (Some(Kind::new(count)?), kind),
                        _ => return Err(DAMAGED.into()),
                    };
                    let purpose = match name.strip_prefix("diffuse_").unwrap_or(name) {
                        "vertex_index" | "vertex_indices" => Use::Corners,
                        "x" => Use::Axis(0),
                        "y" => Use::Axis(1),
                        "z" => Use::Axis(2),
                        "nx" => Use::Normal(0),
                        "ny" => Use::Normal(1),
                        "nz" => Use::Normal(2),
                        "red" => Use::Color(0),
                        "green" => Use::Color(1),
                        "blue" => Use::Color(2),
                        _ => Use::Nothing,
                    };
                    let element = elements.last_mut().ok_or(DAMAGED)?;
                    element.properties.push(Property { list, kind: Kind::new(kind)?, purpose });
                }
                _ => {}
            }
        }
        let order = match format.as_str() {
            "ascii" => Order::Text,
            "binary_little_endian" => Order::Little,
            "binary_big_endian" => Order::Big,
            _ => return Err(DAMAGED.into()),
        };
        // An element without properties takes no space, so nothing would stop a wrong count
        elements.retain(|e| !e.properties.is_empty());
        for element in &mut elements {
            let has = |wanted: fn(&Use) -> Option<usize>| {
                (0..3).all(|i| element.properties.iter().any(|p| wanted(&p.purpose) == Some(i)))
            };
            let smooth = has(|u| if let Use::Normal(i) = u { Some(*i) } else { None });
            let colored = has(|u| if let Use::Color(i) = u { Some(*i) } else { None });
            (element.smooth, element.colored) = (smooth, colored);
        }
        Ok(Self { elements, order, length: data.len() - rest.len() })
    }
}
