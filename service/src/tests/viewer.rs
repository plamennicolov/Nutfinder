//! Files in windows of their own: what works without the reader. The rest is in whole.rs

use std::path::Path;

use serde_json::{json, Value};

use super::write;
use crate::{Request, Viewer};

pub fn ask(viewer: &Viewer, method: &str, path: &str, body: &Value) -> (u16, Value) {
    let answer = viewer.answer(&Request { method, path, body: body.to_string().as_bytes() });
    (answer.status, serde_json::from_slice(&answer.body).unwrap_or_default())
}

fn everything_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn a_file_has_one_window_and_keeps_its_folder_clean() {
    let (files, own) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let path = files.path().join("Part 1.stl");
    write(&path, "solid nothing");
    write(&own.path().join("viewer/reader-1/left behind"), "by a crash");
    let viewer = Viewer::new(own.path(), own.path().join("config.json"), own.path().join("viewer"));
    assert!(!own.path().join("viewer").exists());

    let (id, was_open) = viewer.open(&path);
    assert!(!was_open);
    assert_eq!(viewer.open(&path), (id, true));
    let (status, about) = ask(&viewer, "GET", &format!("/api/files/{id}"), &json!(null));
    assert_eq!((status, &about["name"], &about["status"], &about["notes"]), (200, &json!("Part 1.stl"), &json!("pending"), &json!(null)));
    assert_eq!(ask(&viewer, "GET", &format!("/thumb/{id}"), &json!(null)).0, 404);
    assert_eq!(everything_in(files.path()), ["Part 1.stl"]);

    viewer.close(id);
    assert_eq!(ask(&viewer, "GET", &format!("/api/files/{id}"), &json!(null)).0, 404);
    assert!(!viewer.open(&path).1);
}

#[test]
fn says_why_a_file_is_not_shown() {
    let (files, own) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(&files.path().join("letter.txt"), "text");
    let viewer = Viewer::new(own.path(), own.path().join("config.json"), own.path().join("viewer"));
    for (name, reason) in [("letter.txt", "Nutfinder does not know this kind of file"), ("gone.step", "The file is no longer there")] {
        let (id, _) = viewer.open(&files.path().join(name));
        let (status, about) = ask(&viewer, "POST", &format!("/api/files/{id}/prepare"), &json!(null));
        assert_eq!((status, &about["name"], &about["status"], &about["error"]), (200, &json!(name), &json!("failed"), &json!(reason)));
    }
}

#[test]
fn has_nothing_of_the_gallery() {
    let own = tempfile::tempdir().unwrap();
    let viewer = Viewer::new(own.path(), own.path().join("config.json"), own.path().join("viewer"));
    for path in ["/api/status", "/api/files", "/api/library", "/api/settings", "/api/files/1/notes", "/api/files/x"] {
        assert_eq!(ask(&viewer, "GET", path, &json!(null)).0, 404, "{path}");
    }
}

#[test]
fn knows_the_programs_chosen_in_the_gallery() {
    let own = tempfile::tempdir().unwrap();
    let config = own.path().join("config.json");
    let viewer = Viewer::new(own.path(), config.clone(), own.path().join("viewer"));
    let chosen = || ask(&viewer, "GET", "/api/programs", &json!(null)).1["kinds"][0]["chosen"].clone();
    assert_eq!(chosen(), json!(null));
    let program = json!({"name": "CAD", "path": own.path().join("gone.exe")});
    let text = json!({"programs": {"step": program}}).to_string();
    write(&config, &text); // while the window is open
    assert_eq!(chosen(), program);
    write(&own.path().join("a.step"), "");
    let (id, _) = viewer.open(&own.path().join("a.step"));
    assert_eq!(ask(&viewer, "POST", &format!("/api/files/{id}/open?how=app"), &json!(null)), (409, json!({"detail": {"code": "program_missing"}})));
    assert_eq!(std::fs::read_to_string(&config).unwrap(), text);
}
