#[cfg(unix)]
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Map};

use super::{library, named, names, write};
use crate::copies::Form;
use crate::library::{Counts, File, Kind, Library, Status};
use crate::safety::Guard;
use crate::scan::{scan, Found};

fn found(path: &str, size: i64, mtime_ns: i64) -> Found {
    Found { path: path.into(), size, mtime_ns, online_only: false, label: None }
}

fn sync(library: &Library, files: &[Found]) -> Counts {
    library.sync(files, &[], false).unwrap().0
}

/// Give a file everything that a finished one has
fn finish(library: &Library, name: &str) -> Arc<File> {
    let f = named(library, name);
    std::fs::write(library.thumb(f.id), "webp").unwrap();
    let sizes = library.copies.store(f.id, Form::Plain, b"glb", std::time::SystemTime::now()).unwrap();
    library.measured(&f, sizes).unwrap();
    assert!(library.converted(&f, Map::from_iter([("parts".into(), json!(1))]), Status::Ready).unwrap());
    let f = library.get(f.id).unwrap();
    for kind in [Kind::Picture, Kind::Name] {
        library.add_vectors(kind, &[(f.clone(), vec![1.0, 0.0])]).unwrap();
    }
    f
}

#[test]
fn new_changed_and_removed_files() {
    let dir = tempfile::tempdir().unwrap();
    let library = library(dir.path());
    assert_eq!(sync(&library, &[found("/c/a.stl", 1, 1), found("/c/b.stl", 1, 1)]).new, 2);
    let (a, b) = (finish(&library, "a.stl"), finish(&library, "b.stl"));
    let counts = sync(&library, &[found("/c/a.stl", 2, 1)]);
    assert_eq!(counts, Counts { changed: 1, removed: 1, ..Counts::default() });
    assert_eq!(library.get(a.id).unwrap().status, Status::Pending);
    assert!(library.get(b.id).is_none() && !library.thumb(a.id).exists() && !library.copies.has(b.id, Form::Plain));
    assert!(library.vector(Kind::Picture, a.id).is_none() && library.vector(Kind::Name, b.id).is_none());
    assert!(library.vector(Kind::Name, a.id).is_some()); // the name did not change
    assert!(library.sizes().is_empty());
}

#[test]
fn everything_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let first = library(dir.path());
    sync(&first, &[found("/c/a.stl", 1, -5)]);
    let f = finish(&first, "a.stl");
    let (before, sizes) = (first.get(f.id), first.sizes());
    drop(first);
    let again = library(dir.path());
    assert_eq!(again.get(f.id), before);
    assert_eq!(again.sizes(), sizes);
    assert_eq!(*again.vector(Kind::Picture, f.id).unwrap(), [1.0, 0.0]);
}

#[test]
fn a_moved_file_keeps_its_picture() {
    let dir = tempfile::tempdir().unwrap();
    let library = library(dir.path());
    sync(&library, &[found("/c/old.stl", 5, 7)]);
    let f = finish(&library, "old.stl");
    let (counts, followed) = library.sync(&[found("/c/sub/new.stl", 5, 7)], &[], false).unwrap();
    assert_eq!(counts, Counts { moved: 1, ..Counts::default() });
    assert_eq!(followed.moved, [("/c/old.stl".to_string(), "/c/sub/new.stl".to_string())]);
    let now = library.get(f.id).unwrap();
    assert!(now.name() == "new.stl" && now.status == Status::Ready && library.thumb(f.id).exists());
    assert!(library.vector(Kind::Picture, f.id).is_some() && library.vector(Kind::Name, f.id).is_none());
}

#[test]
fn moves_that_leave_doubt_are_not_guessed() {
    let dir = tempfile::tempdir().unwrap();
    let library = library(dir.path());
    sync(&library, &[found("/c/a.stl", 5, 7), found("/c/b.stl", 5, 7)]);
    let counts = sync(&library, &[found("/d/a.stl", 5, 7), found("/d/b.stl", 5, 7)]);
    assert_eq!(counts, Counts { new: 2, removed: 2, ..Counts::default() });
}

#[test]
fn files_on_a_drive_that_is_away_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let library = library(dir.path());
    let away = dir.path().join("away");
    sync(&library, &[found(away.join("a.stl").to_str().unwrap(), 1, 1)]);
    let result = scan(std::slice::from_ref(&away));
    assert!(result.files.is_empty() && result.offline == [away]);
    library.sync(&result.files, &result.offline, false).unwrap();
    assert_eq!(library.files().len(), 1);
}

#[test]
fn a_result_for_an_older_version_of_the_file_is_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let library = library(dir.path());
    sync(&library, &[found("/c/a.stl", 1, 1)]);
    let old = named(&library, "a.stl");
    sync(&library, &[found("/c/a.stl", 9, 1)]);
    assert!(!library.converted(&old, Map::new(), Status::Ready).unwrap() && !library.failed(&old, "x").unwrap());
    assert_eq!(library.get(old.id).unwrap().status, Status::Pending);
}

#[test]
fn failed_files_are_tried_again_only_when_asked() {
    let dir = tempfile::tempdir().unwrap();
    let library = library(dir.path());
    let files = [found("/c/a.stl", 1, 1)];
    sync(&library, &files);
    let f = named(&library, "a.stl");
    library.failed(&f, "bad").unwrap();
    sync(&library, &files);
    assert_eq!(library.get(f.id).unwrap().error.as_deref(), Some("bad"));
    let change = library.change();
    library.sync(&files, &[], true).unwrap();
    let now = library.get(f.id).unwrap();
    assert!(now.status == Status::Pending && now.error.is_none());
    assert!(library.change() > change); // the window has to know
}

#[test]
fn files_only_in_the_cloud_wait() {
    let dir = tempfile::tempdir().unwrap();
    let library = library(dir.path());
    let here = found("/c/a.stl", 1, 1);
    let online = Found { online_only: true, ..here.clone() };
    sync(&library, std::slice::from_ref(&online));
    let f = named(&library, "a.stl");
    assert_eq!(f.status, Status::Online);
    sync(&library, &[here]);
    assert_eq!(library.get(f.id).unwrap().status, Status::Pending);
    finish(&library, "a.stl");
    sync(&library, &[online]); // one that is known keeps its picture
    assert!(library.get(f.id).unwrap().status == Status::Ready && library.thumb(f.id).exists());
}

#[test]
fn each_model_has_its_own_vectors() {
    let dir = tempfile::tempdir().unwrap();
    let library = library(dir.path());
    sync(&library, &[found("/c/a.stl", 1, 1)]);
    let f = finish(&library, "a.stl");
    library.add_vectors(Kind::Shape, &[(f.clone(), vec![0.5])]).unwrap();
    library.use_model(Some("two")).unwrap();
    assert!(library.vector(Kind::Picture, f.id).is_none());
    assert_eq!(*library.vector(Kind::Shape, f.id).unwrap(), [0.5]); // belongs to no model
    library.add_vectors(Kind::Name, &[(f.clone(), vec![1.0])]).unwrap();
    library.use_model(Some("test")).unwrap();
    assert!(library.vector(Kind::Picture, f.id).is_some());
    library.renamed(&[f.id]).unwrap(); // what changes in a file counts for all models
    library.use_model(Some("two")).unwrap();
    assert!(library.vector(Kind::Name, f.id).is_none());
    library.forget_model("test").unwrap();
    library.use_model(Some("test")).unwrap();
    assert!(library.vector(Kind::Picture, f.id).is_none() && library.vector(Kind::Shape, f.id).is_some());
    library.use_model(None).unwrap();
    library.add_vectors(Kind::Name, &[(f.clone(), vec![1.0])]).unwrap(); // the model was switched off meanwhile
    assert!(library.vector(Kind::Name, f.id).is_none());
    assert!(library.add_vectors(Kind::Shape, &[(f, vec![f32::NAN])]).is_err());
}

#[test]
fn an_index_from_a_newer_version_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    drop(library(dir.path()));
    let con = rusqlite::Connection::open(dir.path().join("index/index.db")).unwrap();
    con.execute_batch("PRAGMA user_version=99").unwrap();
    let error = Library::open(&dir.path().join("index"), Arc::new(Guard::new(&[]))).err().unwrap();
    assert!(error.to_string().contains("newer version"));
}

#[test]
fn an_index_from_the_first_version_is_brought_up_to_date() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("index")).unwrap();
    let con = rusqlite::Connection::open(dir.path().join("index/index.db")).unwrap();
    con.execute_batch(&format!("{} PRAGMA user_version=1;
        INSERT INTO meta VALUES ('model', 'test'), ('render', '{}');
        INSERT INTO files VALUES (7, '/c/a.stl', 1, 2, 'ready', NULL, '{{\"parts\": 1}}', 3);
        INSERT INTO vectors VALUES (7, 'view0', x'003c0000');", crate::library::VERSIONS[0], crate::library::RENDER_VERSION)).unwrap();
    drop(con);
    let library = library(dir.path());
    let f = library.get(7).unwrap();
    assert_eq!((f.status, f.revision, f.number("parts")), (Status::Ready, 3, Some(1.0)));
    assert_eq!(*library.vector(Kind::Picture, 7).unwrap(), [1.0, 0.0]);
}

#[test]
fn an_index_from_version_0_14_keeps_everything_and_has_no_outlines_yet() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("index")).unwrap();
    let con = rusqlite::Connection::open(dir.path().join("index/index.db")).unwrap();
    con.execute_batch(&format!("PRAGMA foreign_keys=ON; {} PRAGMA user_version=4;
        INSERT INTO meta VALUES ('render', '11');
        INSERT INTO files VALUES (7, '/c/a.step', 1, 2, 'ready', NULL, '{{\"parts\": 1}}', 3, NULL);
        INSERT INTO copies VALUES (7, 100, 50);
        INSERT INTO vectors_by_model VALUES ('test', 7, 'view0', x'003c0000');", crate::library::VERSIONS[..4].concat())).unwrap();
    drop(con);
    let library = library(dir.path());
    let f = library.get(7).unwrap();
    assert_eq!((f.status, f.revision, f.number("parts")), (Status::Ready, 3, Some(1.0))); // it is not prepared again
    assert!(library.vector(Kind::Picture, 7).is_some() && library.sizes().contains_key(&7));
    assert!(library.with_outline().unwrap().is_empty() && library.outline(7).unwrap().is_empty());
    library.outlined(&f, &[1, -2, 32767]).unwrap();
    assert_eq!((library.outline(7).unwrap(), library.with_outline().unwrap().len()), (vec![1, -2, 32767], 1));
    library.sync(&[], &[], false).unwrap(); // the file is gone
    assert!(library.get(7).is_none() && library.with_outline().unwrap().is_empty());
}

#[test]
fn what_nobody_needs_is_removed_at_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let first = library(dir.path());
    sync(&first, &[found("/c/a.stl", 1, 1)]);
    let f = finish(&first, "a.stl");
    drop(first);
    let index = dir.path().join("index");
    let left = ["thumbs/99.webp", "thumbs/1.webp.88.tmp", "models/99.small", "models/opening.glb", "models/1.glb.gz.part",
        "work/exact-1/x.step", "work/loose"];
    left.iter().for_each(|name| write(&index.join(name), "x"));
    write(&index.join("models/mine.txt"), "x");
    let again = library(dir.path());
    assert!(left.iter().all(|name| !index.join(name).exists()) && index.join("models/mine.txt").exists());
    assert!(again.thumb(f.id).exists() && again.copies.has(f.id, Form::Plain));
}

#[test]
fn long_pdf_files_are_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let library = library(dir.path());
    sync(&library, &[found("/c/a.pdf", 1, 1), found("/c/b.stl", 1, 1)]);
    let f = named(&library, "a.pdf");
    library.converted(&f, Map::from_iter([("pages".into(), json!(12))]), Status::Ready).unwrap();
    std::fs::write(library.thumb(f.id), "webp").unwrap();
    let status = |most| {
        library.limit_pages(most).unwrap();
        library.get(f.id).unwrap().status
    };
    assert_eq!([status(Some(10)), status(Some(12)), status(Some(11)), status(None)],
        [Status::Long, Status::Ready, Status::Long, Status::Ready]);
    status(Some(1));
    std::fs::remove_file(library.thumb(f.id)).unwrap();
    assert_eq!(status(None), Status::Pending); // its pages were only counted
}

#[test]
fn only_cad_files_are_found() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["a.STEP", "b.stp", "c.3mf", "~$d.stl", "._e.stl", "f.txt", "$RECYCLE.BIN/g.stl", ".Trash-1/i.stl",
        "sub/h.obj", "loose.revox.txt", "x.rvproj"] {
        write(&dir.path().join(name), "x");
    }
    let mut result = scan(&[dir.path().to_path_buf(), dir.path().join("sub")]);
    result.files.sort_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(names(&result.files), ["a.STEP", "b.stp", "c.3mf", "h.obj"]);
    assert!(result.offline.is_empty() && result.unreadable.is_empty());
}

#[cfg(unix)]
#[test]
fn folder_links_may_lead_in_circles() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let (root, other) = (dir.path().join("cad"), dir.path().join("other"));
    write(&root.join("parts/a.stl"), "x");
    write(&other.join("b.stl"), "x");
    symlink(&root, root.join("parts/up")).unwrap();
    symlink(&other, root.join("out")).unwrap();
    symlink(&root, other.join("back")).unwrap();
    symlink(&other, other.join("self")).unwrap();
    symlink("/nowhere", root.join("broken.stl")).unwrap();
    symlink(other.join("b.stl"), root.join("linked.stl")).unwrap();
    let paths: Vec<_> = super::found_in(&root).into_iter().map(|f| PathBuf::from(f.path)).collect();
    assert_eq!(paths, [root.join("parts/a.stl"), root.join("out/b.stl"), root.join("linked.stl")]);
}
