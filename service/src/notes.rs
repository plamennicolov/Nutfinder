//! What the owner writes about a file: own fields such as version and purpose, and free text.
//!
//! This is the only data of the app that cannot be made again from the CAD files. So it has its own file next to the
//! settings, outside the index, with a backup for each day it was changed. It is never written into a CAD file. How a
//! drawing was turned is kept here too, because it should follow the file in the same way. Notes of files that are gone
//! are kept, and found again when the file comes back.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::Local;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::error::Result;
use crate::kinds::ending;
use crate::library::File;
use crate::safety::Guard;

/// Days with changes
const BACKUPS: usize = 30;

pub type Fields = Vec<(String, String)>;

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub fields: Fields,
    pub text: String,
    size: i64,
    mtime_ns: i64,
    #[serde(default)]
    pub changed: String,
    /// Quarter turns of a drawing, counter-clockwise. Missing if its owner never chose
    #[serde(default, skip_serializing_if = "Option::is_none")]
    turn: Option<u8>,
    /// What a newer version of the app may have added
    #[serde(flatten)]
    more: Map<String, Value>,
}

impl Note {
    fn is_written(&self) -> bool {
        !self.fields.is_empty() || !self.text.is_empty()
    }
}

type All = IndexMap<String, Note>;
/// Files with the same type, size and time are the same file
type Same = (String, i64, i64);

fn same(path: &str, size: i64, mtime_ns: i64) -> Same {
    (ending(path), size, mtime_ns)
}

pub struct Notes {
    path: PathBuf,
    guard: Arc<Guard>,
    all: Mutex<All>,
}

fn read(path: &Path) -> Result<All> {
    let mut all: Value = serde_json::from_slice(&std::fs::read(path)?)?;
    Ok(serde_json::from_value(all["notes"].take())?)
}

fn is_gone(path: &str) -> bool {
    let path = Path::new(path);
    path.ancestors().last().is_some_and(Path::exists) && !path.exists()
}

impl Notes {
    pub fn open(path: PathBuf, guard: Arc<Guard>) -> Result<Self> {
        let notes = Self { path, guard, all: Mutex::default() };
        if notes.path.exists() {
            match read(&notes.path) {
                Ok(all) => *notes.all.lock().unwrap() = all,
                Err(e) => {
                    // Damaged. Put it aside, never overwrite it
                    let aside = notes.path.with_file_name(format!("notes-damaged-{}.json", Local::now().format("%Y%m%d-%H%M%S")));
                    std::fs::rename(notes.guard.writable(&notes.path)?, notes.guard.writable(&aside)?)?;
                    log::error!("the notes could not be read ({e}); the file is now {}", aside.display());
                    notes.restore()?;
                }
            }
        } else if notes.latest().exists() {
            log::error!("the notes are gone; using their second copy");
            notes.restore()?;
        }
        Ok(notes)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn backups(&self) -> PathBuf {
        self.path.with_file_name("notes-backup")
    }

    /// A second copy, the same as the file itself
    fn latest(&self) -> PathBuf {
        self.backups().join("notes-latest.json")
    }

    /// The backups for each day, the oldest first
    fn daily(&self) -> Vec<PathBuf> {
        let is_daily = |name: &str| {
            let day = name.strip_prefix("notes-").and_then(|n| n.strip_suffix(".json"));
            day.is_some_and(|d| d.len() == 10 && chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok())
        };
        let mut found: Vec<_> = std::fs::read_dir(self.backups()).into_iter().flatten().flatten()
            .filter(|e| e.file_name().to_str().is_some_and(is_daily)).map(|e| e.path()).collect();
        found.sort();
        found
    }

    /// Go on with the second copy, or else the newest backup that can be read
    fn restore(&self) -> Result<()> {
        for backup in std::iter::once(self.latest()).chain(self.daily().into_iter().rev()) {
            if let Ok(found) = read(&backup) {
                let mut all = self.all.lock().unwrap();
                *all = found;
                return self.save(&all);
            }
        }
        Ok(())
    }

    fn save(&self, all: &All) -> Result<()> {
        let folder = self.backups();
        std::fs::create_dir_all(self.guard.writable(&folder)?)?;
        let today = folder.join(format!("notes-{}.json", Local::now().format("%Y-%m-%d")));
        if self.path.exists() && !today.exists() { // how the notes were before the first change of the day
            self.guard.write(&today, &std::fs::read(&self.path)?)?;
            let old = self.daily();
            for path in &old[..old.len().saturating_sub(BACKUPS)] {
                self.guard.remove(path)?;
            }
        }
        let text = serde_json::to_string_pretty(&json!({"version": 1, "notes": all}))? + "\n";
        self.guard.write(&self.path, text.as_bytes())?;
        Ok(self.guard.write(&self.latest(), text.as_bytes())?)
    }

    /// The note of a file, if anything is written in it
    pub fn get(&self, path: &str) -> Option<Note> {
        self.all.lock().unwrap().get(path).filter(|n| n.is_written()).cloned()
    }

    pub fn count(&self) -> usize {
        self.all.lock().unwrap().values().filter(|n| n.is_written()).count()
    }

    /// Quarter turns of a drawing, 0 to 3, or None if its owner never chose
    pub fn turn(&self, path: &str) -> Option<u8> {
        self.all.lock().unwrap().get(path)?.turn
    }

    /// Everything in a note as one text, for the search
    pub fn words(&self, path: &str) -> String {
        self.all.lock().unwrap().get(path).filter(|n| n.is_written()).map_or(String::new(), |note| {
            let mut parts: Vec<_> = note.fields.iter().map(|(name, value)| format!("{name} {value}")).collect();
            parts.push(note.text.clone());
            parts.join(" ")
        })
    }

    /// Names of the fields in use, the most frequent first
    pub fn names(&self) -> Vec<String> {
        let mut count: IndexMap<String, usize> = IndexMap::new();
        for (name, _) in self.all.lock().unwrap().values().flat_map(|n| &n.fields) {
            *count.entry(name.clone()).or_default() += 1;
        }
        count.sort_by(|a, n, b, m| m.cmp(n).then_with(|| a.to_lowercase().cmp(&b.to_lowercase())));
        count.into_keys().collect()
    }

    pub fn write(&self, file: &File, fields: Fields, text: &str) -> Result<()> {
        let trimmed = fields.into_iter().map(|(name, value)| (name.trim().to_string(), value.trim().to_string()));
        let fields = trimmed.filter(|(name, value)| !name.is_empty() && !value.is_empty()).collect();
        self.change(file, |note| (note.fields, note.text) = (fields, text.trim().to_string()))
    }

    pub fn set_turn(&self, file: &File, turn: u8) -> Result<()> {
        self.change(file, |note| note.turn = Some(turn % 4))
    }

    fn change(&self, file: &File, act: impl FnOnce(&mut Note)) -> Result<()> {
        let mut all = self.all.lock().unwrap();
        let mut next = all.clone();
        let mut note = next.get(&file.path).cloned().unwrap_or_default();
        act(&mut note);
        (note.size, note.mtime_ns) = (file.size, file.mtime_ns);
        note.changed = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        if note.is_written() || note.turn.is_some() {
            next.insert(file.path.clone(), note);
        } else if next.shift_remove(&file.path).is_none() {
            return Ok(());
        }
        self.save(&next)?; // if that fails, nothing has changed
        *all = next;
        Ok(())
    }

    /// Notes whose file is gone, with its path. Files in a folder that was taken out or on a drive that is away do not
    /// count. `present`: paths of the files in the gallery
    pub fn lost(&self, present: &HashSet<&str>) -> Vec<(String, Note)> {
        let mut rest: Vec<_> = self.all.lock().unwrap().iter()
            .filter(|(path, note)| !present.contains(path.as_str()) && note.is_written())
            .map(|(path, note)| (path.clone(), note.clone())).collect();
        rest.retain(|(path, _)| is_gone(path)); // this looks at the disks, so without holding the lock
        rest
    }

    /// Give a file the note of one that is gone. False if that is not possible
    pub fn take(&self, file: &File, path: &str, present: &HashSet<&str>) -> Result<bool> {
        let mut all = self.all.lock().unwrap();
        let own = all.get(&file.path).cloned().unwrap_or_default();
        if own.is_written() || !all.contains_key(path) || present.contains(path) || !is_gone(path) {
            return Ok(false);
        }
        let mut next = all.clone();
        let mut note = next.shift_remove(path).unwrap_or_default();
        note.turn = own.turn.or(note.turn);
        (note.size, note.mtime_ns) = (file.size, file.mtime_ns);
        next.insert(file.path.clone(), note);
        self.save(&next)?;
        *all = next;
        Ok(true)
    }

    /// After a scan: `moved` are pairs of an old and a new path. An edited file keeps its note by its path. A file that
    /// comes back under another name is known by its type, size and time, if that leaves no doubt.
    ///
    /// `added` are the paths seen for the first time. If a.step became "a old.step" and a new a.step was saved, both have
    /// the note: the old version is known by its size and time
    pub fn follow(&self, files: &[Arc<File>], moved: &[(String, String)], added: &HashSet<String>) -> Result<()> {
        let mut all = self.all.lock().unwrap();
        let mut next = all.clone();
        for (old, new) in moved {
            if !next.contains_key(new) {
                if let Some(note) = next.shift_remove(old) {
                    next.insert(new.clone(), note);
                }
            }
        }
        let now: HashMap<&str, &File> = files.iter().map(|f| (f.path.as_str(), f.as_ref())).collect();
        let mut fresh: HashMap<Same, Vec<&str>> = HashMap::new();
        for f in files.iter().filter(|f| added.contains(&f.path) && !next.contains_key(&f.path)) {
            fresh.entry(same(&f.path, f.size, f.mtime_ns)).or_default().push(&f.path);
        }
        let mut copied = Vec::new();
        for (path, note) in &mut next {
            let Some(file) = now.get(path.as_str()) else { continue };
            let before = same(path, note.size, note.mtime_ns);
            if before != same(path, file.size, file.mtime_ns) {
                if let Some([only]) = fresh.get(&before).map(Vec::as_slice) {
                    copied.push((only.to_string(), note.clone()));
                }
                (note.size, note.mtime_ns) = (file.size, file.mtime_ns);
            }
        }
        next.extend(copied);
        let mut lost: HashMap<Same, Vec<String>> = HashMap::new();
        for (path, note) in next.iter().filter(|(path, _)| !now.contains_key(path.as_str())) {
            lost.entry(same(path, note.size, note.mtime_ns)).or_default().push(path.clone());
        }
        if !lost.is_empty() {
            let mut free: HashMap<Same, Vec<&str>> = HashMap::new();
            for f in files {
                free.entry(same(&f.path, f.size, f.mtime_ns)).or_default().push(&f.path);
            }
            for (key, paths) in lost {
                let ([old], Some([new])) = (paths.as_slice(), free.get(&key).map(Vec::as_slice)) else { continue };
                // The original may still be there, in a folder that was taken out or on a drive that is away
                if !next.contains_key(*new) && is_gone(old) {
                    if let Some(note) = next.shift_remove(old) {
                        next.insert(new.to_string(), note);
                    }
                }
            }
        }
        if next != *all {
            self.save(&next)?;
            *all = next;
        }
        Ok(())
    }
}
