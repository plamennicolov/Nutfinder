//! SolidWorks and Inventor files, read by the program cadmpeg next to the app.
//!
//! cadmpeg (https://github.com/cadmpeg/cadmpeg, Apache License 2.0) writes the exact shapes as a STEP file. It only ever
//! gets a copy in the reader's own work folder, never the file itself.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use serde_json::Value;

use crate::exact::{Document, Loaded, Matrix};
use crate::freecad::together;

/// Files looked at when searching the parts of an assembly
const MOST_FILES: usize = 50_000;
/// Levels of assemblies in assemblies
const DEEPEST: usize = 20;
const AT_ONCE: usize = 3;
/// Folders above an assembly in which its parts are looked for by the end of their stored path
const ABOVE: usize = 5;

pub struct Cadmpeg<'a> {
    pub program: Option<&'a Path>,
    pub folder: &'a Path,
}

impl Cadmpeg<'_> {
    /// The file that cadmpeg writes, and what it says about its own work, if it does. `number` keeps copies apart that are
    /// read at the same time
    fn run(&self, data: &[u8], ext: &str, command: &str, number: usize) -> Result<(Vec<u8>, Vec<u8>), String> {
        let program = self.program.ok_or("The program that reads this format is missing")?;
        let failed = |e: std::io::Error| e.to_string();
        let folder = self.folder.join(format!("cad-{number}"));
        std::fs::create_dir_all(&folder).map_err(failed)?;
        let copy = folder.join(format!("model.{ext}"));
        // cadmpeg goes by the ending
        let out = folder.join(if command == "convert" { "model.step" } else { "model.cadir.json" });
        std::fs::write(&copy, data).map_err(failed)?;
        let mut run = Command::new(program);
        run.arg(command).arg(&copy).arg("-o").arg(&out).current_dir(&folder)
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut run, 0x0800_0000); // no black console window
        let done = run.output();
        let written = std::fs::read(&out);
        let about = std::fs::read(folder.join("model.cadir.fidelity.json")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&folder);
        match (done, written) {
            (Ok(done), Ok(written)) if done.status.success() => Ok((written, about)),
            (done, _) => {
                let said = done.map(|d| String::from_utf8_lossy(&d.stderr).into_owned()).unwrap_or_else(|e| e.to_string());
                eprintln!("cadmpeg: {said}");
                Err("The shape in this file could not be read".into())
            }
        }
    }

    pub fn step(&self, data: &[u8], ext: &str, number: usize) -> Result<Vec<u8>, String> {
        self.run(data, ext, "convert", number).map(|(step, _)| step)
    }

    /// `source`: the path of the file. Only for assemblies, to find their parts
    pub fn read(&self, data: &[u8], ext: &str, source: &Path, mut document: Document) -> Result<Loaded, String> {
        if !is_assembly(ext) {
            document.step(&self.step(data, ext, 0)?)?;
            return Ok(Loaded::new(document));
        }
        let mut parts = Parts { files: source.parent().map(near).unwrap_or_default(), missing: 0, unread: 0, cuts: false };
        let mut placed = Vec::new();
        let above = vec![source.to_path_buf()];
        parts.collect(self, data, ext, None, &above, &mut placed)?;
        if placed.is_empty() {
            return Err(if parts.unread > 0 {
                "The parts of this assembly could not be read"
            } else if parts.missing > 0 {
                "The parts of this assembly are not in the same folder"
            } else {
                "There is no shape in this assembly"
            }.into());
        }
        let mut files: Vec<&PathBuf> = Vec::new();
        for (path, _) in &placed {
            if !files.contains(&path) {
                files.push(path);
            }
        }
        let mut found = HashMap::new();
        let mut names = Vec::new();
        for (path, step) in files.iter().zip(self.all(&files)) {
            if let Some(part) = step.and_then(|s| document.part(&s).ok()) {
                found.insert(*path, part);
                names.extend(path.file_stem().map(|n| n.to_string_lossy().into_owned()));
            }
        }
        if found.is_empty() {
            return Err("The parts of this assembly could not be read".into());
        }
        for (path, place) in &placed {
            match found.get(path) {
                Some(part) => document.component(*part, place)?,
                None => parts.missing += 1,
            }
        }
        Ok(Loaded { names, links: parts.missing + parts.unread, cuts: parts.cuts, ..Loaded::new(document) })
    }

    /// Several files as STEP files, in their order
    fn all(&self, files: &[&PathBuf]) -> Vec<Option<Vec<u8>>> {
        let next = AtomicUsize::new(0);
        let results = Mutex::new(vec![None; files.len()]);
        std::thread::scope(|scope| {
            for _ in 0..AT_ONCE.min(files.len()) {
                scope.spawn(|| loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = files.get(i) else { break };
                    let step = present(path).ok().and_then(|data| self.step(&data, &extension(path), i).ok());
                    results.lock().unwrap()[i] = step;
                });
            }
        });
        results.into_inner().unwrap()
    }
}

fn is_assembly(ext: &str) -> bool {
    matches!(ext, "sldasm" | "iam")
}

/// A stored path can have other capitals than the file. By their steps, because Windows knows two kinds of slashes
fn is_same(a: &Path, b: &Path) -> bool {
    let steps = |path: &Path| path.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect::<Vec<_>>();
    steps(a) == steps(b)
}

pub fn extension(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase()
}

/// The parts of an assembly and where they stand
struct Parts {
    /// Next to the assembly and in the folders below it
    files: HashMap<String, PathBuf>,
    /// Their files were not found, or cannot be read
    missing: usize,
    /// Parts that the assembly has, but cadmpeg could not say which or where
    unread: usize,
    /// Holes, cuts or welds were made in the assembly itself. The files of the parts do not have them
    cuts: bool,
}

impl Parts {
    /// The file with this stored path, which is that of the computer the assembly was made on. Folders are often copied
    /// whole, so first the end of the path counts, the longest one that is found from here. Then only the name
    fn find(&self, stored: &str, assembly: &Path) -> Option<PathBuf> {
        let steps: Vec<&str> = stored.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
        let is_plain = |s: &&str| *s != "." && *s != ".." && !s.contains(':');
        let plain = steps.iter().rev().take_while(|s| is_plain(s)).count();
        for length in (2..=plain).rev() {
            let end: PathBuf = steps[steps.len() - length..].iter().collect();
            for folder in assembly.ancestors().skip(1).take(ABOVE + 1) {
                let path = folder.join(&end);
                if std::fs::metadata(&path).is_ok_and(|m| m.is_file() && !is_online_only(&m)) {
                    return Some(path);
                }
            }
        }
        self.files.get(&steps.last()?.to_lowercase()).cloned()
    }

    fn collect(&mut self, cadmpeg: &Cadmpeg, data: &[u8], ext: &str, place: Option<Matrix>, above: &[PathBuf],
               out: &mut Vec<(PathBuf, Matrix)>) -> Result<(), String> {
        let (text, about) = cadmpeg.run(data, ext, "dump", 0)?;
        let text: Value = serde_json::from_slice(&text).map_err(|e| e.to_string())?;
        if ext == "iam" {
            // It reads as much as it can, and says there what it left out
            let about: Value = serde_json::from_slice(&about).unwrap_or_default();
            let count = |name: &str| about["report"]["coverage"][name].as_u64().unwrap_or(0) as usize;
            self.unread += count("assembly_placements").saturating_sub(count("assembly_occurrences_transferred"));
            self.cuts |= count("assembly_feature_items") > 0
                || text["geometry"]["bodies"].as_array().is_some_and(|b| !b.is_empty());
        }
        let list = |name: &str| text["model"][name].as_array().map(Vec::as_slice).unwrap_or_default();
        let stored: HashMap<&str, &str> = list("product_definitions").iter()
            .filter_map(|p| Some((p["id"].as_str()?, p["storage"]["path"].as_str()?))).collect();
        for one in list("occurrences") {
            if one["suppressed"].as_bool() == Some(true) || one["visible"].as_bool() == Some(false) {
                continue;
            }
            let Some(name) = one["prototype"].as_str().and_then(|p| stored.get(p)).filter(|n| !n.is_empty()) else {
                continue;
            };
            let path = self.find(name, &above[above.len() - 1])
                .filter(|p| !above.iter().any(|a| is_same(a, p)) && above.len() <= DEEPEST + 1);
            let Some(path) = path else {
                self.missing += 1;
                continue;
            };
            let number = |i: usize| one["transform"][i / 4][i % 4].as_f64();
            let mut own = [0.0; 12];
            for (i, v) in own.iter_mut().enumerate() {
                *v = number(i).ok_or("The places of the parts in this assembly could not be read")?;
            }
            let here = together(place, own);
            if is_assembly(&extension(&path)) {
                let before = out.len();
                let inner = present(&path).and_then(|data| {
                    self.collect(cadmpeg, &data, &extension(&path), Some(here), &[above, &[path]].concat(), out)
                });
                if inner.is_err() {
                    out.truncate(before); // one damaged part must not hide the others
                    self.missing += 1;
                }
            } else {
                out.push((path, here));
            }
        }
        Ok(())
    }
}

/// The contents of a file, unless it is only in the cloud, because reading it would download it
fn present(path: &Path) -> Result<Vec<u8>, String> {
    let about = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if is_online_only(&about) {
        return Err("The file is only in OneDrive".into());
    }
    std::fs::read(path).map_err(|e| e.to_string())
}

/// All SolidWorks and Inventor files in a folder and those below it, by their name in lower case. The nearest one counts
fn near(folder: &Path) -> HashMap<String, PathBuf> {
    let (mut files, mut looked) = (HashMap::new(), 0);
    let mut folders = VecDeque::from([folder.to_path_buf()]);
    while let Some(folder) = folders.pop_front() {
        let Ok(entries) = std::fs::read_dir(folder) else { continue };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                folders.push_back(entry.path());
                continue;
            }
            looked += 1;
            if looked > MOST_FILES {
                return files;
            }
            let name = entry.file_name().to_string_lossy().to_lowercase();
            let part = [".sldprt", ".sldasm", ".ipt", ".iam"].iter().any(|e| name.ends_with(e)) && !name.starts_with("~$");
            if part && entry.metadata().is_ok_and(|m| !is_online_only(&m)) {
                files.entry(name).or_insert_with(|| entry.path());
            }
        }
    }
    files
}

#[cfg(windows)]
pub fn is_online_only(about: &std::fs::Metadata) -> bool {
    // OFFLINE, RECALL_ON_OPEN and RECALL_ON_DATA_ACCESS
    std::os::windows::fs::MetadataExt::file_attributes(about) & (0x1000 | 0x40000 | 0x400000) != 0
}

#[cfg(not(windows))]
pub fn is_online_only(_: &std::fs::Metadata) -> bool {
    false
}
