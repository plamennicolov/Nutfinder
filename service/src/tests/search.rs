use super::{library, named, write};
use crate::library::{File, Kind, Library, Status};
use crate::scan::scan;
use crate::search::{rank, readable_name, similar, text_scores, Entry};
use crate::shapes;
use crate::words::{in_english, key, words};

fn scores(query: &str, paths: &[String]) -> Vec<f32> {
    let files: Vec<_> = paths.iter().map(|path| File {
        id: 1, path: path.clone(), size: 1, mtime_ns: 1, status: Status::Pending, error: None, facts: Default::default(),
        revision: 0, label: None,
    }).collect();
    text_scores(query, &files.iter().map(|file| Entry { file, notes: String::new() }).collect::<Vec<_>>())
}

/// The names that match, best first
fn best<'a>(query: &str, names: &[&'a str]) -> Vec<&'a str> {
    let mut found: Vec<_> = scores(query, &names.iter().map(|n| format!("/c/{n}")).collect::<Vec<_>>()).into_iter().zip(names).filter(|(s, _)| *s > 0.0).collect();
    found.sort_by(|(a, x), (b, y)| b.total_cmp(a).then(x.cmp(y)));
    found.into_iter().map(|(_, n)| *n).collect()
}

#[test]
fn names_are_split_into_words() {
    let found = words("WheelHub_M8x20-v2");
    assert!(["wheel", "hub", "wheelhub", "m8x20", "8", "20", "v2"].iter().all(|w| found.contains(*w)), "{found:?}");
    assert!(words("Опора-лява").contains("опора"));
    assert_eq!(readable_name("/Motor/Front axle/WheelHub_v2.STEP"), "Wheel Hub v 2 (Front axle)");
}

#[test]
fn all_forms_of_a_word_are_the_same() {
    for same in [&["brackets", "bracket"][..], &["bodies", "body"], &["mounting", "mounts"], &["спирачен", "спирачни"],
        &["гайката", "гайки", "gaika", "gajka"]] {
        assert!(same.iter().all(|w| key(w) == key(same[0])), "{same:?}");
    }
    for (word, its) in [("spring", "spring"), ("ring", "ring"), ("glass", "glas"), ("M8x20", "M8x20")] {
        assert_eq!(key(word), its);
    }
}

#[test]
fn the_name_counts_more_than_the_folder() {
    let paths = ["/c/wheel_hub.stl", "/c/wheel.stl", "/wheel/hub/x.stl", "/c/other.stl"];
    let s = scores("wheel hub", &paths.map(String::from));
    assert!(s[0] == 1.0 && s[0] > s[1] && s[1] > s[2] && s[2] > s[3] && s[3] == 0.0, "{s:?}");
    assert!(best("?!", &["a.stl"]).is_empty());
}

#[test]
fn words_that_mean_the_same_or_are_misspelled() {
    for (query, names, wanted) in [
        ("bolt", &["M8 screw.step", "plate.step"][..], &["M8 screw.step"][..]),
        ("гайка", &["hex nut.step", "Kolichka gaika.step", "Гайка М8.step", "minute.step"],
            &["Kolichka gaika.step", "Гайка М8.step", "hex nut.step"]),
        ("snap ring", &["circlip 20.step", "spring.step"], &["circlip 20.step"]),
        ("circlip", &["Snap-Ring.step", "ring.step"], &["Snap-Ring.step"]),
        ("fastener", &["hex nut.step", "cover.step"], &["hex nut.step"]),
        ("nut", &["fastener.step"], &[]),
        ("knob", &["gearknob.stl", "door.stl"], &["gearknob.stl"]),
        ("ring", &["spring.stl", "bearing.stl"], &[]),
        ("wheelhub", &["wheel hub.stl", "wheel.stl"], &["wheel hub.stl"]),
        ("calliper", &["caliper.stl", "cover.stl"], &["caliper.stl"]),
        ("M8", &["bolt_M8x20.step", "bolt_M80.step", "M6x20.step"], &["bolt_M8x20.step"]),
        ("m8 x 20", &["bolt M8×20.step", "bolt M8x25.step"], &["bolt M8×20.step"]),
        ("М8х20", &["bolt_M8x20.step"], &["bolt_M8x20.step"]), // typed with Cyrillic letters
        ("620", &["SKF_6204.step"], &[]),
        ("6204", &["SKF6204ZZ.step"], &["SKF6204ZZ.step"]),
        ("8 mm", &["tail 8mm.step", "tail 18mm.step"], &["tail 8mm.step"]),
    ] {
        assert_eq!(best(query, names), wanted, "{query}");
    }
    assert_eq!(best("suport", &["Support left.stl", "sport.stl"])[0], "Support left.stl");
    assert_eq!(best("front bracket", &["front cover.stl", "front lid.stl", "front hub.stl", "bracket.stl"])[0], "bracket.stl");
}

#[test]
fn bulgarian_terms_reach_the_model_in_english() {
    for (text, english) in [("голям лагер", "large bearing"), ("спирачните дискове M8x20", "brake disc m8x20"),
        ("нещо друго", "нещо друго"), ("Hex Nut", "Hex Nut")] {
        assert_eq!(in_english(text), english);
    }
}

type Learned<'a> = (&'a str, Option<[f32; 2]>, [f32; 2]);

/// Files with vectors for their picture and their name
fn learned(root: &std::path::Path, files: &[Learned]) -> Library {
    let (lib, cad) = (library(root), root.join("cad"));
    files.iter().for_each(|(name, ..)| write(&cad.join(name), "x"));
    lib.sync(&scan(&[cad]).files, &[], false).unwrap();
    for (name, picture, text) in files {
        lib.add_vectors(Kind::Name, &[(named(&lib, name), text.to_vec())]).unwrap();
        if let Some(picture) = picture {
            lib.converted(&named(&lib, name), Default::default(), Status::Ready).unwrap();
            lib.add_vectors(Kind::Picture, &[(named(&lib, name), picture.to_vec())]).unwrap();
        }
    }
    lib
}

#[test]
fn pictures_names_and_words_together_decide() {
    let dir = tempfile::tempdir().unwrap();
    let (x, y) = ([1.0, 0.0], [0.0, 1.0]);
    let lib = learned(dir.path(), &[("both.stl", Some(x), x), ("picture.stl", Some(x), y), ("name.stl", Some(y), x),
        ("none.stl", Some(y), y), ("nopic.stl", None, [0.7, 0.7])]);
    let order = |query: &str, vector: Option<&[f32]>| -> Vec<String> {
        rank(&lib, &lib.files(), query, vector, |_| String::new()).iter().map(|f| f.name()).collect()
    };
    assert_eq!(order("query", Some(&x))[..3], ["both.stl", "picture.stl", "name.stl"]);
    assert_eq!(order("none", Some(&x))[0], "none.stl"); // the name itself wins
    assert_eq!(order("none", None), ["none.stl"]);
    assert_eq!(order("name", Some(&[1.0; 5]))[0], "name.stl"); // a vector of another model is not compared
    let near: Vec<_> = similar(&lib, &lib.files(), &named(&lib, "both.stl")).unwrap().iter().map(|f| f.name()).collect();
    assert!(near[0] == "picture.stl" && near.len() == 3, "{near:?}");
    assert!(similar(&lib, &lib.files(), &named(&lib, "nopic.stl")).is_none());
}

#[test]
fn similar_shapes_are_found_without_a_model() {
    let dir = tempfile::tempdir().unwrap();
    let (lib, cad) = (library(dir.path()), dir.path().join("cad"));
    for name in ["disc.stl", "wheel.stl", "bar.stl"] {
        write(&cad.join(name), "x");
    }
    lib.use_model(None).unwrap();
    lib.sync(&scan(&[cad]).files, &[], false).unwrap();
    let round = |cx: f32, cy: f32| move |x: f32, y: f32| (x - cx).hypot(y - cy) < 280.0;
    let draw = |name: &str, inside: &dyn Fn(f32, f32) -> bool, size: [u32; 3]| {
        let picture = image::RgbaImage::from_fn(768, 768, |x, y| {
            image::Rgba(if inside(x as f32, y as f32) { [150, 160, 180, 255] } else { [0; 4] })
        });
        let path = dir.path().join("picture.webp");
        picture.save(&path).unwrap();
        let vector = shapes::vector(&path).unwrap();
        assert!((vector.iter().map(|v| v * v).sum::<f32>().sqrt() - 1.0).abs() < 1e-5);
        let serde_json::Value::Object(facts) = serde_json::json!({"size": size}) else { unreachable!() };
        lib.converted(&named(&lib, name), facts, Status::Ready).unwrap();
        lib.add_vectors(Kind::Shape, &[(named(&lib, name), vector)]).unwrap();
    };
    draw("disc.stl", &round(384.0, 384.0), [50, 50, 9]);
    draw("wheel.stl", &round(375.0, 395.0), [50, 50, 9]);
    draw("bar.stl", &|x, y| x > 20.0 && x < 740.0 && y > 350.0 && y < 420.0, [100, 8, 9]);
    let near = similar(&lib, &lib.files(), &named(&lib, "disc.stl")).unwrap();
    assert_eq!(near.iter().map(|f| f.name()).collect::<Vec<_>>(), ["wheel.stl", "bar.stl"]);
}
