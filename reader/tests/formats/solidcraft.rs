//! SolidCraft designs. The ones used here are made from scratch: a cylinder, 20 mm wide and 30 mm high, a ball and a box

use std::f64::consts::{PI, TAU};

use serde_json::{json, Value};

use crate::support::{all_near, main_color, near, png, zip, Found, Mesh, Model, Reader};

const VOLUME: f64 = PI * 100.0 * 30.0;
const PLAIN: [[f64; 4]; 4] = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]];

/// Values as they lie in cache/bodies.bin
fn tagged(value: &Value) -> Vec<u8> {
    let text = |t: &str| [&(t.len() as u32).to_le_bytes(), t.as_bytes()].concat();
    match value {
        Value::Null => vec![0],
        Value::Bool(yes) => vec![1 + u8::from(*yes)],
        Value::Number(n) if n.is_u64() => [&[4][..], &n.as_u64().unwrap().to_le_bytes()].concat(),
        Value::Number(n) => [&[5][..], &n.as_f64().unwrap().to_le_bytes()].concat(),
        Value::String(t) => [vec![6], text(t)].concat(),
        Value::Array(all) => {
            [&[7][..], &(all.len() as u32).to_le_bytes()].concat().into_iter().chain(all.iter().flat_map(tagged)).collect()
        }
        Value::Object(all) => [&[8][..], &(all.len() as u32).to_le_bytes()].concat().into_iter()
            .chain(all.iter().flat_map(|(name, v)| [text(name), tagged(v)].concat())).collect(),
    }
}

fn solid(faces: Value, edges: Value, vertices: Value) -> Vec<u8> {
    let sides: Vec<_> = (0..faces.as_array().unwrap().len()).map(|i| json!({"face": i, "forward": true})).collect();
    let whole = json!({"metadata": {}, "solid": {
        "regions": [{"shells": [0], "void": false}, {"shells": [0], "void": false}],
        "shells": [{"kind": "faces", "faces": sides}], "faces": faces, "edges": edges, "vertices": vertices}});
    [b"SCBREP05", &tagged(&whole)[..]].concat()
}

/// `surface`: of its side
fn cylinder(surface: &str) -> Vec<u8> {
    let frame = |z: f64| json!({"origin": [0.0, 0.0, z], "x_axis": [1.0, 0.0, 0.0], "y_axis": [0.0, 1.0, 0.0]});
    let ring = |z: f64, corner: u32| {
        json!({"curve": {"kind": "circle", "frame": frame(z), "radius": 10.0}, "interval": [0.0, TAU], "vertices": [corner, corner]})
    };
    let line = json!({"curve": {"kind": "line", "start": [10.0, 0.0, 0.0], "end": [10.0, 0.0, 30.0]}, "interval": [0.0, 1.0],
        "vertices": [0, 1]});
    let edges = |all: &[(u32, bool)]| {
        let all: Vec<_> = all.iter().map(|(edge, forward)| json!({"edge": edge, "forward": forward})).collect();
        json!([{"kind": "edges", "edges": all}])
    };
    let flat = |z: f64, v: f64| json!({"kind": "plane", "origin": [0.0, 0.0, z], "u_axis": [1.0, 0.0, 0.0], "v_axis": [0.0, v, 0.0]});
    solid(json!([
        {"surface": {"kind": surface, "frame": frame(0.0), "radius": 10.0}, "loops": edges(&[(0, true), (2, true), (1, false), (2, false)])},
        {"surface": flat(0.0, -1.0), "loops": edges(&[(0, false)])},
        {"surface": flat(30.0, 1.0), "loops": edges(&[(1, true)])},
    ]), json!([ring(0.0, 0), ring(30.0, 1), line]), json!([{"point": [10.0, 0.0, 0.0]}, {"point": [10.0, 0.0, 30.0]}]))
}

fn ball() -> Vec<u8> {
    let frame = json!({"origin": [0.0, 0.0, 0.0], "x_axis": [1.0, 0.0, 0.0], "y_axis": [0.0, 1.0, 0.0]});
    solid(json!([{"surface": {"kind": "sphere", "frame": frame, "radius": 10.0}, "loops": []}]), json!([]), json!([]))
}

fn triangles(mesh: &Mesh) -> Vec<u8> {
    let head = json!({"positions": mesh.points.len(), "triangles": mesh.triangles.len(), "color": [1.0, 0.0, 0.0]}).to_string();
    let points = mesh.points.iter().flatten().flat_map(|v| v.to_le_bytes());
    let corners = mesh.triangles.iter().flatten().flat_map(|v| v.to_le_bytes());
    b"SCMESH01".iter().copied().chain((head.len() as u32).to_le_bytes()).chain(head.bytes()).chain(points).chain(corners).collect()
}

/// A design with these bodies, called Body1, Body2 and so on
struct Design {
    document: Value,
    bodies: Vec<Vec<u8>>,
    packed: bool,
}

impl Design {
    fn new(bodies: &[Vec<u8>], document: Value) -> Self {
        Design { document, bodies: bodies.to_vec(), packed: false }
    }

    fn file(&self) -> Vec<u8> {
        let (mut slices, mut all) = (Vec::new(), Vec::new());
        for body in &self.bodies {
            slices.push((all.len(), body.len()));
            all.extend(body);
        }
        let count = self.bodies.len();
        let bodies: Vec<_> = (0..count).map(|i| json!([i])).collect();
        let names: Vec<_> = (0..count).map(|i| json!({"body": i, "name": format!("Body{}", i + 1), "names": 0})).collect();
        let mut model = json!({"slices": slices, "bodies": bodies, "model": {
            "model_bodies": names, "names": [{"faces": ["Side", "Bottom", "Top#2"]}],
            "states": [{"bodies": [[0, count]]}, {"bodies": []}],
            "features": [{"state": 0}, {"state": 1, "errored": "It did not work"}]}});
        if self.packed {
            // The first body is new, the second is a copy of it
            let half = all.len() / 2;
            assert_eq!(all[..half], all[half..]);
            model["unpacked"] = json!(all.len());
            let size = [half as u8 | 128, (half >> 7) as u8]; // 7 bits in each byte
            all = [&6u64.to_le_bytes()[..], &size, &size, &size, &all[..half]].concat();
        }
        zip(&[("document.json", self.document.to_string().as_bytes()), ("cache/model.json", model.to_string().as_bytes()),
            ("cache/bodies.bin", &all)])
    }
}

pub fn one_cylinder() -> Vec<u8> {
    Design::new(&[cylinder("cylinder")], json!({})).file()
}

pub fn only_triangles(mesh: &Mesh) -> Vec<u8> {
    Design::new(&[triangles(mesh)], json!({})).file()
}

fn read(bodies: &[Vec<u8>], document: Value) -> Found {
    Reader::new().model("a.sc", Design::new(bodies, document).file()).unwrap()
}

fn moved(x: f64) -> [[f64; 4]; 4] {
    let mut place = PLAIN;
    place[3][0] = x;
    place
}

/// Three copies of a component, side by side
fn copies(hidden: &Value) -> Value {
    let copy = |id: u32| json!({"id": id, "component": 7, "name": format!("Leg:{id}"), "transform": moved(50.0 * f64::from(id - 1))});
    json!({"components": [{"name": "Leg"}], "occurrences": [copy(1), copy(2), copy(3)], "body_components": {"Body1": 7},
        "visibility": hidden})
}

#[test]
fn exact_solid() {
    for ending in ["sc", "scprt", "scasm", "solidcraft"] {
        let found = Reader::new().model(&format!("a.{ending}"), Design::new(&[cylinder("cylinder")], json!({})).file()).unwrap();
        near(found.number("volume"), VOLUME, 2e-3 * VOLUME);
        assert_eq!((found.number("faces"), &found.facts["unit"]), (3.0, &json!("mm")));
        all_near(&found.size(), &[20.0, 20.0, 30.0], 0.1);
        near(1000.0 * Model::new(&found.model).length(), 2.0 * TAU * 10.0, 0.5);
    }
}

#[test]
fn packed_shapes() {
    let twice = [cylinder("cylinder"), cylinder("cylinder")];
    let packed = Design { packed: true, ..Design::new(&twice, json!({"body_offsets": {"Body2": moved(50.0)}})) };
    let found = Reader::new().model("a.sc", packed.file()).unwrap();
    all_near(&found.size(), &[70.0, 20.0, 30.0], 0.1);
    near(found.number("volume"), 2.0 * VOLUME, 4e-3 * VOLUME);
}

#[test]
fn ball_has_a_thumbnail() {
    let found = Reader::new().show("a.sc", Design::new(&[ball()], json!({})).file()).unwrap();
    near(found.number("volume"), 4.0 / 3.0 * PI * 1000.0, 50.0);
    let picture = found.seen();
    let solid = picture.pixels().filter(|p| p.0[3] > 250).count() as f64;
    assert!(solid > 0.3 * f64::from(picture.width() * picture.height()), "only the outline of the ball was drawn");
}

#[test]
fn triangles_beside_a_solid() {
    let found = read(&[cylinder("cylinder"), triangles(&Mesh::block([60.0, 10.0, 10.0]))], json!({}));
    all_near(&found.size(), &[60.0, 20.0, 35.0], 0.1);
    let alone = Reader::new().show("a.sc", Design::new(&[triangles(&Mesh::block([60.0, 10.0, 10.0]))], json!({})).file()).unwrap();
    all_near(&alone.size(), &[60.0, 10.0, 10.0], 0.1);
    let [red, green, _] = main_color(&alone.seen());
    assert!(red > green + 50.0, "the box is not red");
}

#[test]
fn copies_and_what_is_hidden() {
    let width = |hidden: Value| read(&[cylinder("cylinder")], copies(&hidden)).size()[0];
    near(width(json!({})), 120.0, 0.1);
    near(width(json!({"hidden_occurrences": [[3]]})), 70.0, 0.1);
    near(width(json!({"hidden_bodies": ["Body1"]})), 70.0, 0.1); // the first copy
    near(width(json!({"hidden_bodies": ["Body1 (Leg:3)"]})), 70.0, 0.1);
    near(width(json!({"hidden_folders": ["o:1/bodies"]})), 70.0, 0.1);
    let mut off = copies(&json!({}));
    off["features"] = json!([{"id": 1, "suppressed": true, "occurrences": [2, 3]}]);
    near(read(&[cylinder("cylinder")], off).size()[0], 20.0, 0.1);
    let all = json!({"hidden_occurrences": [[1], [2], [3]]});
    let refused = Reader::new().model("a.sc", Design::new(&[cylinder("cylinder")], copies(&all)).file()).unwrap_err();
    assert!(refused.contains("no visible"), "{refused}");
}

#[test]
fn colours() {
    let show = |document: Value| {
        main_color(&Reader::new().show("a.sc", Design::new(&[cylinder("cylinder")], document).file()).unwrap().seen())
    };
    let [red, green, _] = show(json!({"appearances": {"bodies": {"Body1": {"color": [220, 0, 0]}}}}));
    assert!(red > green + 80.0);
    let [red, _, blue] = show(json!({"materials": {"Body1": "Brass"}}));
    assert!(red > blue + 40.0);
    // The side is the larger part of the picture
    let [red, green, _] = show(json!({"appearances": {"bodies": {"Body1": {"color": [220, 0, 0]}},
        "faces": [{"body": "Body1", "name": "Side", "look": {"color": [0, 220, 0]}}]}}));
    assert!(green > red + 20.0);
}

#[test]
fn faces_that_cannot_be_read_are_counted() {
    let found = read(&[cylinder("unheard")], json!({}));
    assert_eq!((found.number("missing_faces"), found.number("faces")), (1.0, 2.0));
    assert!(!found.has("volume"));
}

#[test]
fn names() {
    let document = json!({"name": "Table", "metadata": {"part_number": "TB-100"},
        "components": [{"name": "Leg", "metadata": {"material": "Oak"}}],
        "occurrences": [{"id": 1, "component": 1, "name": "Leg:1", "transform": PLAIN}]});
    let names = Reader::new().names("a.sc", Design::new(&[cylinder("cylinder")], document).file());
    for name in ["Table", "TB-100", "Leg", "Oak"] {
        assert!(names.iter().any(|n| n == name), "{name} is missing in {names:?}");
    }
    assert!(names.len() == 4, "{names:?}");
}

#[test]
fn stored_picture_if_there_is_no_shape() {
    let picture = png(40, 30, [255, 0, 0]);
    let data = zip(&[("document.json", b"{}"), ("cache/thumbnail.png", &picture)]);
    let found = Reader::new().show("a.sc", data).unwrap();
    assert!(found.facts["picture_only"] == true && found.facts["reason"].as_str().unwrap().contains("save it again"));
    assert_eq!(found.seen().dimensions(), (40, 30));
}

#[test]
fn other_and_broken_files() {
    let refused = |data: &[u8]| Reader::new().show("a.sc", data).unwrap_err();
    // SuperCollider, a program for music, has the same ending
    assert!(refused(b"SynthDef(\\tone, { Out.ar(0, SinOsc.ar(440)) }).add;").contains("not a SolidCraft file"));
    assert!(refused(&zip(&[("other.txt", b"x")])).contains("not a SolidCraft file"));
    assert!(refused(br#"{"format": "solidcraft/1"}"#).contains("save it again"));
    assert!(refused(br#"{"format": "solvecraft/13"}"#).contains("save it again")); // its first name
    let old = [b"SCBREP04", &cylinder("cylinder")[8..]].concat();
    assert!(refused(&Design::new(&[old], json!({})).file()).contains("old version"));
    let whole = Design::new(&[cylinder("cylinder")], json!({})).file();
    for data in [&b"PK\x03\x04 broken"[..], b"", &whole[..whole.len() - 200]] {
        assert!(!refused(data).is_empty());
    }
    let mut cut = cylinder("cylinder");
    cut.truncate(300);
    assert!(!refused(&Design::new(&[cut], json!({})).file()).is_empty());
}
