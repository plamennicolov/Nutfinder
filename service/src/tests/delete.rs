//! Deleting a file, with a Recycle Bin that is a folder of the test. Whatever is refused must leave every file in place.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};

use super::{named, write};
use crate::error::Error;
use crate::safety::resolved;
use crate::scan::scan;
use crate::{Options, Request, Service};

struct App {
    service: Arc<Service>,
    root: PathBuf,
    /// How often the Recycle Bin was asked
    asked: Arc<AtomicUsize>,
    _dir: tempfile::TempDir,
}

impl App {
    fn new(files: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = resolved(dir.path());
        std::fs::create_dir_all(root.join("cad")).unwrap();
        for name in files {
            write(&root.join("cad").join(name), *name);
        }
        write(&root.join("config.json"), json!({"source_dirs": [root.join("cad")], "index_dir": root.join("index"), "model": null}).to_string());
        let asked = Arc::new(AtomicUsize::new(0));
        let app = Self { service: Self::open(&root, asked.clone()), root, asked, _dir: dir };
        app.scan();
        app
    }

    fn open(root: &Path, asked: Arc<AtomicUsize>) -> Arc<Service> {
        let options = Options {
            root: Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().into(), config: root.join("config.json"),
            version: "0.0.1".into(), workers: Some(1),
        };
        let bin = root.join("bin");
        Service::with(options, Box::new(|_, _, _| unreachable!()), Box::new(move |path: &Path| {
            asked.fetch_add(1, Ordering::SeqCst);
            if path.to_string_lossy().contains("busy") {
                return Err(Error::Known("delete_in_use", String::new()));
            }
            std::fs::create_dir_all(&bin)?;
            std::fs::rename(path, bin.join(path.file_name().unwrap()))?;
            Ok(true)
        })).unwrap()
    }

    /// Without the threads of the service, which would need the real reader
    fn scan(&self) {
        let found = scan(&self.service.config().source_dirs);
        self.service.library.sync(&found.files, &[], false).unwrap();
    }

    fn ask(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let answer = self.service.answer(&Request { method, path, body: body.to_string().as_bytes() });
        (answer.status, serde_json::from_slice(&answer.body).unwrap())
    }

    /// Ask first and then delete, as the window does
    fn delete(&self, name: &str) -> Result<Value, String> {
        let file = named(&self.service.library, name);
        let address = format!("/api/files/{}/delete", file.id);
        let (status, plan) = self.ask("GET", &address, json!(null));
        let (done, answer) = self.ask("POST", &address, json!({"path": file.path}));
        let code = |v: &Value| v["detail"]["code"].as_str().unwrap().to_string();
        match (status, done) {
            (200, 200) => Ok(plan),
            (409, 409) if code(&plan) == code(&answer) => Err(code(&plan)),
            (200, 409) => Err(format!("later: {}", code(&answer))),
            _ => panic!("{status} {plan}, {done} {answer}"),
        }
    }

    fn lock(&self, folder: &Path, locked: bool) -> u16 {
        self.ask("POST", "/api/locks", json!({"path": folder, "locked": locked})).0
    }

    fn cad(&self) -> PathBuf {
        self.root.join("cad")
    }
}

#[test]
fn a_deleted_file_leaves_the_gallery_and_keeps_its_notes() {
    let app = App::new(&["a.step", "b.step"]);
    let file = named(&app.service.library, "a.step");
    app.service.notes.write(&file, vec![("Version".into(), "2".into())], "").unwrap();
    write(&app.service.library.thumb(file.id), "picture");
    let before = app.service.library.change();
    assert_eq!(app.delete("a.step").unwrap()["path"], file.path.as_str());
    assert!(!Path::new(&file.path).exists() && app.root.join("bin/a.step").is_file() && app.cad().join("b.step").is_file());
    assert_eq!(app.service.library.files().len(), 1);
    assert!(!app.service.library.thumb(file.id).exists() && app.service.library.change() > before);
    assert_eq!(app.ask("POST", &format!("/api/files/{}/delete", file.id), json!({"path": file.path})).0, 404);
    // It comes back out of the Recycle Bin
    std::fs::rename(app.root.join("bin/a.step"), &file.path).unwrap();
    app.scan();
    assert!(app.service.notes.get(&named(&app.service.library, "a.step").path).is_some());
}

#[test]
fn a_locked_folder_keeps_its_files_until_it_is_unlocked() {
    let app = App::new(&["a.step", "deep/er/b.step"]);
    let shown = || app.ask("GET", "/api/library", json!(null)).1["dirs"].clone();
    assert_eq!(shown()[0]["locked"], false); // new folders are open
    assert_eq!(app.lock(&app.cad(), true), 200);
    for name in ["a.step", "b.step"] {
        assert_eq!(app.delete(name).unwrap_err(), "delete_locked");
    }
    assert_eq!(app.lock(&app.root, true), 400); // not a folder of the gallery
    // The lock is in the settings, and holds after a new start
    let saved: Value = serde_json::from_slice(&std::fs::read(app.root.join("config.json")).unwrap()).unwrap();
    assert_eq!(saved["locked"], json!([app.cad()]));
    let again = App::open(&app.root, app.asked.clone());
    assert_eq!(again.check_deletable(&named(&again.library, "b.step")).unwrap_err().code(), Some("delete_locked"));
    assert_eq!(app.asked.load(Ordering::SeqCst), 0);
    assert_eq!(app.lock(&app.cad(), false), 200);
    assert!(app.delete("b.step").is_ok());
}

#[test]
fn a_lock_stays_when_its_folder_is_taken_out() {
    let app = App::new(&["a.step", "deep/b.step"]);
    let (cad, deep) = (app.cad(), app.cad().join("deep"));
    let set = |folders: &[&PathBuf]| assert_eq!(app.ask("POST", "/api/library", json!({"source_dirs": folders})).0, 200);
    set(&[&cad, &deep]);
    assert_eq!(app.lock(&deep, true), 200);
    set(&[&cad]);
    assert_eq!(app.delete("b.step").unwrap_err(), "delete_locked");
    let dirs = app.ask("GET", "/api/library", json!(null)).1["dirs"].clone();
    assert_eq!((&dirs[1]["path"], &dirs[1]["listed"], &dirs[1]["locked"]), (&json!(deep), &json!(false), &json!(true)));
    assert!(app.delete("a.step").is_ok());
    assert_eq!(app.lock(&deep, false), 200); // it can still be unlocked
    assert!(app.delete("b.step").is_ok());
}

#[test]
fn what_was_not_confirmed_or_has_changed_stays() {
    let app = App::new(&["a.step", "busy.step", "gone.step"]);
    let file = named(&app.service.library, "a.step");
    let address = format!("/api/files/{}/delete", file.id);
    assert_eq!(app.ask("POST", &address, json!({"path": "other.step"})).0, 422);
    assert_eq!(app.ask("POST", &address, json!(null)).0, 422);
    write(Path::new(&file.path), "another version");
    assert_eq!(app.delete("a.step").unwrap_err(), "delete_changed");
    std::fs::remove_file(app.cad().join("gone.step")).unwrap();
    assert_eq!(app.delete("gone.step").unwrap_err(), "file_missing");
    assert_eq!(app.asked.load(Ordering::SeqCst), 0);
    assert_eq!(app.delete("busy.step").unwrap_err(), "later: delete_in_use");
    assert!(app.cad().join("busy.step").is_file() && named(&app.service.library, "busy.step").name() == "busy.step");
}

/// A file without any rights stands for one that is only in the cloud, see is_online_only
#[cfg(unix)]
#[test]
fn a_file_that_is_only_in_onedrive_stays() {
    use std::os::unix::fs::PermissionsExt;
    let app = App::new(&["a.step"]);
    std::fs::set_permissions(app.cad().join("a.step"), std::fs::Permissions::from_mode(0o0)).unwrap();
    assert_eq!(app.delete("a.step").unwrap_err(), "delete_online");
    assert_eq!(app.asked.load(Ordering::SeqCst), 0);
}

#[test]
fn a_scan_stays_in_its_project() {
    let app = App::new(&[]);
    let scan = app.cad().join("Scan");
    write(&scan.join("Scan.revox"), json!({"meshes": [{"file": "meshs/m.ply"}]}).to_string());
    write(&scan.join("meshs/m.ply"), "ply");
    app.scan();
    assert_eq!(app.delete("Scan.revo").unwrap_err(), "delete_scan");
}

#[test]
fn assemblies_beside_a_part_are_named() {
    let app = App::new(&["a.sldprt", "whole.SLDASM", "far/other.sldasm", "b.step", "c.ipt", "all.iam"]);
    assert_eq!(app.delete("a.sldprt").unwrap()["assemblies"], json!(["whole.SLDASM"]));
    assert_eq!(app.delete("c.ipt").unwrap()["assemblies"], json!(["all.iam"]));
    assert_eq!(app.delete("b.step").unwrap()["assemblies"], json!([]));
}
