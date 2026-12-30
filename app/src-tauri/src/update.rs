//! Puts a downloaded version in place of the running one. The service has checked and unpacked it into
//! `update/package` in the program's folder. Index, settings and notes are never touched.

use std::fs;
use std::io;
use std::path::Path;
use std::thread::sleep;
use std::time::Duration;

pub const PROGRAM: &str = "Nutfinder.exe";
/// The owner's own data. A package that contains any of these is refused.
const KEEP: [&str; 6] = ["index", "config.json", "notes.json", "notes-backup", ".venv", "update"];

/// A program that has just ended may hold its files for a moment longer
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let mut tries = 0;
    loop {
        match fs::rename(from, to) {
            Err(_) if tries < 25 && from.exists() => {
                tries += 1;
                sleep(Duration::from_millis(200));
            }
            result => return result,
        }
    }
}

/// Whether a checked version waits for this start of the program. Asked only once for each download, so that a version
/// that cannot be installed does not stop the program from starting
pub fn waiting(root: &Path) -> bool {
    let folder = root.join("update");
    fs::remove_file(folder.join("ready")).is_ok() && folder.join("package").join(PROGRAM).is_file()
}

/// Move the old files to `update/old` and the new ones to their place. If anything fails, everything is put back.
pub fn swap(root: &Path) -> io::Result<()> {
    let (package, old) = (root.join("update").join("package"), root.join("update").join("old"));
    if !package.join(PROGRAM).is_file() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "there is no new version to install"));
    }
    let mut names = Vec::new();
    for entry in fs::read_dir(&package)? {
        let name = entry?.file_name();
        if KEEP.iter().any(|k| name.eq_ignore_ascii_case(k)) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "the package contains personal data"));
        }
        names.push(name);
    }
    fs::create_dir_all(&old)?;
    let mut done: Vec<(&std::ffi::OsString, bool)> = Vec::new(); // (name, whether there was an old one)
    let mut result = Ok(());
    for name in &names {
        let had = root.join(name).exists();
        if had {
            result = rename(&root.join(name), &old.join(name));
            if result.is_err() {
                break;
            }
        }
        done.push((name, had));
        result = rename(&package.join(name), &root.join(name));
        if result.is_err() {
            break;
        }
    }
    if result.is_err() {
        for (name, had) in done.into_iter().rev() {
            if root.join(name).exists() {
                let _ = rename(&root.join(name), &package.join(name));
            }
            if had {
                let _ = rename(&old.join(name), &root.join(name));
            }
        }
    }
    result
}

/// Parts of the versions before 0.11, which ran on Python
const FORMER_PARTS: [&str; 5] = [".venv", "uv.exe", "uv.lock", "pyproject.toml", "backend"];

/// Remove the previous version, once the new one has started properly
pub fn tidy(root: &Path) {
    let folder = root.join("update");
    if folder.join("old").exists() {
        let _ = fs::remove_dir_all(folder);
    }
    if root.join("version.txt").is_file() && root.join("backend/server.py").is_file() { // never in the source code
        for part in FORMER_PARTS.map(|name| root.join(name)) {
            let result = if part.is_dir() { fs::remove_dir_all(&part) } else { fs::remove_file(&part) };
            if result.is_err() && part.exists() {
                break; // still in use. "backend" is the last one, so the next start tries again
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    fn folder(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("nutfinder-update-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (file, text) in [(PROGRAM, "old"), ("backend/a.py", "old"), ("backend/gone.py", "old"), ("index/index.db", "mine"), ("notes.json", "mine")] {
            write(&root.join(file), text);
        }
        for (file, text) in [(PROGRAM, "new"), ("backend/a.py", "new"), ("extra.txt", "new")] {
            write(&root.join("update/package").join(file), text);
        }
        root
    }

    #[test]
    fn the_new_version_takes_over_and_personal_data_stays() {
        let root = folder("swap");
        swap(&root).unwrap();
        assert_eq!(read(&root.join(PROGRAM)), "new");
        assert_eq!(read(&root.join("backend/a.py")), "new");
        assert!(!root.join("backend/gone.py").exists() && root.join("extra.txt").exists());
        assert_eq!(read(&root.join("index/index.db")) + &read(&root.join("notes.json")), "minemine");
        assert_eq!(read(&root.join("update/old").join(PROGRAM)), "old");
        tidy(&root);
        assert!(!root.join("update").exists() && root.join(PROGRAM).exists());
        assert!(swap(&root).is_err()); // nothing left to install
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn what_ran_on_python_is_removed() {
        let root = folder("python");
        for name in ["backend/server.py", ".venv/pyvenv.cfg", "uv.exe", "uv.lock", "pyproject.toml"] {
            write(&root.join(name), "old");
        }
        fs::remove_dir_all(root.join("update")).unwrap();
        tidy(&root); // the source code, or a version that still needs it
        assert!(root.join("backend/server.py").is_file());
        write(&root.join("version.txt"), "0.12.0");
        tidy(&root);
        let mut left: Vec<_> = fs::read_dir(&root).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["Nutfinder.exe", "index", "notes.json", "version.txt"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_waiting_version_is_offered_once() {
        let root = folder("waiting");
        assert!(!waiting(&root)); // not marked as complete
        write(&root.join("update/ready"), "0.9.0");
        assert!(waiting(&root));
        assert!(!waiting(&root));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_package_with_personal_data_changes_nothing() {
        let root = folder("refuse");
        write(&root.join("update/package/Index/index.db"), "other");
        assert!(swap(&root).is_err());
        assert_eq!(read(&root.join(PROGRAM)), "old");
        assert_eq!(read(&root.join("index/index.db")), "mine");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_failure_halfway_puts_everything_back() {
        let root = folder("fail");
        // Something is in the way where an old file should go
        for name in [PROGRAM, "backend"] {
            write(&root.join("update/old").join(name).join("full"), "x");
        }
        assert!(swap(&root).is_err());
        assert_eq!(read(&root.join(PROGRAM)) + &read(&root.join("backend/a.py")), "oldold");
        assert_eq!(read(&root.join("update/package").join(PROGRAM)), "new");
        fs::remove_dir_all(root).unwrap();
    }
}
