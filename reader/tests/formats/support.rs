//! The reader as the tests use it, the files they give it, and a look at its results

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

use image::RgbaImage;
use serde_json::{json, Value};

const PROGRAM: &str = env!("CARGO_BIN_EXE_nutfinder-reader");

pub type Point = [f64; 3];

/// A box of 10 x 20 x 30 mm
pub const STEP: &str = include_str!("../data/box.step");
pub const BREP: &[u8] = include_bytes!("../data/box.brep");
pub const BINARY_BREP: &[u8] = include_bytes!("../data/box-binary.brep");

/// A folder that is removed at the end
pub struct Folder(PathBuf);

impl Folder {
    pub fn new() -> Self {
        static NUMBER: AtomicUsize = AtomicUsize::new(0);
        let name = format!("nutfinder-formats-{}-{}", std::process::id(), NUMBER.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir(&path).unwrap();
        Folder(path)
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// Put a file into the folder
    pub fn file(&self, name: &str, data: impl AsRef<[u8]>) -> PathBuf {
        let path = self.path(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, data).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Running {
    child: Child,
    output: BufReader<ChildStdout>,
}

impl Drop for Running {
    fn drop(&mut self) {
        drop(self.child.stdin.take()); // it ends when its input does
        let _ = self.child.wait();
    }
}

/// A reader, started when it is first asked, and a folder for its files
pub struct Reader {
    running: Option<Running>,
    /// For what stands in for cadmpeg and Blender, see examples/stand_in.rs. Without it, neither is there
    stand_in: Option<String>,
    pub folder: Folder,
}

/// What the reader says about a file
#[derive(Debug)]
pub struct Found {
    pub facts: Value,
    pub picture: Vec<u8>,
    pub model: Vec<u8>,
}

impl Found {
    pub fn seen(&self) -> RgbaImage {
        open(&self.picture)
    }

    /// One of the facts, 0 if it is missing
    pub fn number(&self, name: &str) -> f64 {
        self.facts[name].as_f64().unwrap_or(0.0)
    }

    pub fn has(&self, name: &str) -> bool {
        self.facts.get(name).is_some()
    }

    pub fn size(&self) -> Point {
        serde_json::from_value(self.facts["size"].clone()).unwrap()
    }
}

impl Reader {
    pub fn new() -> Self {
        Reader { running: None, stand_in: None, folder: Folder::new() }
    }

    pub fn with(stand_in: &str) -> Self {
        Reader { stand_in: Some(stand_in.into()), ..Reader::new() }
    }

    /// The answer, a picture and a model
    pub fn ask(&mut self, source: &Path, more: Value) -> Result<(Value, Vec<u8>, Vec<u8>), String> {
        let mut request = json!({"source": source, "ext": source.extension().unwrap().to_str().unwrap().to_lowercase()});
        if self.stand_in.is_some() {
            let program = Path::new(PROGRAM).with_file_name("examples").join("stand_in")
                .with_extension(std::env::consts::EXE_EXTENSION);
            assert!(program.is_file(), "{} is missing: run all tests, not only these", program.display());
            request["cadmpeg"] = json!(program);
            request["blender"] = json!(program);
        }
        request.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let running = self.running.get_or_insert_with(|| {
            let work = self.folder.path("work");
            std::fs::create_dir(&work).unwrap();
            let mut child = Command::new(PROGRAM).arg(&work)
                .env("STAND_IN", self.stand_in.as_deref().unwrap_or("fail")).env("STAND_IN_ASKED", &self.folder.0)
                .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
            let output = BufReader::new(child.stdout.take().unwrap());
            Running { child, output }
        });
        writeln!(running.child.stdin.as_ref().unwrap(), "{request}").unwrap();
        let mut line = String::new();
        running.output.read_line(&mut line).unwrap();
        assert!(!line.is_empty(), "the reader crashed");
        let answer: Value = serde_json::from_str(&line).unwrap();
        if let Some(reason) = answer["error"].as_str() {
            return Err(reason.into());
        }
        let mut take = |name: &str| {
            let mut data = vec![0; answer[name].as_u64().unwrap_or(0) as usize];
            running.output.read_exact(&mut data).unwrap();
            data
        };
        let picture = take("picture");
        for style in ["plain", "wire", "hidden"] { // the same in the other styles, which no test here looks at
            take(style);
        }
        let model = take("model");
        Ok((answer, picture, model))
    }

    pub fn read(&mut self, source: &Path, more: Value) -> Result<Found, String> {
        let (mut answer, picture, model) = self.ask(source, more)?;
        Ok(Found { facts: answer["facts"].take(), picture, model })
    }

    /// Everything about a new file with these contents
    pub fn show(&mut self, name: &str, data: impl AsRef<[u8]>) -> Result<Found, String> {
        let source = self.folder.file(name, data);
        self.read(&source, json!({"picture": true, "model": true}))
    }

    /// The same without a picture, which takes long
    pub fn model(&mut self, name: &str, data: impl AsRef<[u8]>) -> Result<Found, String> {
        let source = self.folder.file(name, data);
        self.read(&source, json!({"model": true}))
    }

    pub fn names(&mut self, name: &str, data: impl AsRef<[u8]>) -> Vec<String> {
        let source = self.folder.file(name, data);
        serde_json::from_value(self.ask(&source, json!({"names": true})).unwrap().0["names"].take()).unwrap()
    }
}

#[track_caller]
pub fn near(a: f64, b: f64, difference: f64) {
    assert!((a - b).abs() <= difference, "{a} is not {b}");
}

#[track_caller]
pub fn all_near(a: &[f64], b: &[f64], difference: f64) {
    assert!(a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() <= difference), "{a:?} is not {b:?}");
}

/// Everything about a folder that must stay the same: names, times and contents
pub fn tree(folder: &Path) -> BTreeMap<PathBuf, (SystemTime, Vec<u8>)> {
    let changed = |path: &Path| std::fs::metadata(path).unwrap().modified().unwrap();
    let mut out = BTreeMap::from([(folder.to_path_buf(), (changed(folder), Vec::new()))]);
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(tree(&path));
        } else {
            out.insert(path.clone(), (changed(&path), std::fs::read(&path).unwrap()));
        }
    }
    out
}

// ---- Files ----

/// Points and triangles
#[derive(Clone, Default)]
pub struct Mesh {
    pub points: Vec<Point>,
    pub triangles: Vec<[u32; 3]>,
}

impl Mesh {
    /// A box around the origin
    pub fn block(size: Point) -> Self {
        let points = (0..8).map(|i| [0, 1, 2].map(|axis| size[axis] * if i >> axis & 1 == 1 { 0.5 } else { -0.5 }));
        let sides = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        let triangles = sides.iter().flat_map(|&[a, b, c, d]| [[a, b, c], [a, c, d]]).collect();
        Mesh { points: points.collect(), triangles }
    }

    /// A ball of radius 1, made from triangles of about the same size by cutting each into four, `times` times
    pub fn ball(times: usize) -> Self {
        let mut ball = Mesh {
            points: vec![[1., 0., 0.], [-1., 0., 0.], [0., 1., 0.], [0., -1., 0.], [0., 0., 1.], [0., 0., -1.]],
            triangles: vec![[0, 2, 4], [2, 1, 4], [1, 3, 4], [3, 0, 4], [2, 0, 5], [1, 2, 5], [3, 1, 5], [0, 3, 5]],
        };
        for _ in 0..times {
            let mut middles = BTreeMap::new();
            let points = &mut ball.points;
            let mut middle = |a: u32, b: u32| *middles.entry((a.min(b), a.max(b))).or_insert_with(|| {
                let sum: Point = std::array::from_fn(|i| points[a as usize][i] + points[b as usize][i]);
                let length = sum.iter().map(|v| v * v).sum::<f64>().sqrt();
                points.push(sum.map(|v| v / length));
                points.len() as u32 - 1
            });
            ball.triangles = ball.triangles.iter().flat_map(|&[a, b, c]| {
                let [d, e, f] = [middle(a, b), middle(b, c), middle(c, a)];
                [[a, d, f], [d, b, e], [f, e, c], [d, e, f]]
            }).collect();
        }
        ball
    }

    pub fn corners(&self) -> impl Iterator<Item = [Point; 3]> + '_ {
        self.triangles.iter().map(|t| t.map(|i| self.points[i as usize]))
    }

    pub fn stl(&self) -> Vec<u8> {
        let mut out = vec![0; 80];
        out.extend((self.triangles.len() as u32).to_le_bytes());
        for corners in self.corners() {
            out.extend([0; 12]);
            out.extend(corners.iter().flatten().flat_map(|v| (*v as f32).to_le_bytes()));
            out.extend([0; 2]);
        }
        out
    }

    pub fn obj(&self) -> Vec<u8> {
        let points = self.points.iter().map(|[x, y, z]| format!("v {x} {y} {z}\n"));
        let triangles = self.triangles.iter().map(|t| {
            let [a, b, c] = t.map(|i| i + 1);
            format!("f {a} {b} {c}\n")
        });
        points.chain(triangles).collect::<String>().into_bytes()
    }

    pub fn ply(&self) -> Vec<u8> {
        self.painted(&[], &[])
    }

    /// A PLY file with a colour for each point, for each triangle, or without
    pub fn painted(&self, points: &[[u8; 3]], triangles: &[[u8; 3]]) -> Vec<u8> {
        let color = "property uchar red\nproperty uchar green\nproperty uchar blue\n";
        let mut head = format!("ply\nformat binary_little_endian 1.0\nelement vertex {}\n", self.points.len());
        head += "property float x\nproperty float y\nproperty float z\n";
        head += if points.is_empty() { "" } else { color };
        if !self.triangles.is_empty() {
            head += &format!("element face {}\nproperty list uchar uint vertex_indices\n", self.triangles.len());
            head += if triangles.is_empty() { "" } else { color };
        }
        let mut out = (head + "end_header\n").into_bytes();
        for (i, point) in self.points.iter().enumerate() {
            out.extend(point.iter().flat_map(|v| (*v as f32).to_le_bytes()));
            out.extend(points.get(i).into_iter().flatten());
        }
        for (i, triangle) in self.triangles.iter().enumerate() {
            out.push(3);
            out.extend(triangle.iter().flat_map(|v| v.to_le_bytes()));
            out.extend(triangles.get(i).into_iter().flatten());
        }
        out
    }

    pub fn glb(&self) -> Vec<u8> {
        let mut numbers: Vec<u8> = self.points.iter().flatten().flat_map(|v| (*v as f32).to_le_bytes()).collect();
        let first = numbers.len();
        numbers.extend(self.triangles.iter().flatten().flat_map(|v| v.to_le_bytes()));
        let mut text = json!({"asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1}]}],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "type": "VEC3", "count": self.points.len()},
                {"bufferView": 1, "componentType": 5125, "type": "SCALAR", "count": 3 * self.triangles.len()}],
            "bufferViews": [{"buffer": 0, "byteOffset": 0, "byteLength": first},
                {"buffer": 0, "byteOffset": first, "byteLength": numbers.len() - first}],
            "buffers": [{"byteLength": numbers.len()}]}).to_string();
        while !text.len().is_multiple_of(4) {
            text.push(' ');
        }
        let number = |n: usize| (n as u32).to_le_bytes();
        [b"glTF", &number(2)[..], &number(28 + text.len() + numbers.len()), &number(text.len()), b"JSON", text.as_bytes(),
            &number(numbers.len()), b"BIN\0", &numbers].concat()
    }
}

/// Meshes as a 3MF file, each moved along x
pub fn three_mf(meshes: &[(&Mesh, f64)]) -> Vec<u8> {
    let (mut objects, mut items) = (String::new(), String::new());
    for (i, (mesh, x)) in meshes.iter().enumerate() {
        let points: String = mesh.points.iter().map(|[x, y, z]| format!(r#"<vertex x="{x}" y="{y}" z="{z}"/>"#)).collect();
        let triangles: String =
            mesh.triangles.iter().map(|[a, b, c]| format!(r#"<triangle v1="{a}" v2="{b}" v3="{c}"/>"#)).collect();
        objects += &format!(r#"<object id="{}" type="model"><mesh><vertices>{points}</vertices><triangles>{triangles}</triangles></mesh></object>"#, i + 1);
        items += &format!(r#"<item objectid="{}" transform="1 0 0 0 1 0 0 0 1 {x} 0 0"/>"#, i + 1);
    }
    let model = format!("<?xml version=\"1.0\"?><model unit=\"millimeter\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing\
        /core/2015/02\"><resources>{objects}</resources><build>{items}</build></model>");
    let relations = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel" Target="/3D/3dmodel.model"/></Relationships>"#;
    zip(&[("_rels/.rels", relations.as_bytes()), ("3D/3dmodel.model", model.as_bytes())])
}

pub fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in files {
        out.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(data).unwrap();
    }
    out.finish().unwrap().into_inner()
}

/// The box as a STEP file in another size
pub fn step(size: Point) -> String {
    STEP.lines().map(|line| match line.split_once("CARTESIAN_POINT('',(") {
        Some((start, values)) => {
            let old: Vec<f64> = values.trim_end_matches("));").split(',').map(|v| v.parse().unwrap()).collect();
            let [x, y, z] = [0, 1, 2].map(|i| old[i] / [10.0, 20.0, 30.0][i] * size[i]);
            format!("{start}CARTESIAN_POINT('',({x:?},{y:?},{z:?}));\n")
        }
        None => format!("{line}\n"),
    }).collect()
}

/// The parts of a SolidWorks file that hold pictures
pub fn solidworks(sections: &[(&str, &[u8])]) -> Vec<u8> {
    const START: &[u8] = &[0x14, 0, 6, 0, 8, 0];
    let mut out = vec![1, 2, 3, 4, 5, 6, 7, 4];
    out.extend([0; 20]);
    for (name, body) in sections {
        let mut press = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        press.write_all(body).unwrap();
        let packed = press.finish().unwrap();
        out.extend(START);
        out.extend([0; 8]);
        out.extend([packed.len(), body.len(), name.len()].iter().flat_map(|n| (*n as u32).to_le_bytes()));
        out.extend(name.bytes().map(|b| b.rotate_left(4)));
        out.extend(packed);
    }
    out.extend(START);
    out.extend([0xff; 40]);
    out
}

pub fn png(width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image::RgbImage::from_pixel(width, height, image::Rgb(color)).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

// ---- Results ----

/// A picture of the reader, WebP or PNG
pub fn open(data: &[u8]) -> RgbaImage {
    if data.starts_with(b"\x89PNG") {
        return image::load_from_memory(data).unwrap().into_rgba8();
    }
    let (mut width, mut height) = (0, 0);
    // SAFETY: the decoder gets the length of the data. Its result has 4 bytes for each point, and is freed once
    unsafe {
        let found = libwebp_sys::WebPDecodeRGBA(data.as_ptr(), data.len(), &mut width, &mut height);
        assert!(!found.is_null(), "not a picture");
        let pixels = std::slice::from_raw_parts(found, 4 * width as usize * height as usize).to_vec();
        libwebp_sys::WebPFree(found.cast());
        RgbaImage::from_raw(width as u32, height as u32, pixels).unwrap()
    }
}

/// First and last column and row of the pixels that `fits` chooses: left, top, right, bottom
pub fn bounds(picture: &RgbaImage, fits: impl Fn([u8; 4]) -> bool) -> [u32; 4] {
    picture.enumerate_pixels().filter(|(.., p)| fits(p.0)).fold([u32::MAX, u32::MAX, 0, 0], |[a, b, c, d], (x, y, _)| {
        [a.min(x), b.min(y), c.max(x), d.max(y)]
    })
}

/// The average red, green and blue of the solid pixels
pub fn main_color(picture: &RgbaImage) -> [f64; 3] {
    let solid: Vec<_> = picture.pixels().filter(|p| p.0[3] > 250).collect();
    [0, 1, 2].map(|i| solid.iter().map(|p| f64::from(p.0[i])).sum::<f64>() / solid.len() as f64)
}

/// A model of the reader, with everything where it stands and in the numbers of the file, which are metres for exact shapes
#[derive(Default)]
pub struct Model {
    pub document: Value,
    pub points: Vec<Point>,
    pub triangles: Vec<[Point; 3]>,
    pub lines: Vec<[Point; 2]>,
}

/// The place of a node that is not moved
const STILL: [f64; 16] = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];

impl Model {
    pub fn new(glb: &[u8]) -> Self {
        let size = |at: usize| u32::from_le_bytes(glb[at..at + 4].try_into().unwrap()) as usize;
        assert_eq!((&glb[..4], size(8)), (&b"glTF"[..], glb.len()));
        let document: Value = serde_json::from_slice(&glb[20..20 + size(12)]).unwrap();
        let mut out = Model::default();
        for node in document["scenes"][0]["nodes"].as_array().unwrap() {
            out.add(&document, &glb[28 + size(12)..], node, &STILL);
        }
        Model { document, ..out }
    }

    /// `above`: the place of the node above, column by column
    fn add(&mut self, document: &Value, numbers: &[u8], node: &Value, above: &[f64; 16]) {
        let node = &document["nodes"][node.as_u64().unwrap() as usize];
        assert!(node.get("rotation").is_none() && node.get("scale").is_none(), "write this when it is needed");
        let mut own = STILL;
        if let Some(matrix) = node.get("matrix") {
            own = serde_json::from_value(matrix.clone()).unwrap();
        } else if let Some(moved) = node.get("translation") {
            own[12..15].copy_from_slice(&serde_json::from_value::<Point>(moved.clone()).unwrap());
        }
        let place = std::array::from_fn(|i| (0..4).map(|k| above[4 * k + i % 4] * own[4 * (i / 4) + k]).sum());
        for child in node["children"].as_array().into_iter().flatten() {
            self.add(document, numbers, child, &place);
        }
        let Some(mesh) = node["mesh"].as_u64() else { return };
        for part in document["meshes"][mesh as usize]["primitives"].as_array().unwrap() {
            let points: Vec<Point> = values(document, numbers, &part["attributes"]["POSITION"]).as_chunks::<3>().0.iter()
                .map(|p| std::array::from_fn(|i| (0..3).map(|k| place[4 * k + i] * p[k]).sum::<f64>() + place[12 + i]))
                .collect();
            let used: Vec<Point> = match part.get("indices") {
                Some(list) => values(document, numbers, list).iter().map(|i| points[*i as usize]).collect(),
                None => points.clone(),
            };
            match part["mode"].as_u64().unwrap_or(4) {
                0 => {}
                1 => self.lines.extend(used.as_chunks::<2>().0),
                4 => self.triangles.extend(used.as_chunks::<3>().0),
                other => panic!("mode {other}"),
            }
            self.points.extend(points);
        }
    }

    /// The lowest and highest corner
    pub fn bounds(&self) -> [Point; 2] {
        self.points.iter().fold([[f64::MAX; 3], [f64::MIN; 3]], |[low, high], p| {
            [[0, 1, 2].map(|i| low[i].min(p[i])), [0, 1, 2].map(|i| high[i].max(p[i]))]
        })
    }

    /// The length of all lines together
    pub fn length(&self) -> f64 {
        self.lines.iter().map(|[a, b]| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()).sum()
    }
}

/// The numbers of one list in a GLB file
fn values(document: &Value, numbers: &[u8], accessor: &Value) -> Vec<f64> {
    let accessor = &document["accessors"][accessor.as_u64().unwrap() as usize];
    let view = &document["bufferViews"][accessor["bufferView"].as_u64().unwrap() as usize];
    let whole = |v: &Value| v.as_u64().unwrap_or(0) as usize;
    let start = whole(&accessor["byteOffset"]) + whole(&view["byteOffset"]);
    let width = if accessor["type"] == "VEC3" { 3 } else { 1 };
    let bytes = |size: usize| {
        let step = view.get("byteStride").map_or(width * size, whole);
        (0..whole(&accessor["count"])).flat_map(move |i| (0..width).map(move |k| start + i * step + k * size))
            .map(move |at| &numbers[at..at + size])
    };
    match whole(&accessor["componentType"]) {
        5126 => bytes(4).map(|b| f64::from(f32::from_le_bytes(b.try_into().unwrap()))).collect(),
        5125 => bytes(4).map(|b| f64::from(u32::from_le_bytes(b.try_into().unwrap()))).collect(),
        5123 => bytes(2).map(|b| f64::from(u16::from_le_bytes(b.try_into().unwrap()))).collect(),
        other => panic!("numbers of kind {other}"),
    }
}
