//! Projects of Revo Metro and Revo Scan 6, the programs of the Revopoint scanners. Nothing here writes to a project.
//!
//! In Revo Metro a project is a folder with a .revo file, which lists the scans and their names, and a folder "data" with
//! one folder for each scan. The property.rvproj in there says which PLY file is the current model. That file stays in
//! place when the scan is worked on, so it stands for the scan in the gallery.
//!
//! In Revo Scan 6 every scan or merge is a folder of its own with a .revox file, which stands for the scan. It lists the
//! meshes and clouds of points that were made of it, in the folders "meshs" and "pointclouds".

use std::io;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::kinds::ending;
use crate::safety::is_online_only;

pub const PROJECT: &str = ".revo";
pub const SCAN6: &str = ".revox";
const DATA: &str = "data";
const PROPERTIES: &str = "property.rvproj";
const PICTURE: &str = "preview.png";
const RAW: &str = "raw_preview.ply";
const UNREADABLE: &str = "The project could not be read";
const EMPTY: &str = "The scan holds no points yet";

pub struct Entry {
    /// property.rvproj or the .revox file
    pub path: PathBuf,
    /// Where the scan would be if it were a file with its own name
    pub label: PathBuf,
    pub model: PathBuf,
}

/// Files that only exist in the cloud are not opened, unless their owner opens them
fn json_in(path: &Path, fetch: bool) -> io::Result<Value> {
    if !fetch && is_online_only(&std::fs::metadata(path)?) {
        return Err(io::Error::other("only in the cloud"));
    }
    let data = std::fs::read(path)?;
    let text = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data);
    match serde_json::from_slice(text) {
        Ok(Value::Object(found)) => Ok(Value::Object(found)),
        _ => Err(io::Error::new(io::ErrorKind::InvalidData, UNREADABLE)),
    }
}

/// A file directly in this folder, or None. A project must not lead to files elsewhere
fn inside(folder: &Path, name: &Value) -> Option<PathBuf> {
    let name = name.as_str().filter(|n| !n.is_empty() && !n.contains(['\\', '/', ':']) && *n != "." && *n != "..")?;
    Some(folder.join(name)).filter(|p| p.is_file())
}

fn ply(folder: &Path, name: &Value) -> Option<PathBuf> {
    inside(folder, name).filter(|p| ending(&p.to_string_lossy()) == "ply")
}

fn listed<'a>(about: &'a Value, kind: &str) -> impl DoubleEndedIterator<Item = &'a Value> {
    about[kind].as_array().into_iter().flatten().filter(|x| x.is_object())
}

fn is_scan6(path: &Path) -> bool {
    ending(&path.to_string_lossy()) == "revox"
}

/// The finished mesh if there is one, or else the finished points, or else the points as they were scanned. In Revo Scan 6
/// the newest of each. With it comes what the project says about it
fn model<'a>(path: &Path, about: &'a Value) -> Option<(PathBuf, &'a Value)> {
    let folder = path.parent()?;
    if !is_scan6(path) {
        let names = [&about["mesh_file"], &about["fuse_file"], &json!(RAW)];
        return names.into_iter().find_map(|name| ply(folder, name)).map(|found| (found, about));
    }
    for (kind, place) in [("meshes", "meshs"), ("point_clouds", "pointclouds")] {
        for entry in listed(about, kind).rev() {
            let file = entry["file"].as_str().unwrap_or_default().replace('\\', "/");
            let Some((within, name)) = file.split_once('/') else { continue };
            if !within.eq_ignore_ascii_case(place) {
                continue;
            }
            if let Some(found) = ply(&folder.join(within), &json!(name)) {
                return Some((found, entry));
            }
        }
    }
    inside(folder, &json!(RAW)).map(|found| (found, &Value::Null))
}

/// The name that Revo Scan 6 gives to a folder: 8, 4, 4, 4 and 12 digits
fn is_guid(name: &str) -> bool {
    let parts: Vec<_> = name.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12]) && parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The scan of a .revox file, or None if it holds none, like the program's list of markers
pub fn entry6(path: &Path) -> io::Result<Option<Entry>> {
    let about = json_in(path, false)?;
    let Some((model, _)) = model(path, &about) else { return Ok(None) };
    let mut folder = path.parent().unwrap_or(path);
    if folder.file_name().is_some_and(|n| is_guid(&n.to_string_lossy())) { // this name tells nobody anything
        folder = folder.parent().unwrap_or(folder);
    }
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    Ok(Some(Entry { path: path.to_path_buf(), label: folder.join(format!("{name}{PROJECT}")), model }))
}

/// The scans of a Revo Metro project
pub fn entries(project: &Path) -> io::Result<Vec<Entry>> {
    let root = project.parent().unwrap_or(project);
    let all = json_in(project, false)?;
    let (mut found, mut waiting) = (Vec::new(), vec![&all["nodes"]]);
    while let Some(nodes) = waiting.pop() {
        for node in nodes.as_array().into_iter().flatten().filter(|n| n.is_object()) {
            waiting.push(&node["childs"]);
            let Some(guid) = node["guid"].as_str() else { continue };
            if guid.is_empty() || !guid.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-') {
                continue;
            }
            let Some(path) = inside(&root.join(DATA).join(guid), &json!(PROPERTIES)) else { continue };
            let about = json_in(&path, false)?;
            if let Some((model, _)) = model(&path, &about) {
                let name = node["name"].as_str().unwrap_or_default();
                let name = name.replace(|c: char| c < ' ' || c == '/' || c == '\\', "-");
                let name = if name.trim().is_empty() { "Scan" } else { name.trim() };
                found.push(Entry { label: root.join(format!("{name}{PROJECT}")), path, model });
            }
        }
    }
    Ok(found)
}

/// What Revo Metro and Revo Scan 6 keep for themselves in a folder
pub fn is_own_folder(name: &str) -> bool {
    name.eq_ignore_ascii_case(DATA)
}

pub fn is_own_in_scan6(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(name.as_str(), "cache" | "meshs" | "pointclouds" | RAW)
        || name.strip_prefix("param").is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
}

/// The picture of a scan that the program saved, if it is on this PC
pub fn picture(path: &Path) -> Option<PathBuf> {
    let saved = path.with_file_name(PICTURE);
    std::fs::metadata(&saved).is_ok_and(|about| about.is_file() && !is_online_only(&about)).then_some(saved)
}

/// The model of a scan, and what is worth knowing about it. `Err` with a text for the owner if there is none
pub fn read(path: &Path) -> Result<(PathBuf, Map<String, Value>), String> {
    let about = json_in(path, false).map_err(|_| UNREADABLE.to_string())?;
    let (found, entry) = model(path, &about).ok_or(EMPTY)?;
    if std::fs::metadata(&found).is_ok_and(|about| is_online_only(&about)) {
        return Err("The scan is only in the cloud".into());
    }
    let folder = path.parent().unwrap_or(path);
    let file = found.strip_prefix(folder).unwrap_or(&found);
    let mut facts = Map::from_iter([("file".into(), json!(file)), ("unit".into(), json!("mm"))]);
    let spacing = |pitch: &Value| {
        let pitch = pitch.as_f64().filter(|p| *p > 0.0 && *p < 1000.0)?;
        format!("{pitch:.2e}").parse::<f64>().ok() // three digits
    };
    let merged = |of: &Value| of["merge_depends"].as_array().map(Vec::len).filter(|n| *n > 0);
    if is_scan6(path) {
        // A mesh names the cloud of points that it was made of
        let made_of = listed(&about, "point_clouds")
            .find(|c| c["guid"].as_str().is_some_and(|g| !g.is_empty()) && c["guid"] == entry["sourceId"])
            .unwrap_or(entry);
        facts.extend(spacing(&made_of["fuse_param"]["point_pitch"]).map(|s| ("spacing".into(), json!(s))));
        facts.extend(merged(made_of).map(|n| ("merged".into(), json!(n))));
        return Ok((found, facts));
    }
    let device = about["scan_device"].as_str().filter(|d| !d.is_empty()).map(|d| d.chars().take(60).collect::<String>());
    facts.extend(device.iter().map(|d| ("scanner".into(), json!(d))));
    facts.extend(spacing(&about["point_pitch"]).map(|s| ("spacing".into(), json!(s))));
    facts.extend(merged(&about).map(|n| ("merged".into(), json!(n))));
    let project = folder.parent().and_then(Path::parent).and_then(project_name);
    facts.insert("names".into(), project.into_iter().chain(device).collect());
    Ok((found, facts))
}

/// The files that must be on this PC to show `path`: the file itself, and for a scan also its model. `act` is called with
/// each. The model is looked up only after the first call, because that reads the first file
pub fn each_source<E: From<io::Error>>(path: &Path, mut act: impl FnMut(&Path) -> Result<(), E>) -> Result<(), E> {
    act(path)?;
    if crate::kinds::is_scan(&ending(&path.to_string_lossy())) {
        // If it cannot be read, showing the file says what is wrong
        let about = json_in(path, true);
        if let Some((model, _)) = about.as_ref().ok().and_then(|about| model(path, about)) {
            act(&model)?;
        }
    }
    Ok(())
}

/// What the owner called the project, for the search, unless it is the name that Revo Metro gives by itself
fn project_name(root: &Path) -> Option<String> {
    let mut names: Vec<_> = std::fs::read_dir(root).ok()?.flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.to_lowercase().ends_with(PROJECT))
        .map(|n| n[..n.len() - PROJECT.len()].to_string())
        .filter(|n| !n.to_lowercase().strip_prefix("project").is_some_and(|rest| rest.bytes().all(|b| b.is_ascii_digit())))
        .collect();
    names.sort();
    names.into_iter().next()
}
