use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use super::{date, write};
use crate::library::{File, Status};
use crate::notes::Notes;
use crate::safety::Guard;
use crate::scan::nanoseconds;

fn open(root: &Path) -> Notes {
    Notes::open(root.join("notes.json"), Arc::new(Guard::new(&[]))).unwrap()
}

fn some(path: &str) -> File {
    File {
        id: 1, path: path.into(), size: 1, mtime_ns: 1, status: Status::Ready, error: None, facts: Default::default(),
        revision: 0, label: None,
    }
}

fn text(notes: &Notes, path: &str) -> Option<String> {
    notes.get(path).map(|n| n.text)
}

#[test]
fn a_note_is_kept_without_empty_fields() {
    let dir = tempfile::tempdir().unwrap();
    let notes = open(dir.path());
    let fields = [("Version ", " B2"), ("Purpose", " "), ("", "x")].map(|(n, v)| (n.to_string(), v.to_string()));
    notes.write(&some("/c/a.stl"), fields.to_vec(), " Spare\n").unwrap();
    let note = notes.get("/c/a.stl").unwrap();
    assert_eq!((note.fields, note.text), (vec![("Version".to_string(), "B2".to_string())], "Spare".to_string()));
    assert_eq!((notes.words("/c/a.stl"), notes.count()), ("Version B2 Spare".to_string(), 1));
    notes.write(&some("/c/b.stl"), vec![("alloy".into(), "x".into()), ("Version".into(), "1".into())], "").unwrap();
    assert_eq!(open(dir.path()).names(), ["Version", "alloy"]);
    notes.write(&some("/c/a.stl"), vec![], "").unwrap();
    assert!(notes.get("/c/a.stl").is_none());
    notes.set_turn(&some("/c/a.dxf"), 5).unwrap();
    assert_eq!((notes.turn("/c/a.dxf"), notes.count()), (Some(1), 1)); // a turn alone is no note
}

#[test]
fn backups_and_a_damaged_file() {
    let dir = tempfile::tempdir().unwrap();
    let (path, folder) = (dir.path().join("notes.json"), dir.path().join("notes-backup"));
    let (notes, a) = (open(dir.path()), some("/c/a.stl"));
    let put = |notes: &Notes, text: &str| notes.write(&a, vec![], text).unwrap();
    let daily = || {
        let all = std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.path());
        let mut all: Vec<_> = all.filter(|p| p.file_name().unwrap().to_str().unwrap().starts_with("notes-2")).collect();
        all.sort();
        all
    };
    put(&notes, "first");
    put(&notes, "second");
    assert!(std::fs::read_to_string(&daily()[0]).unwrap().contains("first"));
    std::fs::remove_file(&daily()[0]).unwrap();
    for day in 1..=31 {
        write(&folder.join(format!("notes-2020-01-{day:02}.json")), "{}");
    }
    write(&folder.join("notes-2020-mine.json"), "{}");
    put(&notes, "third");
    assert_eq!(daily().len(), 30 + 1);
    write(&path, "{ broken");
    assert_eq!(text(&open(dir.path()), &a.path).unwrap(), "third"); // nothing is lost
    let aside = std::fs::read_dir(dir.path()).unwrap().flatten()
        .filter(|e| e.file_name().to_str().unwrap().starts_with("notes-damaged-")).count();
    assert_eq!(aside, 1);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(text(&open(dir.path()), &a.path).unwrap(), "third");
    write(&path, r#"{"notes": []}"#);
    write(&folder.join("notes-latest.json"), "");
    assert_eq!(text(&open(dir.path()), &a.path).unwrap(), "second");
}

#[test]
fn notes_of_the_python_version_are_read_and_nothing_is_lost() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("notes.json"), r#"{"version": 1, "notes": {"/c/a.dxf": {"fields": [["Version", "1"]],
        "text": "", "size": 1, "mtime_ns": 1, "changed": "2026-12-29 10:00:00", "turn": 2, "stars": 5}}}"#);
    let notes = open(dir.path());
    assert_eq!(notes.turn("/c/a.dxf"), Some(2));
    notes.write(&some("/c/a.dxf"), vec![], "new").unwrap();
    assert!(std::fs::read_to_string(dir.path().join("notes.json")).unwrap().contains("\"stars\": 5"));
}

/// The files in a folder, as the index would have them
fn files(folder: &Path) -> Vec<Arc<File>> {
    let mut all: Vec<_> = std::fs::read_dir(folder).unwrap().flatten().map(|e| {
        let about = e.metadata().unwrap();
        let path = e.path().to_str().unwrap().to_string();
        Arc::new(File { size: about.len() as i64, mtime_ns: nanoseconds(about.modified().unwrap()), ..some(&path) })
    }).collect();
    all.sort_by(|a, b| a.path.cmp(&b.path));
    all
}

struct Folder {
    dir: tempfile::TempDir,
    notes: Notes,
    known: HashSet<String>,
}

impl Folder {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("cad")).unwrap();
        let notes = open(dir.path());
        Self { dir, notes, known: HashSet::new() }
    }

    fn path(&self, name: &str) -> String {
        self.dir.path().join("cad").join(name).to_str().unwrap().to_string()
    }

    fn file(&self, name: &str, data: &str, time: u64) {
        write(Path::new(&self.path(name)), data);
        date(Path::new(&self.path(name)), time);
    }

    fn rename(&self, from: &str, to: &str) {
        std::fs::rename(self.path(from), self.path(to)).unwrap();
    }

    fn scan(&mut self) -> Vec<Arc<File>> {
        let now = files(&self.dir.path().join("cad"));
        let paths: HashSet<_> = now.iter().map(|f| f.path.clone()).collect();
        self.notes.follow(&now, &[], &(&paths - &self.known)).unwrap();
        self.known = paths;
        now
    }

    fn write(&mut self, name: &str, text: &str) {
        let path = self.path(name);
        let file = self.scan().into_iter().find(|f| f.path == path).unwrap();
        self.notes.write(&file, vec![], text).unwrap();
    }

    fn text(&self, name: &str) -> Option<String> {
        text(&self.notes, &self.path(name))
    }
}

#[test]
fn a_note_follows_edits_and_returns() {
    let mut cad = Folder::new();
    cad.file("wheel.ply", "one", 100);
    cad.write("wheel.ply", "mine");
    cad.file("wheel.ply", "edited", 200);
    cad.scan();
    assert_eq!(cad.text("wheel.ply").unwrap(), "mine");
    cad.file("copy.ply", "edited", 200);
    cad.scan();
    assert_eq!(cad.text("copy.ply"), None); // a copy starts without notes
    std::fs::remove_file(cad.path("copy.ply")).unwrap();
    cad.rename("wheel.ply", "../away.ply");
    cad.scan();
    cad.rename("../away.ply", "back.ply");
    cad.scan();
    assert_eq!((cad.text("back.ply").as_deref(), cad.text("wheel.ply")), (Some("mine"), None));
}

#[test]
fn a_new_version_saved_beside_the_old_one() {
    let mut cad = Folder::new();
    cad.file("wheel.ply", "one", 100);
    cad.write("wheel.ply", "mine");
    cad.file("a copy.ply", "one", 100); // known before the edit, so it is only a copy
    cad.scan();
    cad.rename("wheel.ply", "wheel old.ply");
    cad.file("wheel.ply", "edited", 200);
    cad.scan();
    assert_eq!(["wheel.ply", "wheel old.ply", "a copy.ply"].map(|n| cad.text(n).is_some()), [true, true, false]);
}

#[test]
fn the_note_of_a_file_that_was_renamed_and_edited_can_be_taken() {
    let mut cad = Folder::new();
    cad.file("wheel.ply", "one", 100);
    cad.write("wheel.ply", "mine");
    let old = cad.path("wheel.ply");
    std::fs::remove_file(&old).unwrap();
    cad.file("wheel 2.ply", "edited", 200);
    let file = cad.scan().remove(0);
    let present = HashSet::from([file.path.as_str()]);
    assert_eq!(cad.notes.lost(&present)[0].0, old);
    assert!(cad.notes.lost(&HashSet::from([old.as_str()])).is_empty());
    assert!(cad.notes.take(&file, &old, &present).unwrap());
    assert_eq!(cad.text("wheel 2.ply").unwrap(), "mine");
    assert!(cad.notes.lost(&present).is_empty() && !cad.notes.take(&file, &old, &present).unwrap());
}
