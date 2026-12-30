//! Files that hold triangles or points, and the thumbnails of them. Projects of Revo Metro and Revo Scan are tested in
//! service/src/tests/scans.rs, scans above the limit in reader/src/scans.rs, and that edges are drawn only where they can be
//! seen in reader/src/render.rs.

use image::RgbaImage;
use serde_json::json;

use crate::support::{all_near, bounds, near, open, png, three_mf, zip, Mesh, Model, Point, Reader};

const SIZE: Point = [10.0, 20.0, 30.0];

#[test]
fn every_type_gives_picture_facts_and_model() {
    let mut reader = Reader::new();
    let mesh = Mesh::block(SIZE);
    for (name, data) in [("a.stl", mesh.stl()), ("a.obj", mesh.obj()), ("a.ply", mesh.ply()),
        ("a.3mf", three_mf(&[(&mesh, 0.0)]))] {
        let found = reader.show(name, data).unwrap();
        assert_eq!((found.size(), found.number("triangles")), (SIZE, 12.0), "{name}");
        near(found.number("volume"), 6000.0, 0.01);
        let picture = found.seen();
        assert_eq!(picture.dimensions(), (768, 768));
        // Transparent around the model, solid inside
        assert_eq!((picture.get_pixel(0, 0).0[3], picture.get_pixel(384, 384).0[3]), (0, 255));
        let mut greys: Vec<u8> = picture.pixels().filter(|p| p.0[3] == 255).flat_map(|p| [p.0[0], p.0[1], p.0[2]]).collect();
        greys.sort_unstable();
        assert!((91..220).contains(&greys[greys.len() / 2]));
        let [left, top, right, bottom] = bounds(&picture, |p| p[3] > 25);
        // Fills the picture, is in the middle and not cut off
        assert!((right - left).max(bottom - top) > 600 && left.min(top) > 10 && right.max(bottom) < 758);
        assert!((left + right).abs_diff(768) < 80 && (top + bottom).abs_diff(768) < 80);
        let [low, high] = Model::new(&found.model).bounds();
        all_near(&[0, 1, 2].map(|i| high[i] - low[i]), &SIZE, 1e-4);
    }
}

#[test]
fn point_cloud() {
    let mut reader = Reader::new();
    let points = (0..500).map(|i| [0.618, 0.755, 0.57].map(|step| f64::from(i) * step % 1.0)).collect();
    let found = reader.show("scan.ply", Mesh { points, triangles: Vec::new() }.ply()).unwrap();
    assert_eq!((found.number("points"), &found.facts["triangles"]), (500.0, &json!(0)));
}

#[test]
fn placed_parts_keep_their_position() {
    let one = Mesh::block([1.0; 3]);
    let found = Reader::new().show("two.3mf", three_mf(&[(&one, 0.0), (&one, 9.0)])).unwrap();
    assert_eq!(found.facts["parts"], 2);
    all_near(&found.size(), &[10.0, 1.0, 1.0], 1e-6);
}

#[test]
fn a_file_for_a_printer_shows_its_stored_picture() {
    let mut reader = Reader::new();
    let source = reader.folder.file("print.gcode.3mf", zip(&[("Metadata/plate_1.png", &png(64, 64, [200, 30, 30]))]));
    let found = reader.read(&source, json!({"picture": true})).unwrap();
    assert_eq!(found.facts, json!({"picture_only": true}));
    assert_eq!(found.seen().dimensions(), (64, 64));
    reader.read(&source, json!({"model": true})).unwrap_err();
}

#[test]
fn broken_files_give_a_reason_and_the_reader_goes_on() {
    let mut reader = Reader::new();
    for (name, data) in [("a.step", "nonsense"), ("a.stl", ""), ("a.3mf", "PK"), ("a.ply", "ply\n")] {
        assert!(!reader.show(name, data).unwrap_err().is_empty());
        assert_eq!(reader.model("ok.stl", Mesh::block(SIZE).stl()).unwrap().facts["parts"], 1);
    }
}

// ---- Scans ----

/// A scan as Revo Metro writes it, with a direction for each point
fn scan(mesh: &Mesh) -> Vec<u8> {
    let mut head = format!("ply\nformat binary_little_endian 1.0\ncomment created by revopoint 3D\nelement vertex {}\n",
        mesh.points.len());
    head.extend(["x", "y", "z", "nx", "ny", "nz"].map(|n| format!("property float {n}\n")));
    if !mesh.triangles.is_empty() {
        head += &format!("element face {}\nproperty list uchar uint vertex_indices\n", mesh.triangles.len());
    }
    let mut out = (head + "end_header\n").into_bytes();
    for [x, y, z] in &mesh.points {
        out.extend([*x, *y, *z, 0.0, 0.0, 1.0].iter().flat_map(|v| (*v as f32).to_le_bytes()));
    }
    for triangle in &mesh.triangles {
        out.push(3);
        out.extend(triangle.iter().flat_map(|v| v.to_le_bytes()));
    }
    out
}

/// A square of n x n points, 1 apart, and its triangles
fn square(n: u32) -> Mesh {
    let points = (0..n * n).map(|i| [f64::from(i % n), f64::from(i / n), 0.0]).collect();
    let corners = (0..(n - 1) * (n - 1)).map(|i| i / (n - 1) * n + i % (n - 1));
    Mesh { points, triangles: corners.flat_map(|k| [[k, k + 1, k + n], [k + 1, k + n + 1, k + n]]).collect() }
}

#[test]
fn a_mesh_keeps_what_does_not_use_points_without_a_place() {
    let mut reader = Reader::new();
    let mut mesh = square(6);
    let good: Vec<_> = mesh.triangles.iter().filter(|t| !t.contains(&7)).map(|t| t.map(|i| mesh.points[i as usize])).collect();
    mesh.points[7] = [f64::NAN; 3];
    let found = reader.model("a.ply", scan(&mesh)).unwrap();
    assert_eq!(found.number("triangles"), good.len() as f64);
    assert_eq!(Model::new(&found.model).triangles, good);
    mesh.triangles.clear();
    let found = reader.model("a.ply", scan(&mesh)).unwrap();
    assert_eq!((found.number("points"), Model::new(&found.model).points.len()), (35.0, 35));
}

#[test]
fn an_open_format_keeps_its_good_points() {
    let mut text = "ply\nformat ascii 1.0\nelement vertex 17\nproperty float x\nproperty float y\nproperty float z\n\
        end_header\nnan nan nan\n".to_string();
    text.extend((0..16).map(|i| format!("{} {} 0\n", i / 4, i % 4)));
    let found = Reader::new().show("a.ply", text).unwrap();
    assert_eq!((found.number("points"), found.size()), (16.0, [3.0, 3.0, 0.0]));
}

#[test]
fn damaged_scans_are_refused() {
    let mut mesh = square(4);
    mesh.triangles[0][0] = 99;
    assert!(Reader::new().model("a.ply", scan(&mesh)).unwrap_err().contains("damaged"));
}

#[test]
fn a_scan_is_marked_and_a_cloud_says_how_far_its_points_are_apart() {
    let mut reader = Reader::new();
    let mut mesh = square(9);
    let source = reader.folder.file("a.ply", scan(&mesh));
    let model = Model::new(&reader.read(&source, json!({"model": true, "scan": true})).unwrap().model);
    assert_eq!(model.document["scenes"][0]["extras"], json!({"scan": true}));
    assert_eq!((model.points, model.triangles.len()), (mesh.points.clone(), 128));

    mesh.triangles.clear();
    mesh.points.iter_mut().flatten().for_each(|v| *v *= 0.25);
    let model = Model::new(&reader.model("a.ply", scan(&mesh)).unwrap().model);
    assert_eq!(model.document["nodes"][0]["extras"], json!({"spacing": 0.25}));
    assert_eq!(model.document["scenes"][0]["extras"], json!({"scan": true}));
}

#[test]
fn a_picture_stands_in_for_a_damaged_scan() {
    let mut reader = Reader::new();
    let data = scan(&square(5));
    let source = reader.folder.file("a.ply", &data[..data.len() - 5]);
    let mut request = json!({"picture": true, "model": true, "scan": true});
    assert!(reader.read(&source, request.clone()).unwrap_err().contains("incomplete"));
    request["preview"] = json!(reader.folder.file("preview.png", png(40, 30, [0; 3])));
    let found = reader.read(&source, request).unwrap();
    assert!(found.facts["picture_only"] == true && found.facts["reason"].as_str().unwrap().contains("incomplete"));
    assert_eq!(found.seen().dimensions(), (40, 30));
}

// ---- Thumbnails ----

const PART: Point = [3.0, 2.0, 1.0];

fn draw(reader: &mut Reader, name: &str, data: Vec<u8>) -> RgbaImage {
    let source = reader.folder.file(name, data);
    open(&reader.read(&source, json!({"picture": true})).unwrap().picture)
}

#[test]
fn colours_of_triangles_and_corners() {
    let mut reader = Reader::new();
    let part = Mesh::block(PART);
    let red = |n: usize| {
        let mut colors = vec![[220, 30, 30]; n];
        colors[0] = [0, 0, 250];
        colors
    };
    for data in [part.painted(&[], &red(12)), part.painted(&red(8), &[])] {
        let middle = image::imageops::crop_imm(&draw(&mut reader, "a.ply", data), 374, 374, 20, 20).to_image();
        let average = [0, 1, 3].map(|i| middle.pixels().map(|p| f64::from(p.0[i])).sum::<f64>() / 400.0);
        assert!(average[2] == 255.0 && average[0] > 2.0 * average[1]);
    }
    let grey = draw(&mut reader, "a.ply", part.painted(&[[128; 3]; 8], &[]));
    assert!(grey == draw(&mut reader, "b.ply", part.ply())); // a plain grey says nothing
}

#[test]
fn a_file_with_separate_triangles_looks_smooth() {
    let mut reader = Reader::new();
    let ball = Mesh::ball(4);
    let (joined, separate) = (draw(&mut reader, "a.ply", ball.ply()), draw(&mut reader, "a.stl", ball.stl()));
    assert!(joined.iter().zip(separate.iter()).all(|(a, b)| a.abs_diff(*b) <= 12)); // WebP is not exact
}

#[test]
fn a_single_far_corner_among_many_points_is_not_cut_off() {
    let mut ball = Mesh::ball(8);
    ball.points[12345] = [2.5, 0.0, 0.0];
    ball.points[54321] = [0.0, 0.0, 2.0];
    let [left, top, right, bottom] = bounds(&draw(&mut Reader::new(), "a.ply", ball.ply()), |p| p[3] > 60);
    assert!(left.min(top) > 19 && right.max(bottom) < 749);
    assert!((left + right).abs_diff(767) < 16 && (top + bottom).abs_diff(767) < 16);
}

#[test]
fn points_only() {
    let points = Mesh { triangles: Vec::new(), ..Mesh::block(PART) };
    let seen = draw(&mut Reader::new(), "a.ply", points.ply()).pixels().filter(|p| p.0[3] > 0).count();
    assert!((8..2000).contains(&seen));
}
