//! Finds CAD files. Only the lists of files in the folders are read here, never the files, except for the lists of scans
//! in projects of Revo Metro and Revo Scan.

use std::collections::HashSet;
use std::fs::Metadata;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::kinds::{ending, is_known, is_scan};
use crate::revo;
use crate::safety::is_online_only;

const SKIPPED: [&str; 9] = ["$recycle.bin", "system volume information", "@eadir", "#recycle", "__macosx",
    ".spotlight-v100", ".fseventsd", ".git", "node_modules"];

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub path: String,
    pub size: i64,
    pub mtime_ns: i64,
    pub online_only: bool,
    /// For something inside a project: where it would be if it were a file of its own
    pub label: Option<String>,
}

#[derive(Default)]
pub struct Scan {
    pub files: Vec<Found>,
    /// Folders of the settings that cannot be reached now
    pub offline: Vec<PathBuf>,
    /// What could not be read. The files known from there must not be mistaken for deleted ones
    pub unreadable: Vec<PathBuf>,
}

/// Nanoseconds since 1970, also for the years before
pub fn nanoseconds(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => after.as_nanos() as i64,
        Err(before) => -(before.duration().as_nanos() as i64),
    }
}

/// Whether a path is inside a folder, both written the same way. Capital letters mean nothing on Windows
pub fn is_under(path: &str, folder: &str) -> bool {
    let same = |s: &str| if cfg!(windows) { s.replace('/', "\\").to_lowercase() } else { s.to_string() };
    let (path, folder) = (same(path), same(folder));
    path.strip_prefix(folder.trim_end_matches(std::path::MAIN_SEPARATOR))
        .is_some_and(|rest| rest.starts_with(std::path::MAIN_SEPARATOR))
}

pub fn scan(folders: &[PathBuf]) -> Scan {
    let mut all = Scan::default();
    let mut seen = HashSet::new();
    for folder in folders {
        let before = all.files.len();
        // A drive that was unplugged meanwhile looks as if all its folders had been deleted, so look at the end again
        let result = walk(folder, &mut all).and_then(|()| std::fs::metadata(folder));
        let found = all.files.split_off(before);
        all.files.extend(found.into_iter().filter(|f| seen.insert(f.path.clone()))); // folders may be inside each other
        if let Err(e) = result {
            log::warn!("cannot reach {}: {e}", folder.display());
            all.offline.push(folder.clone());
        }
    }
    all
}

/// The error is about `root` itself. What cannot be read below it is noted
fn walk(root: &Path, all: &mut Scan) -> io::Result<()> {
    let mut linked: HashSet<PathBuf> = root.canonicalize().into_iter().collect();
    let mut waiting = vec![root.to_path_buf()];
    while let Some(folder) = waiting.pop() {
        let entries: Vec<_> = match std::fs::read_dir(&folder).and_then(Iterator::collect) {
            Ok(entries) => entries,
            Err(e) if folder == root => return Err(e),
            Err(e) => {
                unreadable(all, &folder, &e);
                continue;
            }
        };
        let named: Vec<(String, _)> = entries.iter().map(|e| (e.file_name().to_string_lossy().to_lowercase(), e)).collect();
        let with = |end: &str| named.iter().filter(|(n, _)| n.ends_with(end)).map(|(_, e)| e.path()).collect::<Vec<_>>();
        let projects = if named.iter().any(|(n, _)| revo::is_own_folder(n)) { with(revo::PROJECT) } else { Vec::new() };
        for project in &projects {
            match revo::entries(project).and_then(|scans| scans.iter().map(described).collect::<io::Result<Vec<_>>>()) {
                Ok(scans) => all.files.extend(scans),
                Err(e) => { // perhaps it is being saved right now
                    log::warn!("cannot read {}: {e}", project.display());
                    all.unreadable.push(folder.join("data"));
                }
            }
        }
        let scans6 = with(revo::SCAN6);
        for path in &scans6 {
            match revo::entry6(path).and_then(|scan| scan.as_ref().map(described).transpose()) {
                Ok(scan) => all.files.extend(scan),
                Err(e) => unreadable(all, path, &e),
            }
        }
        for (name, entry) in &named {
            // What the program keeps for itself
            if !projects.is_empty() && revo::is_own_folder(name) || !scans6.is_empty() && revo::is_own_in_scan6(name) {
                continue;
            }
            let path = entry.path();
            match look(name, entry, &mut linked) {
                Ok(Look::Folder) => waiting.push(path),
                Ok(Look::File(about)) => all.files.extend(self::found(&path, &about, None)),
                Ok(Look::Nothing) => {}
                Err(e) => unreadable(all, &path, &e),
            }
        }
    }
    Ok(())
}

fn unreadable(all: &mut Scan, path: &Path, e: &io::Error) {
    log::warn!("cannot read {}: {e}", path.display());
    if e.kind() != ErrorKind::NotFound { // it has just been deleted
        all.unreadable.push(path.to_path_buf());
    }
}

enum Look {
    Folder,
    File(Metadata),
    Nothing,
}

fn look(name: &str, entry: &std::fs::DirEntry, linked: &mut HashSet<PathBuf>) -> io::Result<Look> {
    let kind = entry.file_type()?;
    let wanted = is_wanted(name);
    // Of a link, its target counts
    let about = if kind.is_symlink() {
        match std::fs::metadata(entry.path()) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Look::Nothing),
            about => Some(about?),
        }
    } else {
        None
    };
    if about.as_ref().map_or(kind.is_dir(), Metadata::is_dir) {
        if SKIPPED.contains(&name) || name.starts_with(".trash") || about.is_some() && leads_back(entry, linked)? {
            return Ok(Look::Nothing);
        }
        return Ok(Look::Folder);
    }
    if !wanted || !about.as_ref().map_or(kind.is_file(), Metadata::is_file) {
        return Ok(Look::Nothing);
    }
    Ok(Look::File(match about {
        Some(about) => about,
        None => entry.metadata()?,
    }))
}

/// Whether a link leads to a place that is searched anyway. It could even lead in circles
fn leads_back(entry: &std::fs::DirEntry, linked: &mut HashSet<PathBuf>) -> io::Result<bool> {
    let target = entry.path().canonicalize()?;
    if linked.iter().any(|l| target.starts_with(l)) {
        return Ok(true);
    }
    linked.insert(target);
    Ok(false)
}

fn is_wanted(name: &str) -> bool {
    let end = ending(name);
    // Files that CAD programs lock a file with, and files that a Mac puts beside others
    !name.starts_with("~$") && !name.starts_with("._") && is_known(&end) && !is_scan(&end)
}

/// What the gallery keeps about a file
pub fn found(path: &Path, about: &Metadata, label: Option<&Path>) -> Option<Found> {
    let text = |p: &Path| p.to_str().map(str::to_string);
    Some(Found {
        path: text(path).or_else(|| {
            log::warn!("the name of {} cannot be used", path.display());
            None
        })?,
        size: about.len() as i64,
        mtime_ns: about.modified().map(nanoseconds).unwrap_or(0),
        online_only: is_online_only(about),
        label: label.and_then(text),
    })
}

/// The size and time are those of the model, so that a scan is prepared again only when its model changes, and not each
/// time the project is saved
fn described(scan: &revo::Entry) -> io::Result<Found> {
    found(&scan.path, &std::fs::metadata(&scan.model)?, Some(&scan.label))
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "a name that cannot be used"))
}
