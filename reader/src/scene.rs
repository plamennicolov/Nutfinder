//! A model as triangles or points: what the pictures, the facts and the 3D view are made from.

use rustc_hash::FxHashMap;
use serde_json::{json, Map, Value};

use crate::exact::Matrix;
use crate::glb;

pub type Point = [f64; 3];
pub type Rgb = [u8; 3];

/// Above this many triangles, the volume would take too long
const VOLUME_LIMIT: usize = 2_000_000;
pub const IDENTITY: Matrix = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.];

/// As it is shown on a screen
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Color {
    #[default]
    None,
    One(Rgb),
    Points(Vec<Rgb>),
    Triangles(Vec<Rgb>),
}

#[derive(Clone, Debug, Default)]
pub struct Shape {
    pub points: Vec<Point>,
    /// One for each point, or none at all
    pub normals: Vec<[f32; 3]>,
    /// Without any, only the points are shown
    pub triangles: Vec<[u32; 3]>,
    pub color: Color,
}

impl Shape {
    /// Without the points that have no place (NaN), which scanners can write, and without the triangles that use them
    fn placed(mut self) -> Self {
        let good: Vec<bool> = self.points.iter().map(|p| p.iter().all(|v| v.is_finite())).collect();
        if good.iter().all(|g| *g) {
            return self;
        }
        let mut next = 0;
        let number: Vec<u32> = good.iter().map(|&g| { next += u32::from(g); next.wrapping_sub(1) }).collect();
        let stays: Vec<bool> = self.triangles.iter().map(|t| t.iter().all(|&i| good[i as usize])).collect();
        keep(&mut self.points, &good);
        keep(&mut self.normals, &good);
        match &mut self.color {
            Color::Points(all) => keep(all, &good),
            Color::Triangles(all) => keep(all, &stays),
            _ => {}
        }
        if !self.triangles.is_empty() {
            keep(&mut self.triangles, &stays);
            if self.triangles.is_empty() {
                return Self::default(); // a surface, and not a cloud of points
            }
        }
        self.triangles.iter_mut().flatten().for_each(|i| *i = number[*i as usize]);
        self
    }
}

fn keep<T>(all: &mut Vec<T>, stays: &[bool]) {
    let mut stays = stays.iter();
    all.retain(|_| *stays.next().unwrap_or(&true));
}

/// Shapes, and where they stand. The same shape can stand in many places
#[derive(Debug, Default)]
pub struct Scene {
    pub shapes: Vec<Shape>,
    pub placed: Vec<(usize, Matrix)>,
    /// From a 3D scanner. The 3D view then draws no outlines, and points as large as a surface needs them
    pub scan: bool,
}

pub fn times(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|i| {
        let (row, column) = (i / 4 * 4, i % 4);
        let sum: f64 = (0..3).map(|k| a[row + k] * b[4 * k + column]).sum();
        sum + if column == 3 { a[row + 3] } else { 0.0 }
    })
}

pub fn moved(m: &Matrix, p: &Point) -> Point {
    std::array::from_fn(|i| m[4 * i] * p[0] + m[4 * i + 1] * p[1] + m[4 * i + 2] * p[2] + m[4 * i + 3])
}

pub fn cross(a: &Point, b: &Point) -> Point {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn dot(a: &Point, b: &Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn minus(a: &Point, b: &Point) -> Point {
    std::array::from_fn(|i| a[i] - b[i])
}

/// Six digits that count
pub fn rounded(v: f64) -> f64 {
    format!("{v:.5e}").parse().unwrap_or(v)
}

impl Scene {
    pub fn add(&mut self, shape: Shape) {
        self.placed.push((self.shapes.len(), IDENTITY));
        self.shapes.push(shape.placed());
    }

    /// Every shape where it stands, in the size that `scale` gives. Leaves out empty ones and those with impossible
    /// coordinates
    pub fn parts(mut self, scale: f64) -> Vec<Shape> {
        let mut uses = vec![0; self.shapes.len()];
        for (shape, _) in &self.placed {
            uses[*shape] += 1;
        }
        let mut out = Vec::with_capacity(self.placed.len());
        for (shape, place) in &self.placed {
            uses[*shape] -= 1;
            let mut part = if uses[*shape] == 0 {
                std::mem::take(&mut self.shapes[*shape])
            } else {
                self.shapes[*shape].clone()
            };
            if *place != IDENTITY || scale != 1.0 {
                for p in &mut part.points {
                    *p = moved(place, p).map(|v| v * scale);
                }
            }
            if !part.points.is_empty() && part.points.iter().flatten().all(|v| v.is_finite()) {
                out.push(part);
            }
        }
        out
    }

    /// The model for the 3D view, in the numbers of the file
    pub fn glb(&self) -> Vec<u8> {
        let mut doc = json!({"asset": {"version": "2.0"}, "scene": 0});
        let mut lists: Map<String, Value> =
            ["accessors", "bufferViews", "meshes", "nodes"].map(|n| (n.to_string(), json!([]))).into_iter().collect();
        let mut materials = Vec::new();
        let mut numbers: Vec<u8> = Vec::new();
        for shape in &self.shapes {
            let split;
            let shape = if let Color::Triangles(colors) = &shape.color {
                split = by_color(shape, colors);
                &split
            } else {
                shape
            };
            let mut add = |bytes: &[u8], kind: u32, form: &str, count: usize, more: Value| {
                let view = json!({"buffer": 0, "byteOffset": numbers.len(), "byteLength": bytes.len()});
                numbers.extend(bytes);
                numbers.resize(numbers.len().next_multiple_of(4), 0);
                let views = lists["bufferViews"].as_array_mut().expect("a list");
                views.push(view);
                let mut entry = json!({"bufferView": views.len() - 1, "componentType": kind, "type": form,
                    "count": count});
                entry.as_object_mut().expect("an object").append(&mut more.as_object().cloned().unwrap_or_default());
                let all = lists["accessors"].as_array_mut().expect("a list");
                all.push(entry);
                all.len() - 1
            };
            let points: Vec<[f32; 3]> = shape.points.iter().map(|p| p.map(|v| v as f32)).collect();
            let low = points.iter().fold([f32::INFINITY; 3], |a, p| std::array::from_fn(|i| a[i].min(p[i])));
            let high = points.iter().fold([f32::NEG_INFINITY; 3], |a, p| std::array::from_fn(|i| a[i].max(p[i])));
            let count = points.len();
            let mut attributes = Map::new();
            let at = add(bytemuck::cast_slice(&points), 5126, "VEC3", count, json!({"min": low, "max": high}));
            attributes.insert("POSITION".into(), json!(at));
            if shape.normals.len() == count {
                attributes.insert("NORMAL".into(),
                    json!(add(bytemuck::cast_slice(&shape.normals), 5126, "VEC3", count, json!({}))));
            }
            if let Color::Points(colors) = &shape.color {
                let light: Vec<[u16; 4]> = colors.iter().map(|c| {
                    let [r, g, b] = c.map(|v| (glb::light(f64::from(v) / 255.0) * 65535.0).round() as u16);
                    [r, g, b, 65535]
                }).collect();
                let kind = json!({"normalized": true});
                attributes.insert("COLOR_0".into(), json!(add(bytemuck::cast_slice(&light), 5123, "VEC4", count, kind)));
            }
            let mut primitive = json!({"attributes": attributes});
            if shape.triangles.is_empty() {
                primitive["mode"] = json!(0);
            } else {
                primitive["indices"] = json!(add(bytemuck::cast_slice(&shape.triangles), 5125, "SCALAR",
                    3 * shape.triangles.len(), json!({})));
            }
            if let Color::One(color) = shape.color {
                let [r, g, b] = color.map(|v| glb::light(f64::from(v) / 255.0));
                primitive["material"] = json!(materials.len());
                materials.push(json!({"pbrMetallicRoughness": {"baseColorFactor": [r, g, b, 1], "metallicFactor": 0}}));
            }
            lists["meshes"].as_array_mut().expect("a list").push(json!({"primitives": [primitive]}));
        }
        for (shape, m) in &self.placed {
            let mut node = json!({"mesh": shape});
            if *m != IDENTITY {
                node["matrix"] = json!([m[0], m[4], m[8], 0, m[1], m[5], m[9], 0, m[2], m[6], m[10], 0, m[3], m[7],
                    m[11], 1]);
            }
            let points = &self.shapes[*shape];
            if self.scan && points.triangles.is_empty() {
                node["extras"] = json!({"spacing": spacing(&points.points)});
            }
            lists["nodes"].as_array_mut().expect("a list").push(node);
        }
        doc["scenes"] = json!([{"nodes": (0..self.placed.len()).collect::<Vec<_>>()}]);
        if self.scan {
            doc["scenes"][0]["extras"] = json!({"scan": true});
        }
        doc["buffers"] = json!([{"byteLength": numbers.len()}]);
        if !materials.is_empty() {
            doc["materials"] = json!(materials);
        }
        doc.as_object_mut().expect("an object").append(&mut lists);
        glb::join(&doc, &numbers)
    }
}

/// The usual distance from a point to the next one, from about a hundred of them
fn spacing(points: &[Point]) -> f64 {
    let mut found: Vec<f64> = points.iter().enumerate().step_by((points.len() / 100).max(1)).map(|(i, p)| {
        let others = points.iter().enumerate().filter(|(k, _)| *k != i);
        others.map(|(_, q)| dot(&minus(p, q), &minus(p, q))).fold(f64::INFINITY, f64::min)
    }).collect();
    found.sort_unstable_by(f64::total_cmp);
    found.get(found.len() / 2).filter(|v| v.is_finite()).map_or(0.0, |v| v.sqrt())
}

/// The same shape with a colour for each point. Points between triangles of different colours are doubled
fn by_color(shape: &Shape, colors: &[Rgb]) -> Shape {
    let mut out = Shape::default();
    let mut known: FxHashMap<(u32, Rgb), u32> = FxHashMap::default();
    let mut each = Vec::new();
    for (triangle, &color) in shape.triangles.iter().zip(colors) {
        out.triangles.push(triangle.map(|old| {
            *known.entry((old, color)).or_insert_with(|| {
                out.points.push(shape.points[old as usize]);
                if let Some(normal) = shape.normals.get(old as usize) {
                    out.normals.push(*normal);
                }
                each.push(color);
                each.len() as u32 - 1
            })
        }));
    }
    out.color = Color::Points(each);
    out
}

/// What is known about a model from its triangles or points
pub fn facts(parts: &[Shape], unit: Option<&str>) -> Result<Map<String, Value>, String> {
    let (low, high) = bounds(parts);
    let size = minus(&high, &low);
    if !size.iter().all(|v| v.is_finite()) {
        return Err("The file contains impossible coordinates".into());
    }
    let triangles: usize = parts.iter().map(|p| p.triangles.len()).sum();
    let mut out = Map::new();
    out.insert("size".into(), json!(size.map(rounded)));
    out.insert("unit".into(), json!(unit));
    out.insert("parts".into(), json!(parts.len()));
    out.insert("triangles".into(), json!(triangles));
    if triangles == 0 {
        out.insert("points".into(), json!(parts.iter().map(|p| p.points.len()).sum::<usize>()));
    }
    Ok(out)
}

pub fn bounds(parts: &[Shape]) -> (Point, Point) {
    let mut out = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in parts.iter().flat_map(|p| &p.points) {
        for i in 0..3 {
            out.0[i] = out.0[i].min(p[i]);
            out.1[i] = out.1[i].max(p[i]);
        }
    }
    out
}

/// The volume of all parts, or None if any of them is open
pub fn volume(parts: &[Shape]) -> Option<f64> {
    if parts.iter().map(|p| p.triangles.len()).sum::<usize>() > VOLUME_LIMIT {
        return None;
    }
    let mut total = 0.0;
    for part in parts {
        if part.triangles.is_empty() {
            return None;
        }
        let same = joined(&part.points);
        let mut edges: Vec<(u32, u32, bool)> = Vec::with_capacity(3 * part.triangles.len());
        for t in &part.triangles {
            let [a, b, c] = t.map(|i| same[i as usize]);
            edges.extend([(a, b), (b, c), (c, a)].map(|(a, b)| (a.min(b), a.max(b), a < b)));
        }
        edges.sort_unstable();
        // At each edge two triangles meet, and both have their outside on the same side
        if edges.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)).any(|e| e.len() != 2 || e[0].2 == e[1].2) {
            return None;
        }
        // From a corner of the part, so that a place far away costs no precision
        let start = part.points[0];
        let sum: f64 = part.triangles.iter().map(|t| {
            let [a, b, c] = t.map(|i| minus(&part.points[i as usize], &start));
            dot(&a, &cross(&b, &c))
        }).sum();
        total += (sum / 6.0).abs();
    }
    Some(total).filter(|v| *v > 0.0 && v.is_finite())
}

/// Points with the same numbers here are at the same place
fn place(p: &Point) -> [i64; 3] {
    p.map(|v| if v.abs() < 1e10 { (v * 1e8).round() as i64 } else { v.to_bits() as i64 })
}

/// For each point the number of the first one at the same place
pub fn joined(points: &[Point]) -> Vec<u32> {
    let mut known: FxHashMap<[i64; 3], u32> = FxHashMap::default();
    known.reserve(points.len() / 2);
    points.iter().enumerate().map(|(i, p)| *known.entry(place(p)).or_insert(i as u32)).collect()
}

/// Join points at the same place, and leave out triangles with impossible coordinates. For STL files, which store every
/// corner once for each triangle
pub fn merged(points: &[Point]) -> Shape {
    let mut known: FxHashMap<[i64; 3], u32> = FxHashMap::default();
    let mut out = Shape::default();
    for corners in points.as_chunks::<3>().0 {
        if corners.iter().flatten().all(|v| v.is_finite()) {
            out.triangles.push(corners.map(|p| {
                *known.entry(place(&p)).or_insert_with(|| {
                    out.points.push(p);
                    out.points.len() as u32 - 1
                })
            }));
        }
    }
    out
}
