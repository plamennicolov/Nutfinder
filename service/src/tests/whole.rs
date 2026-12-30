//! The whole service, asked as the window asks it. The CAD files are read by the real reader, which must have been built
//! before (cargo tools reader); only the search model is a stand-in.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::viewer::ask as ask_viewer;
use super::{date, write};
use crate::error::{Error, Result};
use crate::library::{Kind, Status};
use crate::models::model;
use crate::safety::resolved;
use crate::engine::{Engine, Load};
use crate::{Icons, Options, Request, Response, Service, Viewer};

const FIRST: &str = "embeddinggemma-2";
const SECOND: &str = "mistral-multimodal-embed-1b";
/// While a file with this name exists next to the index, the model does not answer to searches
const SILENT: &str = "silent";

/// Makes a vector of the letters in each word, and the same one for every picture
struct Words {
    silent: PathBuf,
    looked: Arc<AtomicBool>,
}

fn of_words(text: &str) -> Vec<f32> {
    let mut vector = [0.01f32; 32];
    for word in text.to_lowercase().split_whitespace() {
        vector[word.bytes().map(usize::from).sum::<usize>() % 32] += 1.0;
    }
    let length = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
    vector.iter().map(|v| v / length).collect()
}

impl Engine for Words {
    fn device(&self) -> &str {
        "cpu"
    }

    fn batch(&self) -> usize {
        4
    }

    fn query(&self, text: &str) -> Result<Vec<f32>> {
        if self.silent.exists() { Err(Error::File("the graphics driver was reset".into())) } else { Ok(of_words(text)) }
    }

    fn names(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        Ok(texts.iter().map(|t| of_words(t)).collect())
    }

    fn pictures(&self, paths: &[PathBuf]) -> Result<Vec<Vec<f32>>> {
        self.looked.store(true, Ordering::SeqCst);
        paths.iter().map(|p| match std::fs::read(p)?.len() {
            4 => Err(Error::File("cannot read this one".into())), // see one_bad_picture_does_not_stop_the_others
            _ => Ok(of_words("picture")),
        }).collect()
    }
}

fn no_bin() -> crate::bin::Bin {
    Box::new(|path| unreachable!("nobody asked to delete {}", path.display()))
}

struct App {
    service: Arc<Service>,
    dir: tempfile::TempDir, // after the service: Windows removes no folder whose files are open
    looked: Arc<AtomicBool>,
}

fn stl([x, y, z]: [f32; 3]) -> Vec<u8> {
    let corner = |n: usize| [if n & 1 > 0 { x } else { 0.0 }, if n & 2 > 0 { y } else { 0.0 }, if n & 4 > 0 { z } else { 0.0 }];
    let sides = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    let mut out = [&[0; 80][..], &12u32.to_le_bytes()].concat();
    for side in sides {
        for three in [[0, 1, 2], [0, 2, 3]] {
            out.extend([0; 12]);
            three.iter().flat_map(|n| corner(side[*n])).for_each(|v| out.extend(v.to_le_bytes()));
            out.extend([0; 2]);
        }
    }
    out
}

fn pdf(pages: usize) -> String {
    let kids: String = (0..pages).map(|n| format!("{} 0 R ", n + 3)).collect();
    let all: String = (0..pages).map(|n| format!("{} 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 300]>>endobj\n", n + 3)).collect();
    format!("%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Count {pages}/Kids[{kids}]>>endobj\n{all}\
        trailer<</Root 1 0 R>>\n%%EOF")
}

/// Everything about a folder that must stay the same: names, sizes, times and contents
fn tree(folder: &Path) -> Vec<(PathBuf, std::time::SystemTime, Vec<u8>)> {
    let mut all = vec![(folder.to_path_buf(), std::fs::metadata(folder).unwrap().modified().unwrap(), Vec::new())];
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        if entry.path().is_dir() {
            all.extend(tree(&entry.path()));
        } else {
            all.push((entry.path(), entry.metadata().unwrap().modified().unwrap(), std::fs::read(entry.path()).unwrap()));
        }
    }
    all.sort();
    all
}

fn wait(what: &str, check: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !check() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

impl App {
    /// Three files, and a model that is chosen
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let cad = dir.path().join("cad");
        write(&cad.join("bracket_left.stl"), stl([10.0, 20.0, 30.0]));
        write(&cad.join("parts/Опора M8x20.stl"), stl([5.0, 5.0, 5.0]));
        write(&cad.join("wheel.stl"), stl([3.0, 9.0, 9.0]));
        write(&dir.path().join("config.json"),
            json!({"source_dirs": [cad], "index_dir": dir.path().join("index"), "model": FIRST}).to_string());
        for name in [FIRST, SECOND] { // files of the right size, but empty
            for (file, bytes, _) in model(name).unwrap().files {
                let path = dir.path().join("index/ai").join(name).join(file);
                write(&path, "");
                std::fs::File::options().write(true).open(path).unwrap().set_len(*bytes).unwrap();
            }
        }
        Self::open(dir)
    }

    fn open(dir: tempfile::TempDir) -> Self {
        let looked = Arc::new(AtomicBool::new(false));
        let (seen, silent) = (looked.clone(), dir.path().join(SILENT));
        let load: Load = Box::new(move |_, name, _| match name {
            FIRST | SECOND => Ok(Arc::new(Words { silent: silent.clone(), looked: seen.clone() })),
            _ => unreachable!("no other model is offered"),
        });
        Self::with(dir, load, looked)
    }

    fn with(dir: tempfile::TempDir, load: Load, looked: Arc<AtomicBool>) -> Self {
        let options = Options {
            root: Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().into(), config: dir.path().join("config.json"),
            version: "0.0.1".into(), workers: Some(2),
        };
        let service = Service::with(options, load, no_bin()).unwrap();
        Self { dir, service, looked }
    }

    fn started() -> Self {
        let app = Self::new();
        app.service.start();
        app.settle();
        app
    }

    /// Written like the paths in the gallery: on some PCs the folder for temporary files has a short name, as in RUNNER~1
    fn cad(&self) -> PathBuf {
        resolved(self.dir.path()).join("cad")
    }

    fn is_settled(&self) -> bool {
        let (now, library) = (self.service.status(), &self.service.library);
        now["busy"] == false && self.service.last_scan().is_some() && now["embedding"].is_null()
            && (now["model"] != "ready" || [Kind::Picture, Kind::Name].iter().all(|k| library.without_vector(*k).is_empty()))
    }

    fn settle(&self) {
        wait("the work does not end", || self.is_settled());
    }

    fn rescan(&self) {
        assert_eq!(self.ask("POST", "/api/rescan", json!(null)).0, 200);
        self.settle();
    }

    fn raw(&self, method: &str, path: &str, body: &Value) -> Response {
        self.service.answer(&Request { method, path, body: body.to_string().as_bytes() })
    }

    fn ask(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let answer = self.raw(method, path, &body);
        assert_eq!(answer.kind, "application/json");
        (answer.status, serde_json::from_slice(&answer.body).unwrap())
    }

    fn get(&self, path: &str) -> Value {
        let (status, body) = self.ask("GET", path, json!(null));
        assert_eq!(status, 200, "{path}: {body}");
        body
    }

    fn list(&self, query: &[(&str, &str)]) -> Vec<Value> {
        let query: String = form_urlencoded::Serializer::new(String::new()).extend_pairs(query).finish();
        self.get(&format!("/api/files?{query}"))["results"].as_array().unwrap().clone()
    }

    fn names(&self, query: &[(&str, &str)]) -> Vec<String> {
        self.list(query).iter().map(|f| f["name"].as_str().unwrap().to_string()).collect()
    }

    fn file(&self, name: &str) -> Value {
        self.list(&[]).into_iter().find(|f| f["name"] == name).unwrap_or_else(|| panic!("{name} is not there"))
    }

    fn model(&self, file: &Value) -> Vec<u8> {
        let answer = self.raw("GET", &format!("/api/model/{}", file["id"]), &json!(null));
        assert!(answer.status == 200 && answer.body.starts_with(b"glTF"), "{}", String::from_utf8_lossy(&answer.body));
        answer.body
    }

    /// Names of the 3D copies
    fn copies(&self) -> Vec<String> {
        let mut all: Vec<_> = std::fs::read_dir(self.dir.path().join("index/models")).unwrap().flatten()
            .map(|e| e.file_name().into_string().unwrap()).collect();
        all.sort();
        all
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.service.close();
        let _ = std::fs::remove_dir_all(self.dir.path().join("index/ai")); // 2 GB, so not even a failed test may leave them
    }
}

#[test]
fn browse_filter_and_sort() {
    let app = App::started();
    let mut all = app.names(&[]);
    all.sort();
    assert_eq!(all, ["bracket_left.stl", "wheel.stl", "Опора M8x20.stl"]);
    assert_eq!(app.names(&[("folder", text(&app.cad().join("parts")))]), ["Опора M8x20.stl"]);
    assert!(app.names(&[("types", "step")]).is_empty());
    let first = app.get("/api/files?sort=name&limit=2");
    assert_eq!((&first["has_more"], &first["total"], first["results"].as_array().unwrap().len()), (&json!(true), &json!(3), 2));
    assert_eq!(app.names(&[("sort", "name"), ("limit", "2"), ("offset", "2")]), ["Опора M8x20.stl"]);
    for wrong in ["limit=0", "limit=x", "offset=-1", "sort=other"] {
        assert_eq!(app.ask("GET", &format!("/api/files?{wrong}"), json!(null)).0, 422, "{wrong}");
    }
}

#[test]
fn search_and_its_conditions() {
    let app = App::started();
    assert_eq!(app.names(&[("q", "left bracket")])[0], "bracket_left.stl");
    assert_eq!(app.names(&[("q", "опора")])[0], "Опора M8x20.stl");
    let found = app.get("/api/files?q=over+25+mm");
    assert_eq!((&found["total"], &found["understood"], &found["names_only"]), (&json!(1), &json!(["25 mm or more"]), &json!(false)));
    write(&app.dir.path().join(SILENT), "");
    let found = app.get("/api/files?q=wheel"); // for example the graphics driver was reset
    assert_eq!((&found["total"], &found["names_only"]), (&json!(1), &json!(true)));
}

#[test]
fn search_works_by_name_without_the_model() {
    let app = App::new();
    app.service.close();
    let App { dir, .. } = &app;
    let dir2 = tempfile::tempdir().unwrap();
    let config = json!({"source_dirs": [dir.path().join("cad")], "index_dir": dir.path().join("index"), "model": FIRST});
    write(&dir2.path().join("config.json"), config.to_string());
    let broken = App::with(dir2, Box::new(|_, _, _| Err(Error::File("no model".into()))), Arc::default());
    broken.service.start();
    wait("no error", || broken.is_settled() && broken.service.status()["model"] == "error");
    let status = broken.get("/api/status");
    assert_eq!((&status["model_error"]["code"], &status["count"]["ready"]), (&json!("model_failed"), &json!(3)));
    let found = broken.get("/api/files?q=wheel");
    assert_eq!((&found["total"], &found["names_only"]), (&json!(1), &json!(true)));
}

#[test]
fn thumbnail_model_and_similar() {
    let app = App::started();
    let file = app.file("bracket_left.stl");
    assert_eq!(file["facts"]["size"], json!([10.0, 20.0, 30.0]));
    let thumb = app.raw("GET", &format!("/thumb/{}?v=1", file["id"]), &json!(null));
    assert!(thumb.kind == "image/webp" && thumb.may_keep && thumb.body.starts_with(b"RIFF"));
    assert_eq!(file["facts"]["lines"], true);
    let mut looks = vec![thumb.body]; // each style has a picture of its own
    for style in ["plain", "wire", "hidden"] {
        let other = app.raw("GET", &format!("/thumb/{}?v=1&style={style}", file["id"]), &json!(null)).body;
        assert!(other.starts_with(b"RIFF") && !looks.contains(&other), "{style}");
        looks.push(other);
    }
    assert_eq!(app.raw("GET", &format!("/thumb/{}?style=other", file["id"]), &json!(null)).body, looks[0]);
    app.model(&file);
    assert_eq!(app.get(&format!("/api/similar/{}", file["id"]))["total"], 2);
    for path in ["/api/model/999", "/thumb/999", "/thumb/..", "/api/files/x", "/api/other", "/"] {
        assert_eq!(app.ask("GET", path, json!(null)).0, 404, "{path}");
    }
}

#[test]
fn the_outermost_points_are_there_before_the_model_also_for_an_older_index() {
    let app = App::new();
    write(&app.dir.path().join("cad/pin.step"), include_bytes!("../../../reader/tests/data/pin.step"));
    app.service.start();
    app.settle();
    let points = |app: &App, name: &str| -> Vec<i16> {
        let file = app.file(name);
        assert!(file["facts"].get("outline").is_none(), "the list would be too long");
        serde_json::from_value(app.get(&format!("/api/outline/{}", file["id"]))["points"].clone()).unwrap()
    };
    let bracket = points(&app, "bracket_left.stl");
    let long = 1400f64.sqrt();
    assert_eq!(bracket.len(), 8 * 3);
    for p in bracket.as_chunks::<3>().0 {
        assert_eq!(p.map(|v| (f64::from(v).abs() / 32767.0 * long).round()), [10.0, 20.0, 30.0]);
    }
    let pin = points(&app, "pin.step");
    assert!(pin.len() > 8 * 3);
    let revision = app.file("pin.step")["revision"].clone();

    let index = rusqlite::Connection::open(app.dir.path().join("index/index.db")).unwrap();
    index.execute("DELETE FROM outlines", []).unwrap();
    assert!(points(&app, "pin.step").is_empty());
    app.rescan();
    assert_eq!(points(&app, "bracket_left.stl"), bracket);
    let again = points(&app, "pin.step"); // from its 3D copy, which has smaller numbers
    assert_eq!(again.len(), pin.len());
    assert!(again.iter().zip(&pin).all(|(a, b)| a.abs_diff(*b) <= 2));
    assert_eq!(app.file("pin.step")["revision"], revision); // and nothing else was made again
    assert!(std::fs::read_dir(app.dir.path().join("index/work")).unwrap().flatten().all(|e| e.path().is_dir()));
    assert_eq!(app.ask("GET", "/api/outline/999", json!(null)).0, 404);
}

#[test]
fn a_broken_file_is_listed_with_a_reason() {
    let app = App::started();
    write(&app.cad().join("broken.stl"), "solid nothing");
    app.rescan();
    let failed = app.get("/api/library")["failed"].clone();
    assert!(failed.as_array().unwrap().len() == 1 && failed[0]["error"].is_string(), "{failed}");
    assert_eq!(failed[0]["path"], text(&app.cad().join("broken.stl")));
}

#[test]
fn a_program_for_each_kind() {
    let app = App::new();
    let [cad, own] = ["CAD.exe", "Nutfinder.exe"].map(|n| app.dir.path().join(n));
    [&cad, &own].iter().for_each(|p| write(p, ""));
    let choose = |kind: &str, path: Value| app.ask("POST", "/api/programs", json!({"kind": kind, "path": path}));
    let chosen = |all: &Value, kind: &str| all["kinds"].as_array().unwrap().iter().find(|k| k["kind"] == kind).unwrap()["chosen"].clone();
    let (status, all) = choose("step", json!(cad));
    assert_eq!((status, chosen(&all, "step"), chosen(&all, "stl")), (200, json!({"name": "CAD", "path": cad}), json!(null)));
    assert_eq!(app.get("/api/programs"), all);
    assert_eq!(choose("step", json!(own)), (422, json!({"detail": {"code": "not_a_program"}}))); // it would lead back here
    assert_eq!(choose("unknown", json!(cad)).0, 422);
    let saved = || serde_json::from_slice::<Value>(&std::fs::read(app.dir.path().join("config.json")).unwrap()).unwrap();
    assert_eq!(saved()["programs"], json!({"step": {"name": "CAD", "path": cad}}));
    assert_eq!(choose("step", json!(null)).0, 200);
    assert_eq!(saved()["programs"], json!({}));
    assert!(app.get("/api/programs/offered")["step"].is_array());
}

#[test]
fn adding_and_removing_folders() {
    let app = App::started();
    let extra = resolved(app.dir.path()).join("extra");
    write(&extra.join("gear.stl"), stl([1.0, 2.0, 3.0]));
    let put = |paths: &[&Path]| app.ask("POST", "/api/library", json!({"source_dirs": paths}));
    assert_eq!(put(&[&app.cad(), &extra]), (200, json!({"source_dirs": [app.cad(), extra]})));
    app.settle();
    assert_eq!(app.names(&[]).len(), 4);
    let saved: Value = serde_json::from_slice(&std::fs::read(app.dir.path().join("config.json")).unwrap()).unwrap();
    assert_eq!(saved["source_dirs"], json!([app.cad(), extra]));
    put(&[&extra]);
    app.settle();
    assert_eq!(app.names(&[]), ["gear.stl"]);
    assert!(app.cad().join("wheel.stl").is_file());
    let refused = |path: &Path| put(&[path]).1["detail"]["code"].clone();
    assert_eq!(refused(&app.dir.path().join("missing")), "folder_not_found");
    assert_eq!(refused(Path::new("relative")), "folder_not_found");
    assert_eq!(refused(app.dir.path()), "folder_contains_index");
    assert_eq!(refused(&app.dir.path().join("index/thumbs")), "folder_contains_index");
}

#[test]
fn a_folder_with_the_settings_in_it_is_refused() {
    let app = App::new();
    app.service.close();
    let settings = tempfile::tempdir().unwrap(); // the index is elsewhere, so that only the settings are in the way
    write(&settings.path().join("config.json"), json!({"index_dir": app.dir.path().join("index")}).to_string());
    let app = App::open(settings);
    let answer = app.ask("POST", "/api/library", json!({"source_dirs": [app.dir.path()]}));
    assert_eq!((answer.0, &answer.1["detail"]["code"]), (400, &json!("folder_contains_index")));
    assert!(app.service.config().source_dirs.is_empty());
}

#[test]
fn a_file_is_found_by_its_path() {
    let app = App::new();
    app.service.start();
    app.rescan();
    let found = |path: &Path| app.ask("GET", &format!("/api/file-at?path={}", text(path).replace(' ', "+")), json!(null));
    let (status, file) = found(&app.cad().join("parts/../parts/Опора M8x20.stl"));
    assert_eq!((status, &file["name"]), (200, &json!("Опора M8x20.stl")));
    assert_eq!(found(&app.cad().join("other.stl")), (404, json!({"detail": {"code": "not_in_gallery"}})));
}

#[test]
fn a_step_copy_replaces_nothing() {
    let app = App::new();
    let source = app.cad().join("box.brep");
    write(&source, include_bytes!("../../../reader/tests/data/box.brep"));
    write(&app.cad().join("broken.igs"), "nothing");
    app.service.start();
    app.settle();
    let before = tree(&app.cad());
    let save = |name: &str, to: &Path| {
        app.ask("POST", &format!("/api/files/{}/convert", app.file(name)["id"]), json!({"path": to}))
    };
    let to = resolved(app.dir.path()).join("Кутия.step");
    let (status, made) = save("box.brep", &to);
    assert_eq!((status, &made["path"], &made["facts"]["volume"], &made["facts"]["changed"]), (200, &json!(to), &json!(6000.0), &json!(false)));
    let data = std::fs::read(&to).unwrap();
    assert!(data.starts_with(b"ISO-10303-21;") && data.trim_ascii_end().ends_with(b"END-ISO-10303-21;"));

    let refused = |name: &str, to: &Path| {
        let (status, answer) = save(name, to);
        assert!(status >= 400);
        answer["detail"]["code"].as_str().unwrap().to_string()
    };
    let other = to.with_file_name("other.step");
    assert_eq!(refused("box.brep", &to), "convert_exists");
    assert_eq!(refused("box.brep", &source), "convert_not_step"); // not even with the wrong ending
    assert_eq!(refused("box.brep", Path::new("relative.step")), "convert_not_step");
    assert_eq!(refused("wheel.stl", &other), "convert_not_step");
    assert_eq!(refused("broken.igs", &other), "convert_failed");
    assert_eq!(refused("box.brep", &other.join("no folder/a.step")), "convert_not_saved");
    assert!(std::fs::read(&to).unwrap() == data && !other.exists());
    assert_eq!(tree(&app.cad()), before);

    // It may stand beside the original, if that is where its owner wants it
    let beside = app.cad().join("box.step");
    assert_eq!(save("box.brep", &beside).0, 200);
    std::fs::remove_file(&beside).unwrap();
    assert_eq!(tree(&app.cad()).into_iter().filter(|(path, ..)| path.is_file()).collect::<Vec<_>>(),
        before.into_iter().filter(|(path, ..)| path.is_file()).collect::<Vec<_>>());
}

#[test]
fn icons_for_explorer_follow_the_files() {
    static TOLD: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let app = App::new();
    let (home, plan) = (app.dir.path().join("explorer"), app.cad().join("plan.pdf"));
    write(&plan, pdf(1));
    write(&app.cad().join("broken.pdf"), "no drawing");
    write(&home.join("pictures/old.ico"), "of a file that is gone");
    let before = tree(&app.cad());
    let icons = || -> Vec<_> {
        std::fs::read_dir(home.join("pictures")).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect()
    };
    let is_done = |others: &[String]| icons().len() == 1 && !others.contains(&icons()[0]) && !icons()[0].ends_with(".tmp");
    app.service.set_icons(Some(Icons { home: home.clone(), endings: ["pdf".to_string()].into(), tell: |paths| TOLD.lock().unwrap().extend_from_slice(paths) }));
    app.service.start();
    app.settle();
    wait("there is no icon", || is_done(&["old.ico".into()]));
    let first = icons();
    assert!(std::fs::read(home.join("pictures").join(&first[0])).unwrap().starts_with(&[0, 0, 1, 0]));
    wait("Explorer was not told", || *TOLD.lock().unwrap() == [text(&plan)]);
    assert_eq!(tree(&app.cad()), before); // nothing was written there

    write(&plan, pdf(2)); // a changed file gets another one
    app.rescan();
    wait("the icon does not follow", || is_done(&first));
    app.service.set_icons(None);
    std::fs::remove_file(&plan).unwrap();
    app.rescan();
    assert_eq!(icons().len(), 1); // switched off: nobody looks after them any more
}

/// Deleting has one way only, see delete.rs, and that wants the path of the file that was confirmed
#[test]
fn there_is_no_other_way_to_delete_a_file() {
    let app = App::started();
    let before = tree(&app.cad());
    let id = app.file("wheel.stl")["id"].clone();
    for method in ["DELETE", "PATCH", "POST", "PUT"] {
        for path in ["", "/delete", "/trash", "/remove", "/rename"] {
            let status = if (method, path) == ("POST", "/delete") { 422 } else { 404 };
            assert_eq!(app.ask(method, &format!("/api/files/{id}{path}"), json!({})).0, status, "{method} {path}");
        }
    }
    assert_eq!(tree(&app.cad()), before);
}

#[test]
fn changed_folders_interrupt_running_work() {
    let app = App::new();
    for n in 0..30 {
        write(&app.cad().join(format!("n{n}.stl")), stl([1.0, 2.0, 3.0]));
    }
    app.service.start();
    wait("nothing is prepared", || app.service.status()["task"]["stage"] == "convert");
    app.service.set_folders(&[]).unwrap();
    app.settle();
    assert!(app.service.library.files().is_empty());
}

#[test]
fn a_restart_reuses_the_index() {
    let app = App::started();
    app.service.close();
    let options = Options { root: "/".into(), config: app.dir.path().join("config.json"), version: String::new(), workers: None };
    let again = Service::with(options, Box::new(|_, _, _| unreachable!()), no_bin()).unwrap();
    again.library.use_model(Some(model(FIRST).unwrap().signature)).unwrap();
    assert_eq!(again.library.with_status(Status::Ready).len(), 3);
    assert!(again.library.without_vector(Kind::Picture).is_empty());
}

#[test]
fn a_scan_of_a_project() {
    let app = App::started();
    let scan = app.cad().join("Brakes").join("data").join("a-1");
    let points: String = (0..81).map(|n| format!("{} {} 0\n", n % 9, n / 9)).collect();
    write(&app.cad().join("Brakes/IS200.revo"), json!({"name": "IS200", "nodes": [{"guid": "a-1", "name": "18Z caliper"}]}).to_string());
    write(&scan.join("property.rvproj"), json!({"fuse_file": "fuse.ply"}).to_string());
    write(&scan.join("fuse.ply"),
        format!("ply\nformat ascii 1.0\nelement vertex 81\nproperty float x\nproperty float y\nproperty float z\nend_header\n{points}"));
    app.rescan();
    let file = app.list(&[("q", "caliper"), ("types", "revo")])[0].clone();
    assert_eq!([&file["name"], &file["ext"], &file["status"]], ["18Z caliper", "revo", "ready"], "{file}");
    assert_eq!(file["path"], text(&scan.join("fuse.ply")));
    assert_eq!(file["shown"], text(&app.cad().join("Brakes").join("18Z caliper.revo")));
    assert_eq!(file["facts"]["points"], 81);
    app.model(&file);
    assert_eq!(app.get("/api/status")["types"], json!(["stl", "revo"]));
}

#[test]
fn notes_and_turned_drawings() {
    let app = App::started();
    let before = tree(&app.cad());
    let id = app.file("wheel.stl")["id"].clone();
    let path = format!("/api/files/{id}/notes");
    let (status, file) = app.ask("POST", &path, json!({"fields": [["Purpose", "pottery"]], "text": "second try"}));
    assert_eq!((status, &file["notes"]), (200, &json!({"fields": [["Purpose", "pottery"]], "text": "second try"})));
    app.settle();
    assert_eq!(app.names(&[("q", "pottery")])[0], "wheel.stl");
    assert_eq!(app.ask("POST", &path, json!({"fields": [], "text": "x".repeat(20_001)})).0, 422);
    assert_eq!(app.ask("POST", &format!("/api/files/{id}/turn"), json!({"turn": 1})).0, 409); // not a drawing
    assert_eq!(app.ask("POST", &format!("/api/files/{id}/lost-notes"), json!({"path": "/x"})).0, 409);
    assert_eq!(tree(&app.cad()), before);

    write(&app.cad().join("plan.pdf"), pdf(2));
    app.rescan();
    let plan = app.file("plan.pdf");
    let size = |file: &Value| image::load_from_memory(&app.raw("GET", &format!("/thumb/{}", file["id"]), &json!(null)).body).unwrap();
    let old = size(&plan);
    let (status, turned) = app.ask("POST", &format!("/api/files/{}/turn", plan["id"]), json!({"turn": 1}));
    assert_eq!((status, &turned["facts"]["turn"]), (200, &json!(1)));
    assert_ne!(turned["revision"], plan["revision"]);
    assert_eq!((size(&turned).width(), size(&turned).height()), (old.height(), old.width()));
    app.settle();
    assert_eq!(app.ask("POST", &format!("/api/files/{}/turn", plan["id"]), json!({"turn": 4})).0, 422);
}

#[test]
fn pages_of_a_drawing() {
    let app = App::new();
    write(&app.cad().join("plan.pdf"), pdf(2));
    app.service.start();
    app.settle();
    let id = app.file("plan.pdf")["id"].clone();
    assert_eq!(app.get(&format!("/api/pages/{id}"))["pages"].as_array().unwrap().len(), 2);
    let part = app.raw("GET", &format!("/api/pages/{id}/1?width=300&left=0&top=0&right=0.5&bottom=0.5"), &json!(null));
    assert_eq!((part.status, part.kind), (200, "image/png"));
    assert_eq!(part.body[16..20], 300u32.to_be_bytes()); // the width in a PNG file
    for (query, status) in [("", 422), ("width=9000", 422), ("width=9&left=0.5&right=0.5", 400), ("width=9&left=NaN", 422), ("width=9&turn=4", 422)] {
        assert_eq!(app.ask("GET", &format!("/api/pages/{id}/0?{query}"), json!(null)).0, status, "{query}");
    }
    assert_eq!(app.ask("GET", &format!("/api/pages/{}", app.file("wheel.stl")["id"]), json!(null)).0, 409);
}

// ---- 3D copies ----

fn with_steps() -> App {
    let app = App::new();
    let step = include_str!("../../../reader/tests/data/box.step");
    for name in ["box.step", "pin.step"] {
        write(&app.cad().join(name), step);
    }
    date(&app.cad().join("pin.step"), 1_700_000_000); // older than the other
    app
}

fn choose(app: &App, kind: &str, limit_gb: Option<f64>) {
    assert_eq!(app.ask("POST", "/api/copies", json!({"kind": kind, "limit_gb": limit_gb})).0, 200);
    app.settle();
}

#[test]
fn every_form_of_the_copies_and_the_way_back() {
    let app = with_steps();
    let before = tree(&app.cad());
    app.service.start();
    app.settle();
    let files = [app.file("box.step"), app.file("pin.step")];
    let ids: Vec<_> = files.iter().map(|f| f["id"].to_string()).collect();
    let named = |end: &str| {
        let mut all: Vec<_> = ids.iter().map(|id| format!("{id}.{end}")).collect();
        all.sort();
        all
    };
    let report = || app.get("/api/library")["copies"].clone();
    let first = report();
    assert_eq!([&first["kind"], &first["limit_gb"], &first["files"], &first["measured"]], [&json!("plain"), &json!(5.0), &json!(2), &json!(2)]);
    assert_eq!(first["stored"], first["full"]["plain"]);
    assert!(first["full"]["compact"].as_u64() > Some(0));
    let exact = files.each_ref().map(|f| app.model(f));

    choose(&app, "compact", Some(5.0));
    assert_eq!((app.copies(), report()["stored"].clone()), (named("small"), first["full"]["compact"].clone()));
    choose(&app, "none", Some(5.0));
    assert!(app.copies().is_empty());
    assert_eq!(report()["full"], first["full"]);
    choose(&app, "compact", Some(5.0));
    choose(&app, "plain", None);
    assert_eq!(app.copies(), named("glb.gz"));
    assert_eq!(files.each_ref().map(|f| app.model(f)), exact); // not the rounded ones
    let one = first["full"]["plain"].as_f64().unwrap() / 2.0;
    choose(&app, "plain", Some(one * 1.5 / (1u64 << 30) as f64));
    assert_eq!(app.copies().len(), 1); // the last one opened may stay
    choose(&app, "plain", Some(1e-8)); // 10 bytes
    assert!(app.copies().is_empty());
    for wrong in [json!({"kind": "tiny", "limit_gb": 1}), json!({"kind": "plain", "limit_gb": 0})] {
        assert_eq!(app.ask("POST", "/api/copies", wrong).0, 422);
    }
    assert_eq!(tree(&app.cad()), before);
}

#[test]
fn a_model_of_a_file_that_changed_meanwhile_is_not_kept() {
    let app = App::started();
    let file = app.file("wheel.stl");
    app.model(&file);
    wait("the copy is not kept", || app.copies() == [format!("{}.glb.gz", file["id"])]);
    let path = app.cad().join("wheel.stl");
    write(&path, stl([1.0, 2.0, 3.0]));
    date(&path, 1);
    app.rescan();
    assert!(app.copies().is_empty());
}

// ---- long PDF files, and files in the cloud ----

#[test]
fn long_pdf_files_are_left_out_until_the_limit_changes() {
    let app = App::new();
    write(&app.cad().join("drawing.pdf"), pdf(10));
    write(&app.cad().join("book.pdf"), pdf(11));
    let before = tree(&app.cad());
    app.service.start();
    app.settle();
    let has = |name: &str| app.names(&[]).iter().any(|n| n == name);
    assert!(has("drawing.pdf") && !has("book.pdf"));
    assert_eq!(app.get("/api/status")["count"], json!({"total": 4, "ready": 4}));
    let library = app.get("/api/library");
    assert_eq!((&library["pdf_pages"], &library["long"][0]["pages"], &library["dirs"][0]["files"]), (&json!(10), &json!(11), &json!(4)));

    let limit = |pages: Value| app.ask("POST", "/api/pdf-pages", json!({"pages": pages})).0;
    assert_eq!(limit(Value::Null), 200);
    app.settle();
    let revision = app.file("book.pdf")["revision"].clone();
    limit(json!(5)); // at once, without reading the files again
    assert!(!has("drawing.pdf") && !has("book.pdf"));
    limit(json!(11));
    assert_eq!(app.file("book.pdf")["revision"], revision);
    assert_eq!(limit(json!(0)), 422);
    app.settle();
    assert_eq!(tree(&app.cad()), before);
}

/// On this system the tests mark such files by taking away all rights, see is_online_only
#[cfg(unix)]
fn away(path: &Path, is_away: bool) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, PermissionsExt::from_mode(if is_away { 0o000 } else { 0o644 })).unwrap();
}

#[cfg(unix)]
fn fetched(app: &App, id: &Value) -> Value {
    let path = format!("/api/files/{id}/fetch");
    assert_eq!(app.ask("POST", &path, json!(null)).0, 200);
    wait("the download does not end", || !["download", "prepare"].contains(&app.get(&path)["stage"].as_str().unwrap()));
    app.get(&path)
}

#[cfg(unix)]
#[test]
fn a_file_in_the_cloud_comes_down_only_when_it_is_opened() {
    let app = App::new();
    let (part, book) = (app.cad().join("cloud.stl"), app.cad().join("book.pdf"));
    write(&part, stl([10.0, 20.0, 30.0]));
    write(&book, pdf(12));
    away(&part, true);
    away(&book, true);
    app.service.start();
    app.settle();
    let file = app.file("cloud.stl");
    let id = &file["id"];
    assert_eq!(file["status"], "online");
    assert_eq!(app.ask("GET", &format!("/api/files/{id}/fetch"), json!(null)).0, 404);
    let refused = app.ask("GET", &format!("/api/model/{id}"), json!(null));
    assert_eq!(refused, (409, json!({"detail": {"code": "online_only"}})));

    away(&part, false);
    let state = fetched(&app, id);
    assert_eq!((&state["stage"], &state["done"], &state["total"]), (&json!("done"), &file["bytes"], &file["bytes"]));
    let now = app.get(&format!("/api/files/{id}"));
    assert_eq!((&now["status"], &now["facts"]["size"]), (&json!("ready"), &json!([10.0, 20.0, 30.0])));
    app.model(&now);
    app.settle(); // the search has learned it

    let book_id = app.file("book.pdf")["id"].clone(); // a long one is shown because it was opened, but not kept
    away(&book, false);
    assert_eq!(fetched(&app, &book_id)["stage"], "done");
    assert_eq!(app.get(&format!("/api/files/{book_id}"))["status"], "long");
    assert_eq!(app.raw("GET", &format!("/thumb/{book_id}"), &json!(null)).status, 200);
    assert!(!app.names(&[]).contains(&"book.pdf".to_string()));
}

#[cfg(unix)]
#[test]
fn a_download_that_fails_leaves_the_file_as_it_was() {
    let app = App::new();
    let part = app.cad().join("cloud.stl");
    write(&part, stl([1.0, 2.0, 3.0]));
    away(&part, true);
    app.service.start();
    app.settle();
    let id = app.file("cloud.stl")["id"].clone();
    std::fs::rename(&part, app.cad().join("cloud.gone")).unwrap();
    let state = fetched(&app, &id);
    assert!(state["stage"] == "error" && state["error"].is_string());
    assert_eq!(app.get(&format!("/api/files/{id}"))["status"], "online");
}

// ---- files in windows of their own ----

#[test]
fn a_file_in_a_window_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let (cad, work) = (dir.path().join("cad"), dir.path().join("viewer"));
    write(&cad.join("part.stl"), stl([10.0, 20.0, 30.0]));
    write(&cad.join("plan.pdf"), pdf(12)); // also a long one
    write(&cad.join("broken.stl"), "nothing");
    write(&cad.join("box.brep"), include_bytes!("../../../reader/tests/data/box.brep"));
    let before = tree(&cad);
    let viewer = Viewer::new(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap(), dir.path().join("config.json"), work.clone());
    let ask = |method: &str, path: &str, body: Value| ask_viewer(&viewer, method, path, &body);
    let raw = |path: &str| viewer.answer(&Request { method: "GET", path, body: b"" });
    let prepare = |name: &str| {
        let id = viewer.open(&cad.join(name)).0;
        let (status, file) = ask("POST", &format!("/api/files/{id}/prepare"), json!(null));
        assert_eq!((status, &file["id"]), (200, &json!(id)));
        file
    };

    let part = prepare("part.stl");
    assert_eq!((&part["status"], &part["facts"]["size"]), (&json!("ready"), &json!([10.0, 20.0, 30.0])));
    let model = format!("/api/model/{}", part["id"]);
    let first = raw(&model);
    assert_eq!((first.status, &first.body[..4]), (200, &b"glTF"[..]));
    assert_eq!(raw(&model).body, first.body); // the page was loaded again
    assert_eq!(raw(&format!("/thumb/{}", part["id"])).status, 404); // nobody needs one
    assert_eq!(raw(&format!("/api/pages/{}", part["id"])).status, 409);

    let plan = prepare("plan.pdf");
    let id = &plan["id"];
    assert_eq!(plan["status"], "ready");
    assert_eq!(raw(&format!("/thumb/{id}")).status, 200);
    assert_eq!(ask("GET", &format!("/api/pages/{id}"), json!(null)).1["pages"].as_array().unwrap().len(), 12);
    let page = raw(&format!("/api/pages/{id}/11?width=300"));
    assert_eq!((page.status, page.kind), (200, "image/png"));
    assert_eq!(ask("POST", &format!("/api/files/{id}/turn"), json!({"turn": 1})).1["facts"]["turn"], 1);
    assert_eq!(ask("POST", &format!("/api/files/{id}/turn"), json!({"turn": 4})).0, 422);

    let broken = prepare("broken.stl");
    assert!(broken["status"] == "failed" && broken["error"].is_string(), "{broken}");

    let solid = prepare("box.brep");
    let to = resolved(dir.path()).join("box.step");
    let (status, made) = ask("POST", &format!("/api/files/{}/convert", solid["id"]), json!({"path": to}));
    assert_eq!((status, &made["facts"]["volume"], to.is_file()), (200, &json!(6000.0), true));

    for file in [&part, &plan, &broken, &solid] {
        viewer.close(file["id"].as_i64().unwrap());
    }
    assert_eq!(std::fs::read_dir(&work).unwrap().count(), 0);
    viewer.close_all();
    assert!(!work.exists());
    assert_eq!(tree(&cad), before);
}

#[cfg(unix)]
#[test]
fn a_file_in_the_cloud_in_a_window_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("cloud.stl");
    write(&part, stl([10.0, 20.0, 30.0]));
    away(&part, true);
    let viewer = Viewer::new(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap(), dir.path().join("config.json"), dir.path().join("viewer"));
    let id = viewer.open(&part).0;
    let ask = |method: &str, path: &str| ask_viewer(&viewer, method, &format!("/api/files/{id}{path}"), &json!(null)).1;
    assert_eq!(ask("POST", "/prepare")["status"], "online"); // only looking does not bring it down
    away(&part, false);
    ask("POST", "/fetch");
    wait("the download does not end", || !["download", "prepare"].contains(&ask("GET", "/fetch")["stage"].as_str().unwrap()));
    assert_eq!(ask("GET", "/fetch")["stage"], "done");
    assert_eq!(ask("GET", "")["status"], "ready");
}

// ---- the search model ----

#[test]
fn changing_the_model() {
    let app = App::new();
    app.service.choose_model(None).unwrap();
    app.service.start();
    app.settle();
    assert_eq!(app.get("/api/status")["model"], "off");
    let file = app.list(&[("q", "wheel")])[0].clone();
    wait("no shapes", || app.service.library.without_vector(Kind::Shape).is_empty());
    assert_eq!(app.get(&format!("/api/similar/{}", file["id"]))["total"], 2); // also without a model
    let choose = |name: Value, state: &str| {
        assert_eq!(app.ask("POST", "/api/search-model", json!({"model": name})).0, 200);
        let chosen = |s: &Value| s["model"] == state && (name.is_null() || s["model_title"] == model(name.as_str().unwrap()).unwrap().title);
        wait("the model does not change", || chosen(&app.service.status()));
        app.settle();
    };
    choose(json!(FIRST), "ready");
    assert!(app.looked.load(Ordering::SeqCst));
    choose(json!(SECOND), "ready");
    assert_eq!(app.ask("POST", &format!("/api/search-model/{SECOND}/remove"), json!(null)).0, 409);
    app.looked.store(false, Ordering::SeqCst);
    choose(json!(FIRST), "ready");
    assert!(!app.looked.load(Ordering::SeqCst)); // it still knew the pictures
    let (status, report) = app.ask("POST", &format!("/api/search-model/{SECOND}/remove"), json!(null));
    assert_eq!((status, &report["chosen"], &report["device"], &report["models"][1]["here"]), (200, &json!(FIRST), &json!("cpu"), &json!(0)));
    assert_eq!(app.ask("POST", "/api/search-model", json!({"model": "other"})).0, 404);
    assert_eq!(app.ask("POST", "/api/search-model/other/remove", json!(null)).0, 404);
    choose(Value::Null, "off");
    assert!(app.service.library.vector(Kind::Picture, file["id"].as_i64().unwrap()).is_none());
}

#[test]
fn one_bad_picture_does_not_stop_the_others() {
    let app = App::new();
    app.service.choose_model(None).unwrap();
    app.service.start();
    app.settle();
    let bad = app.file("wheel.stl")["id"].as_i64().unwrap();
    std::fs::write(app.service.library.thumb(bad), "bad!").unwrap();
    app.service.choose_model(Some(FIRST)).unwrap();
    wait("not learned", || app.service.library.without_vector(Kind::Picture).len() == 1);
    assert_eq!(app.service.library.without_vector(Kind::Picture)[0].id, bad);
    assert!(app.service.status()["scan_error"].is_null());
}
