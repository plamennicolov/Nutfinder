//! Files of every format saved as STEP, and read again

use std::f64::consts::PI;
use std::path::Path;

use serde_json::{json, Value};

use crate::support::{all_near, near, png, step, tree, Mesh, Model, Reader, BINARY_BREP, BREP, STEP};
use crate::{exact, fusion, solidcraft};

/// The facts about the new STEP file, and the file itself
fn saved(reader: &mut Reader, source: &Path) -> Result<(Value, Vec<u8>), String> {
    let folder = source.parent().unwrap().to_owned();
    let before = tree(&folder);
    let (mut answer, picture, data) = reader.ask(source, json!({"step": true}))?;
    assert_eq!(tree(&folder), before, "the original or its folder was changed");
    assert!(picture.is_empty());
    Ok((answer["facts"].take(), data))
}

fn save(reader: &mut Reader, name: &str, data: impl AsRef<[u8]>) -> Result<(Value, Vec<u8>), String> {
    let source = reader.folder.file(&format!("in/{name}"), data);
    saved(reader, &source)
}

/// Nothing is missing, and it is the same as before
#[track_caller]
fn sound(facts: &Value, solids: usize) {
    let wrong = ["surfaces", "broken", "missing_faces", "missing_links", "meshes"].map(|name| facts[name].as_u64().unwrap());
    assert_eq!((wrong, &facts["changed"], &facts["solids"]), ([0; 5], &json!(false), &json!(solids)));
}

#[test]
fn every_exact_format_becomes_the_same_solid() {
    let mut reader = Reader::with("copy");
    let iges: &[u8] = include_bytes!("../data/box.igs");
    let freecad = exact::freecad(&[exact::item("Box", "Part::Box", Some(0.0))], true, None);
    for (name, data) in [("a.igs", iges), ("a.brep", BREP), ("a.brp", BINARY_BREP), ("a.FCStd", &freecad),
        ("a.SLDPRT", STEP.as_bytes()), ("a.ipt", STEP.as_bytes())] {
        let (facts, data) = save(&mut reader, name, data).unwrap();
        sound(&facts, 1);
        assert_eq!((&facts["size"], &facts["volume"]), (&json!([10.0, 20.0, 30.0]), &json!(6000.0)), "{name}");
        let found = reader.model("again.step", &data).unwrap();
        assert_eq!((found.number("faces"), found.number("volume")), (6.0, 6000.0), "{name}");
        assert!(String::from_utf8(data).unwrap().contains("PRODUCT('a','a'"), "{name}");
    }

    let (facts, data) = save(&mut reader, "a.sc", solidcraft::one_cylinder()).unwrap();
    sound(&facts, 1);
    near(facts["volume"].as_f64().unwrap(), PI * 100.0 * 30.0, 0.1); // exact, not that of triangles
    assert_eq!(reader.model("again.step", data).unwrap().number("faces"), 3.0);

    let source = fusion::plain();
    let shown = reader.model("a.f3d", &source).unwrap();
    let (facts, data) = save(&mut reader, "a.f3d", source).unwrap();
    sound(&facts, facts["solids"].as_u64().unwrap() as usize);
    let found = reader.model("again.step", data).unwrap();
    all_near(&found.size(), &shown.size(), 0.1);
    assert_eq!(found.facts["faces"], shown.facts["faces"]);
}

#[test]
fn names_places_and_colours_are_kept() {
    let mut reader = Reader::new();
    let mut box_ = exact::item("Корпус", "Part::Box", Some(0.0));
    box_.red = true;
    let source = exact::freecad(&[box_, exact::item("It's a lid", "Part::Box", Some(100.0))], true, None);
    let (facts, data) = save(&mut reader, "Кутия.FCStd", source).unwrap();
    sound(&facts, 2);
    assert_eq!((&facts["size"], &facts["volume"]), (&json!([110.0, 20.0, 30.0]), &json!(12000.0)));
    let mut names = reader.names("again.step", &data);
    names.sort();
    assert_eq!(names, ["It's a lid label", "Корпус label", "Кутия"]);
    let red = |c: &&Value| c[0].as_f64().unwrap() > 0.9 && c[1].as_f64().unwrap() < 0.1;
    let document = Model::new(&reader.model("again.step", data).unwrap().model).document;
    let colors: Vec<_> = document["materials"].as_array().unwrap().iter()
        .map(|m| &m["pbrMetallicRoughness"]["baseColorFactor"]).collect();
    assert_eq!(colors.iter().filter(|c| red(c)).count(), 1, "{colors:?}");
}

#[test]
fn a_single_part_that_was_moved_stands_where_it_was() {
    let mut reader = Reader::with("copy");
    reader.folder.file("in/Plate.sldprt", step([1.0, 2.0, 3.0]));
    let whole = reader.folder.file("in/whole.sldasm", exact::assembly(&[
        (r"C:\work\Plate.SLDPRT", 100.0, json!({})), (r"C:\work\gone.SLDPRT", 0.0, json!({}))]));
    let (facts, data) = saved(&mut reader, &whole).unwrap();
    assert_eq!((&facts["solids"], &facts["volume"], &facts["missing_links"]), (&json!(1), &json!(6.0), &json!(1)));
    assert!(!String::from_utf8_lossy(&data).contains("NEXT_ASSEMBLY_USAGE_OCCURRENCE"));
    let [low, high] = Model::new(&reader.model("again.step", data).unwrap().model).bounds();
    all_near(&[1000.0 * low[0], 1000.0 * high[0]], &[100.0, 101.0], 1e-3);
}

#[test]
fn open_surfaces_are_counted_apart() {
    let mut reader = Reader::with("copy");
    let (facts, _) = save(&mut reader, "a.sldprt", include_bytes!("../data/sheet.step")).unwrap();
    assert_eq!((&facts["solids"], &facts["surfaces"], &facts["changed"]), (&json!(0), &json!(1), &json!(false)));
    // A square with an edge beside it that belongs to no face. Written like this, OpenCASCADE could not read it again
    let (facts, data) = save(&mut reader, "b.brep", include_bytes!("../data/loose.brep")).unwrap();
    assert_eq!((&facts["surfaces"], &facts["size"], &facts["changed"]), (&json!(1), &json!([10.0, 10.0, 0.0]), &json!(false)));
    assert!(!String::from_utf8(data).unwrap().contains("GEOMETRIC_CURVE_SET"));
}

#[test]
fn files_without_an_exact_shape_are_refused() {
    let mut reader = Reader::with("copy");
    let refused = save(&mut reader, "a.sc", solidcraft::only_triangles(&Mesh::block([60.0, 10.0, 10.0]))).unwrap_err();
    assert!(refused.contains("only triangles"), "{refused}");
    let sketch = [exact::item("Sketch", "Sketcher::SketchObject", None)];
    let source = exact::freecad(&sketch, true, Some(&png(64, 64, [255, 0, 0])));
    assert!(save(&mut reader, "a.fcstd", source).unwrap_err().contains("no visible 3D shape"));
    for name in ["b.igs", "b.brep", "b.fcstd", "b.sldprt", "b.f3d", "b.sc", "b.stl"] {
        assert!(!save(&mut reader, name, "nothing").unwrap_err().is_empty());
    }
}
