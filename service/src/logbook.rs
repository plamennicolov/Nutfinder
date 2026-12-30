//! What happened, in a file in the index folder. It stays on this computer.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use log::{LevelFilter, Log, Metadata, Record};

use crate::error::Result;
use crate::safety::Guard;

const NAME: &str = "nutfinder.log";
/// Bytes after which a new file begins. The one before it is kept
const MOST: u64 = 1 << 20;

struct Logbook {
    path: PathBuf,
    file: Mutex<Option<File>>,
}

fn open(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

impl Logbook {
    fn add(&self, line: &str) {
        let Ok(mut file) = self.file.lock() else { return };
        if file.as_ref().and_then(|f| f.metadata().ok()).is_some_and(|about| about.len() > MOST) {
            *file = None; // Windows renames no file that is open
            let _ = std::fs::rename(&self.path, self.path.with_extension("old.log"));
        }
        if file.is_none() {
            *file = open(&self.path).ok();
        }
        if let Some(file) = file.as_mut() {
            let _ = file.write_all(line.as_bytes());
        }
    }
}

impl Log for Logbook {
    /// The libraries report only problems
    fn enabled(&self, about: &Metadata) -> bool {
        about.level() <= if about.target().starts_with("nutfinder") { log::Level::Info } else { log::Level::Warn }
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            let time = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
            self.add(&format!("{time} {:<5} {}\n", record.level(), record.args()));
        }
    }

    fn flush(&self) {}
}

/// Write everything down from now on. Only the first call counts
pub fn start(folder: &Path, guard: &Guard) -> Result<()> {
    let path = guard.writable(&folder.join(NAME))?.to_path_buf();
    let book = Logbook { file: Mutex::new(Some(open(&path)?)), path };
    if log::set_boxed_logger(Box::new(book)).is_ok() {
        log::set_max_level(LevelFilter::Info);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_file_makes_room_for_a_new_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(NAME);
        let book = Logbook { path: path.clone(), file: Mutex::new(None) };
        std::fs::write(&path, vec![b'x'; MOST as usize]).unwrap();
        book.add("one more\n");
        book.add("new\n");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new\n");
        assert_eq!(std::fs::metadata(dir.path().join("nutfinder.old.log")).unwrap().len(), MOST + 9);
    }
}
