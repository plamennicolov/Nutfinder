//! Reads GLB files as OpenCASCADE and Blender write them: only triangles, points and plain colours.

use serde_json::Value;

use crate::exact::Matrix;
use crate::glb::{screen, split};
use crate::scene::{times, Color, Scene, Shape, IDENTITY};

const DAMAGED: &str = "The 3D model is damaged";
/// Levels of nodes in nodes
const DEEPEST: usize = 200;

type Result<T> = std::result::Result<T, String>;

pub fn read(glb: &[u8]) -> Result<Scene> {
    let (doc, data) = split(glb)?;
    let file = File { doc: &doc, data };
    let mut scene = Scene::default();
    // The shapes of each mesh
    let mut meshes = Vec::new();
    for mesh in list(&doc["meshes"]) {
        let first = scene.shapes.len();
        for primitive in list(&mesh["primitives"]) {
            scene.shapes.extend(file.shape(primitive)?);
        }
        meshes.push(first..scene.shapes.len());
    }
    let mut nodes: Vec<(u64, Matrix, usize)> = list(&doc["scenes"][number(&doc["scene"]).unwrap_or(0)]["nodes"]).iter()
        .filter_map(Value::as_u64).map(|n| (n, IDENTITY, 0)).collect();
    while let Some((n, place, depth)) = nodes.pop() {
        if depth > DEEPEST {
            return Err(DAMAGED.into());
        }
        let node = &doc["nodes"][n as usize];
        let place = times(&place, &matrix(node));
        if let Some(shapes) = number(&node["mesh"]).and_then(|m| meshes.get(m)) {
            scene.placed.extend(shapes.clone().map(|s| (s, place)));
        }
        nodes.extend(list(&node["children"]).iter().filter_map(Value::as_u64).map(|n| (n, place, depth + 1)));
    }
    Ok(scene)
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn number(v: &Value) -> Option<usize> {
    v.as_u64().map(|n| n as usize)
}

fn numbers<const N: usize>(v: &Value) -> Option<[f64; N]> {
    let found: Vec<f64> = list(v).iter().filter_map(Value::as_f64).collect();
    found.try_into().ok()
}

fn matrix(node: &Value) -> Matrix {
    if let Some(m) = numbers::<16>(&node["matrix"]) {
        return std::array::from_fn(|i| m[i % 4 * 4 + i / 4]);
    }
    let [tx, ty, tz] = numbers(&node["translation"]).unwrap_or([0.0; 3]);
    let [x, y, z, w] = numbers(&node["rotation"]).unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let [a, b, c] = numbers(&node["scale"]).unwrap_or([1.0; 3]);
    [
        (1.0 - 2.0 * (y * y + z * z)) * a, 2.0 * (x * y - z * w) * b, 2.0 * (x * z + y * w) * c, tx,
        2.0 * (x * y + z * w) * a, (1.0 - 2.0 * (x * x + z * z)) * b, 2.0 * (y * z - x * w) * c, ty,
        2.0 * (x * z - y * w) * a, 2.0 * (y * z + x * w) * b, (1.0 - 2.0 * (x * x + y * y)) * c, tz,
    ]
}

struct File<'a> {
    doc: &'a Value,
    data: &'a [u8],
}

impl File<'_> {
    /// None for lines and the like
    fn shape(&self, primitive: &Value) -> Result<Option<Shape>> {
        let triangles = match primitive["mode"].as_u64().unwrap_or(4) {
            4 => true,
            0 => false,
            _ => return Ok(None),
        };
        let attributes = &primitive["attributes"];
        let Some(at) = number(&attributes["POSITION"]) else { return Ok(None) };
        let points: Vec<_> = self.values(at)?.into_iter().map(|v| [v[0], v[1], v[2]]).collect();
        let normals = match number(&attributes["NORMAL"]) {
            Some(n) => self.values(n)?.into_iter().map(|v| [v[0] as f32, v[1] as f32, v[2] as f32]).collect(),
            None => Vec::new(),
        };
        let mut shape = Shape { points, normals, ..Shape::default() };
        if triangles {
            let order: Vec<u32> = match number(&primitive["indices"]) {
                Some(n) => self.values(n)?.into_iter().map(|v| v[0] as u32).collect(),
                None => (0..shape.points.len() as u32).collect(),
            };
            if order.iter().any(|&i| i as usize >= shape.points.len()) {
                return Err(DAMAGED.into());
            }
            shape.triangles = order.as_chunks::<3>().0.to_vec();
        }
        let material = number(&primitive["material"]).map(|n| &self.doc["materials"][n]["pbrMetallicRoughness"]);
        if let Some(factor) = material.and_then(|m| numbers::<4>(&m["baseColorFactor"])) {
            shape.color = Color::One([factor[0], factor[1], factor[2]].map(screen));
        } else if let Some(n) = number(&attributes["COLOR_0"]) {
            let colors = self.values(n)?;
            if colors.len() == shape.points.len() {
                shape.color = Color::Points(colors.into_iter().map(|c| [c[0], c[1], c[2]].map(screen)).collect());
            }
        }
        Ok(Some(shape))
    }

    /// Up to four numbers for each point
    fn values(&self, accessor: usize) -> Result<Vec<[f64; 4]>> {
        let accessor = &self.doc["accessors"][accessor];
        let view = &self.doc["bufferViews"][number(&accessor["bufferView"]).ok_or(DAMAGED)?];
        let count = number(&accessor["count"]).ok_or(DAMAGED)?;
        let kind = accessor["componentType"].as_u64().ok_or(DAMAGED)?;
        let normalized = accessor["normalized"].as_bool().unwrap_or(false);
        let (width, most) = match kind {
            5120 => (1, 127.0),
            5121 => (1, 255.0),
            5122 => (2, 32767.0),
            5123 => (2, 65535.0),
            5125 | 5126 => (4, 1.0),
            _ => return Err(DAMAGED.into()),
        };
        let wide = match accessor["type"].as_str() {
            Some("SCALAR") => 1,
            Some("VEC2") => 2,
            Some("VEC3") => 3,
            Some("VEC4") => 4,
            _ => return Err(DAMAGED.into()),
        };
        let start = number(&view["byteOffset"]).unwrap_or(0) + number(&accessor["byteOffset"]).unwrap_or(0);
        let step = number(&view["byteStride"]).unwrap_or(width * wide);
        let end = count.checked_sub(1).map_or(Some(start), |n| start.checked_add(n.checked_mul(step)? + width * wide));
        if end.is_none_or(|end| end > self.data.len()) {
            return Err(DAMAGED.into());
        }
        Ok((0..count).map(|i| {
            let mut out = [0.0; 4];
            for (k, v) in out.iter_mut().enumerate().take(wide) {
                let b = &self.data[start + i * step + k * width..][..width];
                *v = match kind {
                    5120 => f64::from(b[0] as i8),
                    5121 => f64::from(b[0]),
                    5122 => f64::from(i16::from_le_bytes([b[0], b[1]])),
                    5123 => f64::from(u16::from_le_bytes([b[0], b[1]])),
                    5125 => f64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
                    _ => f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
                };
                if normalized {
                    *v = (*v / most).max(-1.0);
                }
            }
            out
        }).collect())
    }
}
