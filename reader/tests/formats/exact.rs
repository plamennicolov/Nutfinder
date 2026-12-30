//! STEP, IGES, BREP, FreeCAD, SolidWorks, Inventor and Rhino files as models

use std::f64::consts::PI;

use serde_json::{json, Value};

use crate::support::{main_color, near, png, solidworks, step, tree, zip, Folder, Model, Reader, BINARY_BREP, BREP,
    STEP};

const SIZE: [f64; 3] = [10.0, 20.0, 30.0];

#[test]
fn step_is_in_millimetres() {
    let found = Reader::new().show("a.step", STEP).unwrap();
    assert_eq!((&found.facts["unit"], &found.facts["faces"], found.size()), (&json!("mm"), &json!(6), SIZE));
    near(found.number("volume"), 6000.0, 0.01);
    near(Model::new(&found.model).length(), 4.0 * 0.06, 1e-6); // every edge once, in metres
}

#[test]
fn step_curves_are_smooth_and_edges_are_the_real_ones() {
    let mut reader = Reader::new();
    let found = reader.model("pin.step", include_bytes!("../data/pin.step")).unwrap();
    assert_eq!(found.facts["faces"], 3);
    near(found.number("volume"), PI * 25.0 * 20.0, 15.0);
    let lines = Model::new(&found.model).lines;
    assert!(lines.len() >= 2 * 60); // two circles of at least 60 pieces, and no line along the side
    assert!(lines.iter().flatten().all(|p| p[2].abs() < 1e-7 || (p[2] - 0.02).abs() < 1e-7));

    // A cube of 10 mm with one edge rounded by 2 mm. This edge becomes two, where the rounding starts and ends, and two
    // pairs of corners become quarters of a circle
    let found = reader.model("fillet.step", include_bytes!("../data/fillet.step")).unwrap();
    assert_eq!(found.facts["faces"], 7);
    near(1000.0 * Model::new(&found.model).length(), 13.0 * 10.0 - 4.0 * 2.0 + 2.0 * PI, 0.25);

    let found = reader.model("sheet.step", include_bytes!("../data/sheet.step")).unwrap();
    assert!(!found.has("volume")); // it is open
    assert_eq!(Model::new(&found.model).lines.len(), 4);
}

#[test]
fn iges_and_brep() {
    let mut reader = Reader::new();
    let iges: &[u8] = include_bytes!("../data/box.igs");
    for (name, data) in [("a.iges", iges), ("a.brep", BREP), ("a.brp", BINARY_BREP)] {
        let found = reader.show(name, data).unwrap();
        assert_eq!((found.size(), &found.facts["faces"], &found.facts["unit"]), (SIZE, &json!(6), &json!("mm")), "{name}");
        if name != "a.iges" {
            assert_eq!(found.number("volume"), 6000.0);
        }
    }
    for name in ["b.igs", "b.brep", "b.fcstd"] {
        assert!(!reader.show(name, "nothing").unwrap_err().is_empty());
    }
    // Without a face, OpenCASCADE could take forever
    reader.show("c.brep", include_bytes!("../data/point.brep")).unwrap_err();
}

// ---- FreeCAD ----

/// One object of a FreeCAD file
pub struct Item {
    pub name: &'static str,
    pub kind: &'static str,
    /// Where its box stands along x
    pub shape: Option<f64>,
    pub visible: bool,
    pub red: bool,
    /// Other properties
    pub more: String,
}

pub fn item(name: &'static str, kind: &'static str, shape: Option<f64>) -> Item {
    Item { name, kind, shape, visible: true, red: false, more: String::new() }
}

/// `window`: with the settings of the window
pub fn freecad(items: &[Item], window: bool, thumbnail: Option<&[u8]>) -> Vec<u8> {
    let (mut kinds, mut data, mut views) = (String::new(), String::new(), String::new());
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for Item { name, kind, shape, visible, red, more } in items {
        kinds += &format!(r#"<Object type="{kind}" name="{name}"/>"#);
        let mut found = format!(r#"<Property name="Label"><String value="{name} label"/></Property>{more}"#);
        if let Some(x) = shape {
            let place = format!("Locations 1\n1\n1 0 0 {x}\n0 1 0 0\n0 0 1 0\n");
            let moved = String::from_utf8_lossy(BREP).replace("Locations 0\n", &place);
            files.push((format!("{name}.brp"), (moved.trim_end().strip_suffix("+1 0").unwrap().to_string() + "+1 1\n").into()));
            found += &format!(r#"<Property name="Shape"><Part file="{name}.brp"/></Property>"#);
        }
        data += &format!(r#"<Object name="{name}"><Properties>{found}</Properties></Object>"#);
        let mut look = format!(r#"<Property name="Visibility"><Bool value="{visible}"/></Property>"#);
        if *red {
            files.push((format!("{name}.colors"), [1u32, 0xff00_0000].iter().flat_map(|n| n.to_le_bytes()).collect()));
            look += &format!(r#"<Property name="DiffuseColor"><ColorList file="{name}.colors"/></Property>"#);
        }
        views += &format!(r#"<ViewProvider name="{name}"><Properties>{look}</Properties></ViewProvider>"#);
    }
    let text = format!("<Document><Objects>{kinds}</Objects><ObjectData>{data}</ObjectData></Document>");
    files.push(("Document.xml".into(), text.into()));
    if window {
        let text = format!("<Document><ViewProviderData>{views}</ViewProviderData></Document>");
        files.push(("GuiDocument.xml".into(), text.into()));
    }
    files.extend(thumbnail.map(|p| ("thumbnails/Thumbnail.png".into(), p.to_vec())));
    zip(&files.iter().map(|(name, data)| (name.as_str(), data.as_slice())).collect::<Vec<_>>())
}

fn place(property: &str, x: f64) -> String {
    format!(r#"<Property name="{property}"><PropertyPlacement Px="{x}" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>"#)
}

#[test]
pub fn freecad_shows_what_is_visible_in_its_place_and_colour() {
    let group = r#"<Property name="Group"><LinkList><Link value="Inner"/></LinkList></Property>"#;
    let found = Reader::new().show("a.FCStd", freecad(&[
        Item { visible: false, ..item("Tool", "Part::Box", Some(-500.0)) },
        item("Plane", "PartDesign::Plane", Some(900.0)),
        Item { red: true, ..item("Box", "Part::Cut", Some(0.0)) },
        Item { more: place("Placement", 100.0) + group, ..item("Assembly", "App::Part", None) },
        Item { red: true, ..item("Inner", "Part::Feature", Some(0.0)) },
    ], true, None)).unwrap();
    assert_eq!((found.size(), found.number("faces"), found.number("volume")), ([110.0, 20.0, 30.0], 12.0, 12000.0));
    assert_eq!(found.facts["names"], json!(["Box label", "Assembly label", "Inner label"]));
    let [red, green, blue] = main_color(&found.seen());
    assert!(red > 2.0 * green && red > 2.0 * blue);
}

#[test]
pub fn freecad_links() {
    let link = |file: &str, x| {
        format!(r#"<Property name="LinkedObject"><XLink file="{file}" name="Box"/></Property>"#) + &place("LinkPlacement", x)
    };
    let found = Reader::new().show("a.fcstd", freecad(&[
        item("Box", "Part::Box", Some(0.0)),
        Item { more: link("", 50.0), ..item("Copy", "App::Link", None) },
        Item { more: link("other.FCStd", 0.0), ..item("Other", "App::Link", None) },
    ], true, None)).unwrap();
    assert_eq!((found.size(), found.number("volume")), ([60.0, 20.0, 30.0], 12000.0));
    assert_eq!(found.facts["missing_links"], 1);
}

#[test]
pub fn freecad_without_its_window_settings_leaves_out_what_others_are_made_from() {
    let base = r#"<Property name="Base"><Link value="Tool"/></Property>"#.to_string();
    let items = [item("Tool", "Part::Box", Some(500.0)), Item { more: base, ..item("Cut", "Part::Cut", Some(0.0)) }];
    assert_eq!(Reader::new().show("a.fcstd", freecad(&items, false, None)).unwrap().size(), SIZE);
}

#[test]
pub fn freecad_file_without_a_shape_shows_its_picture() {
    let mut reader = Reader::new();
    let sketch = [item("Sketch", "Sketcher::SketchObject", None)];
    let found = reader.show("a.fcstd", freecad(&sketch, true, Some(&png(64, 64, [255, 0, 0])))).unwrap();
    assert_eq!(found.facts, json!({"picture_only": true, "reason": "There is no visible 3D shape in this file"}));
    assert!(reader.show("b.fcstd", freecad(&sketch, true, None)).unwrap_err().contains("no visible 3D shape"));
}

// ---- SolidWorks and Inventor, for which something stands in for cadmpeg ----

/// `placed`: the path of the part on another computer, how far it is moved along x, and what else is known
pub fn assembly(placed: &[(&str, f64, Value)]) -> String {
    let parts: Vec<_> = placed.iter().enumerate()
        .map(|(i, (path, ..))| json!({"id": i.to_string(), "storage": {"path": path}})).collect();
    let found: Vec<_> = placed.iter().enumerate().map(|(i, (_, x, more))| {
        let mut one = json!({"prototype": i.to_string(),
            "transform": [[1, 0, 0, x], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]});
        one.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        one
    }).collect();
    json!({"model": {"product_definitions": parts, "occurrences": found}}).to_string()
}

#[test]
fn solidworks_and_inventor_parts() {
    let mut reader = Reader::with("copy");
    for name in ["in/a.SLDPRT", "in/a.ipt"] {
        let source = reader.folder.file(name, STEP);
        let before = tree(&reader.folder.path("in"));
        let found = reader.read(&source, json!({"picture": true, "model": true})).unwrap();
        assert_eq!((found.size(), found.number("volume"), found.number("faces")), (SIZE, 6000.0, 6.0));
        assert_eq!(tree(&reader.folder.path("in")), before);
    }
    assert!(reader.show("b.ipt", "?").unwrap_err().contains("could not be read"));
}

#[test]
fn solidworks_assembly_is_put_together_from_the_parts_next_to_it() {
    let mut reader = Reader::with("copy");
    let none = json!({});
    reader.folder.file("in/parts/Plate.sldprt", STEP);
    reader.folder.file("in/broken.sldprt", "?");
    reader.folder.file("in/inner.sldasm", assembly(&[(r"D:\x\PLATE.SLDPRT", 5.0, none.clone())]));
    reader.folder.file("in/damaged.sldasm", "?");
    let whole = reader.folder.file("in/whole.sldasm", assembly(&[
        (r"C:\work\damaged.sldasm", 0.0, none.clone()),
        (r"C:\work\Plate.SLDPRT", 0.0, none.clone()),
        (r"C:\work\Inner.SLDASM", 100.0, none.clone()),
        (r"C:\work\gone.SLDPRT", 0.0, none.clone()),
        (r"C:\work\broken.sldprt", 0.0, none.clone()),
        (r"C:\work\whole.sldasm", 0.0, none.clone()), // itself: must not go round in circles
        (r"C:\work\Plate.SLDPRT", 900.0, json!({"suppressed": true})),
        (r"C:\work\Plate.SLDPRT", 900.0, json!({"visible": false})),
    ]));
    let before = tree(&reader.folder.path("in"));
    let found = reader.read(&whole, json!({"picture": true, "model": true})).unwrap();
    assert_eq!((found.size(), found.number("volume")), ([115.0, 20.0, 30.0], 12000.0));
    assert_eq!((found.number("missing_links"), &found.facts["names"]), (4.0, &json!(["Plate"])));
    assert_eq!(tree(&reader.folder.path("in")), before);

    let alone = assembly(&[(r"C:\gone.sldprt", 0.0, none)]);
    assert!(reader.show("a.sldasm", alone).unwrap_err().contains("not in the same folder"));
}

#[test]
fn inventor_assembly_finds_its_parts_by_the_end_of_their_paths() {
    let mut reader = Reader::with("copy");
    let none = json!({});
    let other = STEP.replace("30.", "60.");
    assert_ne!(other, STEP);
    reader.folder.file("in/machine/Plate.ipt", &other);
    reader.folder.file("in/library/plates/Plate.ipt", STEP);
    reader.folder.file("in/machine/inner/inner.iam", assembly(&[(r"D:\x\library\plates\PLATE.ipt", 5.0, none.clone())])
        .replace("PLATE", "Plate"));
    let whole = reader.folder.file("in/machine/whole.iam", assembly(&[
        (r"C:\work\library\plates\Plate.ipt", 0.0, none.clone()),
        (r"C:\work\machine\inner\inner.iam", 100.0, none.clone()),
        (r"C:\work\..\library\plates\gone.ipt", 0.0, none.clone()),
    ]));
    let before = tree(&reader.folder.path("in"));
    let found = reader.read(&whole, json!({"model": true})).unwrap();
    assert_eq!((found.size(), found.number("volume")), ([115.0, 20.0, 30.0], 12000.0));
    assert_eq!((found.number("missing_links"), found.has("missing_cuts")), (1.0, false));
    assert_eq!(tree(&reader.folder.path("in")), before);
    // cadmpeg says that it left out one of two parts, and that the assembly has a hole of its own
    let part = assembly(&[(r"C:\library\plates\Plate.ipt", 0.0, none.clone())]);
    let mut part: Value = serde_json::from_str(&part).unwrap();
    part["report"] = json!({"coverage": {"assembly_placements": 2, "assembly_occurrences_transferred": 1,
        "assembly_feature_items": 1}});
    let some = reader.folder.file("in/machine/some.iam", part.to_string());
    let found = reader.read(&some, json!({"model": true})).unwrap();
    assert_eq!((found.number("missing_links"), &found.facts["missing_cuts"]), (1.0, &json!(true)));
    // Without such a path only the name counts, and here the nearest file has it
    let near = reader.folder.file("in/machine/near.iam", assembly(&[(r"E:\Plate.ipt", 0.0, none)]));
    assert_ne!(reader.read(&near, json!({"model": true})).unwrap().number("volume"), 6000.0);
}

#[test]
fn solidworks_shows_the_stored_picture_if_the_shape_cannot_be_read() {
    let broken = solidworks(&[("PreviewPNG", &png(64, 64, [255, 0, 0]))]);
    for (mut reader, reason) in [(Reader::with("copy"), "The shape in this file could not be read"),
        (Reader::new(), "The program that reads this format is missing")] {
        let found = reader.show("a.sldprt", &broken).unwrap();
        assert_eq!(found.facts, json!({"picture_only": true, "reason": reason}));
    }
}

// ---- Rhino ----

/// A cover on a red layer, a box on a hidden one, and a block with a screw at x = 9. In inches
const BLOCKS: &[u8] = include_bytes!("../data/blocks.3dm");
/// Only triangles
const MESH: &[u8] = include_bytes!("../data/mesh.3dm");
/// A box of 1 x 2 x 3 at x = 5 that has surfaces, but no triangles
const BARE: &[u8] = include_bytes!("../data/bare.3dm");
/// The same, and another one at x = 9 that has them
const BOTH: &[u8] = include_bytes!("../data/both.3dm");
const POINT: &[u8] = include_bytes!("../data/point.3dm");

#[test]
fn rhino_layers_units_blocks_and_colours() {
    let found = Reader::new().show("a.3dm", BLOCKS).unwrap();
    assert_eq!((found.size(), &found.facts["unit"]), ([254.0, 50.8, 76.2], &json!("mm")));
    assert!(found.number("faces") == 12.0 && !found.has("missing_faces"));
    let mut names: Vec<String> = serde_json::from_value(found.facts["names"].clone()).unwrap();
    names.sort();
    assert_eq!(names, ["Cover", "Housing", "Screw"]);
    let [red, green, blue] = main_color(&found.seen());
    assert!(red > 2.0 * green && red > 2.0 * blue);
}

#[test]
fn rhino_triangles_alone() {
    let found = Reader::new().show("a.3dm", MESH).unwrap();
    assert_eq!((found.size(), found.number("volume"), found.has("faces")), (SIZE, 6000.0, false));
}

#[test]
fn rhino_surfaces_without_triangles_are_calculated() {
    let folder = Folder::new();
    let mut reader = Reader::with(folder.file("answer.step", step([1.0, 2.0, 3.0])).to_str().unwrap());
    let found = reader.show("a.3dm", BARE).unwrap();
    assert_eq!((found.size(), found.number("volume"), found.number("faces")), ([1.0, 2.0, 3.0], 6.0, 6.0));
    let found = reader.show("b.3dm", BOTH).unwrap();
    assert_eq!((found.size(), found.number("faces")), ([10.0, 2.0, 3.0], 12.0));
    assert!(!found.has("missing_faces"));
    let asked = std::fs::read(reader.folder.path("convert.3dm")).unwrap();

    let mut reader = Reader::with("fail");
    let found = reader.show("b.3dm", BOTH).unwrap();
    assert_eq!((found.number("missing_faces"), found.number("faces")), (6.0, 6.0));
    // cadmpeg was only asked for the box without triangles
    for data in [BARE, &asked] {
        assert!(reader.show("a.3dm", data).unwrap_err().contains("could not be read"));
    }
}

#[test]
fn empty_and_broken_rhino_files() {
    let mut reader = Reader::new();
    assert!(reader.show("a.3dm", POINT).unwrap_err().contains("no visible 3D shape"));
    assert!(reader.show("b.3dm", "nothing").unwrap_err().contains("could not be read"));
}
