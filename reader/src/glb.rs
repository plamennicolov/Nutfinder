//! GLB files: one block of JSON that describes the model, then one block of numbers.

use serde_json::{json, Value};

/// Name of the node that holds the lines
pub const EDGES: &str = "cad-edges";

/// A colour value from 0 to 1 as the intensity of light, which is how these files store colours
pub fn light(v: f64) -> f64 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// The opposite of `light`, as a screen gets it
pub fn screen(v: f64) -> u8 {
    let v = if v <= 0.003_130_8 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    (255.0 * v.clamp(0.0, 1.0)).round() as u8
}

/// The JSON and the numbers of a GLB file
pub fn split(glb: &[u8]) -> Result<(Value, &[u8]), String> {
    let wrong = || "The 3D model is damaged".to_string();
    let length = |at: usize| -> Option<usize> {
        Some(u32::from_le_bytes(glb.get(at..at + 4)?.try_into().ok()?) as usize)
    };
    if glb.get(..4) != Some(b"glTF") {
        return Err(wrong());
    }
    let size = length(12).ok_or_else(wrong)?;
    let text = glb.get(20..20 + size).ok_or_else(wrong)?;
    let start = 28 + size;
    let numbers = length(20 + size).and_then(|n| glb.get(start..start + n)).unwrap_or(&[]);
    Ok((serde_json::from_slice(text).map_err(|e| e.to_string())?, numbers))
}

pub fn join(doc: &Value, numbers: &[u8]) -> Vec<u8> {
    let mut text = doc.to_string().into_bytes();
    text.resize(text.len().next_multiple_of(4), b' ');
    let full = numbers.len().next_multiple_of(4);
    let mut out = Vec::with_capacity(28 + text.len() + full);
    out.extend(b"glTF");
    for n in [2, 28 + text.len() + full, text.len()] {
        out.extend((n as u32).to_le_bytes());
    }
    out.extend(b"JSON");
    out.extend(&text);
    out.extend((full as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(numbers);
    out.resize(28 + text.len() + full, 0);
    out
}

/// Add the edges, given in millimetres, as one more node that holds only line segments, in metres like the rest
pub fn with_lines(glb: &[u8], lines: &[[f64; 6]]) -> Result<Vec<u8>, String> {
    if lines.is_empty() {
        return Ok(glb.to_vec());
    }
    let (mut doc, numbers) = split(glb)?;
    let mut numbers = numbers.to_vec();
    numbers.resize(numbers.len().next_multiple_of(4), 0);
    let start = numbers.len();
    let (mut low, mut high) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for point in lines.iter().flat_map(|l| l.as_chunks::<3>().0) {
        for (axis, v) in point.iter().enumerate() {
            let v = (v / 1000.0) as f32;
            low[axis] = low[axis].min(v);
            high[axis] = high[axis].max(v);
            numbers.extend(v.to_le_bytes());
        }
    }
    let view = push(&mut doc, "bufferViews",
        json!({"buffer": 0, "byteOffset": start, "byteLength": numbers.len() - start, "target": 34962}))?;
    let accessor = push(&mut doc, "accessors", json!({"bufferView": view, "componentType": 5126,
        "count": 2 * lines.len(), "type": "VEC3", "min": low, "max": high}))?;
    let mesh = push(&mut doc, "meshes", json!({"primitives": [{"attributes": {"POSITION": accessor}, "mode": 1}]}))?;
    let node = push(&mut doc, "nodes", json!({"name": EDGES, "mesh": mesh}))?;
    let scene = doc.get("scene").and_then(Value::as_u64).unwrap_or(0) as usize;
    doc["scenes"][scene]["nodes"].as_array_mut().ok_or("The 3D model has no scene")?.push(json!(node));
    doc["buffers"][0]["byteLength"] = json!(numbers.len());
    Ok(join(&doc, &numbers))
}

/// Append to one of the lists of the document. Returns the number of the new entry
fn push(doc: &mut Value, list: &str, entry: Value) -> Result<usize, String> {
    let list = doc[list].as_array_mut().ok_or("The 3D model is incomplete")?;
    list.push(entry);
    Ok(list.len() - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_become_a_node_of_their_own() {
        let doc = json!({"asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": []}], "nodes": [], "meshes": [],
            "accessors": [], "bufferViews": [], "buffers": [{"byteLength": 3}]});
        let out = with_lines(&join(&doc, &[1, 2, 3]), &[[0.0, 0.0, 0.0, 1000.0, -2000.0, 500.0]]).unwrap();
        assert_eq!(out.len() % 4, 0);
        assert_eq!(u32::from_le_bytes(out[8..12].try_into().unwrap()) as usize, out.len());
        let (doc, numbers) = split(&out).unwrap();
        assert_eq!(doc["nodes"][0]["name"], EDGES);
        assert_eq!(doc["scenes"][0]["nodes"], json!([0]));
        assert_eq!(doc["accessors"][0]["min"], json!([0.0, -2.0, 0.0]));
        assert_eq!(doc["accessors"][0]["count"], 2);
        assert_eq!(doc["bufferViews"][0]["byteOffset"], 4);
        assert_eq!(numbers.len(), 4 + 24);
    }

    #[test]
    fn a_damaged_model_is_an_error() {
        assert!(split(b"glTF").is_err());
        assert!(split(b"nothing here at all, not a model").is_err());
    }
}
