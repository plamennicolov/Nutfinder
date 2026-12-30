//! Projects of Revo Metro and Revo Scan 6, made up here.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::{found_in, library, named, names, shown, write};
use crate::library::{Counts, Kind};
use crate::revo;
use crate::scan::scan;

/// Projects lie in "cad/IS200 brakes". The folder is removed at the end
struct Brakes(tempfile::TempDir);

impl Brakes {
    fn new() -> Self {
        let brakes = Self(tempfile::tempdir().unwrap());
        for (guid, mesh, fuse) in [("a-1", true, true), ("b-2", false, true), ("c-3", false, false), ("d-4", false, true)] {
            let folder = brakes.root().join("data").join(guid);
            write(&folder.join("raw_preview.ply"), "raw");
            write(&folder.join("mark.ply"), "marks");
            write(&folder.join("fuse.ply"), "fused points");
            write(&folder.join("fuse_mesh.ply"), "a mesh of triangles");
            brakes.scan(guid, json!({
                "scan_device": "MetroX", "point_pitch": 0.30000001192092896,
                "mesh_file": if mesh { "fuse_mesh.ply" } else { "" }, "fuse_file": if fuse { "fuse.ply" } else { "" },
            }));
        }
        brakes.project(json!([
            {"guid": "a-1", "name": "18Z caliper", "childs": [{"guid": "b-2", "name": "Disc v1.5"}]},
            {"guid": "c-3", "name": "Спирачка", "childs": []},
        ]));
        write(&brakes.root().join("export.ply"), "exported");
        brakes
    }

    fn cad(&self) -> PathBuf {
        self.0.path().join("cad")
    }

    fn root(&self) -> PathBuf {
        self.cad().join("IS200 brakes")
    }

    fn scan(&self, guid: &str, about: Value) {
        write(&self.root().join("data").join(guid).join("property.rvproj"), about.to_string());
    }

    fn project(&self, nodes: Value) {
        write(&self.root().join("Brakes.revo"), json!({"name": "Brakes", "nodes": nodes}).to_string());
    }
}

fn read(path: &Path) -> (String, Value) {
    let (model, facts) = revo::read(path).unwrap();
    (model.file_name().unwrap().to_str().unwrap().to_string(), Value::Object(facts))
}

#[test]
fn a_project_is_shown_as_its_scans() {
    let brakes = Brakes::new();
    let found = found_in(&brakes.cad());
    assert_eq!(names(&found), ["18Z caliper.revo", "Disc v1.5.revo", "export.ply", "Спирачка.revo"]);
    let folder = brakes.root().join("data/a-1");
    assert_eq!(Path::new(&found[0].path), folder.join("property.rvproj"));
    assert_eq!(found[0].size, 19); // of its model
    assert_eq!(found[1].size, 12);
    let (model, facts) = read(&folder.join("property.rvproj"));
    assert_eq!(model, "fuse_mesh.ply");
    assert_eq!(facts, json!({"file": "fuse_mesh.ply", "unit": "mm", "scanner": "MetroX", "spacing": 0.3, "names": ["Brakes", "MetroX"]}));
}

#[test]
fn a_project_that_cannot_be_read_keeps_its_scans() {
    let brakes = Brakes::new();
    let library = library(brakes.0.path());
    let found = found_in(&brakes.cad());
    library.sync(&found, &[], false).unwrap();
    write(&brakes.root().join("Brakes.revo"), "{\"nodes\": [");
    let result = scan(&[brakes.cad()]);
    assert_eq!(names(&result.files), ["export.ply"]);
    assert_eq!(library.sync(&result.files, &result.unreadable, false).unwrap().0, Counts::default());
}

#[cfg(unix)]
#[test]
fn files_only_in_the_cloud_are_not_opened() {
    use std::os::unix::fs::PermissionsExt;

    // On this system the tests mark such files by taking away all rights, see is_online_only
    let away = |path: &Path| std::fs::set_permissions(path, PermissionsExt::from_mode(0o000)).unwrap();
    let brakes = Brakes::new();
    let scan_file = brakes.root().join("data/a-1/property.rvproj");
    away(&brakes.root().join("data/a-1/fuse_mesh.ply"));
    assert!(found_in(&brakes.cad())[0].online_only);
    assert!(revo::read(&scan_file).unwrap_err().contains("cloud"));
    away(&brakes.root().join("Brakes.revo"));
    let result = scan(&[brakes.cad()]);
    assert_eq!(names(&result.files), ["export.ply"]);
    assert_eq!(result.unreadable, [brakes.root().join("data")]);
}

#[test]
fn a_project_cannot_lead_elsewhere() {
    let brakes = Brakes::new();
    let elsewhere = brakes.root().join("export.ply");
    for name in [json!("../a-1/fuse_mesh.ply"), json!("..\\a-1\\fuse_mesh.ply"), json!(elsewhere), json!("C:x.ply"), json!(7), Value::Null] {
        brakes.scan("b-2", json!({"mesh_file": name}));
        assert_eq!(read(&brakes.root().join("data/b-2/property.rvproj")).0, "raw_preview.ply");
    }
    brakes.project(json!([{"guid": "../data/a-1", "name": "x"}, {"guid": null, "name": "y"}, "z"]));
    assert_eq!(names(&found_in(&brakes.cad())), ["export.ply"]);
}

#[test]
fn a_new_name_changes_only_the_name() {
    let brakes = Brakes::new();
    let library = library(brakes.0.path());
    library.sync(&found_in(&brakes.cad()), &[], false).unwrap();
    let f = named(&library, "18Z caliper.revo");
    for kind in [Kind::Name, Kind::Picture] {
        library.add_vectors(kind, &[(f.clone(), vec![1.0])]).unwrap();
    }
    brakes.project(json!([{"guid": "a-1", "name": "Front/caliper"}, {"guid": "b-2", "name": " "}, {"guid": "c-3", "name": "Pad"}]));
    let (counts, _) = library.sync(&found_in(&brakes.cad()), &[], false).unwrap();
    assert_eq!(counts, Counts::default());
    assert_eq!(library.get(f.id).unwrap().name(), "Front-caliper.revo");
    named(&library, "Scan.revo");
    assert!(library.vector(Kind::Name, f.id).is_none() && library.vector(Kind::Picture, f.id).is_some());
}

fn guid(number: u32) -> String {
    format!("0a1b2c3d-0000-4000-8000-00000000000{number}")
}

/// Three scans of Revo Scan 6 and its list of markers
fn scan6() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Projects");
    let fused = |n: u32| json!({"file": format!("pointclouds/Fused {n} (0.20mm).ply"), "guid": format!("c{n}"), "fuse_param": {"point_pitch": 0.2}, "merge_depends": []});
    let merged = json!({"file": "pointclouds/pc_merge.ply", "guid": "m", "fuse_param": null, "merge_depends": [{}, {}, {}]});
    let add = |number, name: &str, meshes: Value, clouds: Value| {
        let folder = root.join(guid(number));
        write(&folder.join("raw_preview.ply"), "raw");
        write(&folder.join("cache/frame.ply"), "cached");
        for entry in [&meshes, &clouds].into_iter().flat_map(|l| l.as_array().unwrap()) {
            write(&folder.join(entry["file"].as_str().unwrap()), "finished");
        }
        write(&folder.join(format!("{name}.revox")), json!({"meshes": meshes, "point_clouds": clouds}).to_string());
    };
    add(1, "Pulleys", json!([]), json!([fused(1), fused(2)]));
    add(2, "Merge_12", json!([{"file": "meshs/Mesh 1.ply", "sourceId": "m"}]), json!([merged]));
    add(3, "Only scanned", json!([]), json!([]));
    write(&root.join("GlobalMarkerLibrary/GlobalMarkerLibrary.revox"), r#"{"meshes": [], "point_clouds": null}"#);
    (dir, root)
}

#[test]
fn revo_scan_6_shows_each_scan_once() {
    let (_dir, root) = scan6();
    write(&root.join(guid(1)).join("export.ply"), "exported");
    let found = found_in(&root);
    assert_eq!(names(&found), ["Merge_12.revo", "Only scanned.revo", "Pulleys.revo", "export.ply"]);
    assert_eq!(Path::new(found[0].label.as_ref().unwrap()), root.join("Merge_12.revo"));
    assert_eq!(found[0].size, 8);
    let folder = root.join(guid(2));
    assert_eq!(Path::new(&found[0].path), folder.join("Merge_12.revox"));
    let (_, facts) = read(Path::new(&found[0].path));
    assert_eq!(facts, json!({"file": Path::new("meshs").join("Mesh 1.ply"), "unit": "mm", "merged": 3}));
    let (model, facts) = read(Path::new(&found[2].path));
    assert_eq!((model.as_str(), &facts["spacing"]), ("Fused 2 (0.20mm).ply", &json!(0.2))); // the newest one
    let mut sources = Vec::new();
    revo::each_source(Path::new(&found[0].path), |p| {
        sources.push(p.to_path_buf());
        Ok::<_, std::io::Error>(())
    }).unwrap();
    assert_eq!(sources, [folder.join("Merge_12.revox"), folder.join("meshs/Mesh 1.ply")]);
}

#[test]
fn a_folder_with_a_name_of_its_own_keeps_it() {
    let (_dir, root) = scan6();
    std::fs::rename(root.join(guid(1)), root.join("Gearbox")).unwrap();
    let found = found_in(&root);
    let pulleys = found.iter().find(|f| shown(f) == "Pulleys.revo").unwrap();
    assert_eq!(Path::new(pulleys.label.as_ref().unwrap()), root.join("Gearbox/Pulleys.revo"));
}

#[test]
fn a_revo_scan_file_that_cannot_be_read_keeps_its_scan() {
    let (dir, root) = scan6();
    let library = library(dir.path());
    library.sync(&found_in(&root), &[], false).unwrap();
    write(&root.join(guid(1)).join("Pulleys.revox"), "{\"meshes\": [");
    let result = scan(&[root]);
    assert_eq!(result.files.len(), 2);
    assert_eq!(library.sync(&result.files, &result.unreadable, false).unwrap().0.removed, 0);
}

#[test]
fn a_revo_scan_file_cannot_lead_elsewhere() {
    let (_dir, root) = scan6();
    let path = root.join(guid(3)).join("Only scanned.revox");
    let outside = json!(root.join(guid(2)).join("meshs/Mesh 1.ply"));
    for name in [json!("../x.ply"), json!("meshs/../raw_preview.ply"), json!("meshs\\..\\raw_preview.ply"), outside, json!("cache/frame.ply"), json!(7)] {
        write(&path, json!({"meshes": [{"file": name}, 3]}).to_string());
        assert_eq!(read(&path).0, "raw_preview.ply");
    }
}
