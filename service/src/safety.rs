//! The rule this app is built on: the folders with CAD files are read-only.
//!
//! Every write goes through `Guard::writable`, which refuses any path inside a CAD folder. The one exception is `save_new`,
//! for a new file that its owner puts there. It never touches a file that exists.
//!
//! Only bin.rs touches a CAD file: it moves one into the Recycle Bin when the owner asks for it and confirms. It goes there
//! only if `keeper` finds no locked folder around it. No code in the app changes, renames or moves a CAD file in another way.

use std::fs::Metadata;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::time::SystemTime;

use unicode_normalization::UnicodeNormalization;

/// The same for all spellings of a path. Windows paths are recognised on any system, so that the rule can be tested
/// anywhere
fn key(path: &str) -> String {
    let mut text = path.to_string();
    if let Some(rest) = text.strip_prefix(r"\\?\") { // names the same file
        text = match rest.get(..4) {
            Some(unc) if unc.eq_ignore_ascii_case(r"UNC\") => format!(r"\\{}", &rest[4..]),
            _ => rest.to_string(),
        };
    }
    let windows = text.starts_with(r"\\") || text.as_bytes().get(1) == Some(&b':') || cfg!(windows);
    if !windows {
        text = std::path::absolute(&text).map_or(text, |p| p.to_string_lossy().into_owned());
    }
    let (start, rest) = if windows {
        text = text.replace('\\', "/");
        text.strip_prefix("//").map_or(("", text.as_str()), |rest| ("//", rest))
    } else {
        ("/", text.trim_start_matches('/'))
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split('/') {
        // Windows ignores dots and spaces at the end of names, so "CAD Files." is the same folder
        let short = if windows { part.trim_end_matches(['.', ' ']) } else { part };
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()),
            _ => parts.push(if short.is_empty() { part } else { short }),
        }
    }
    let joined = format!("{start}{}", parts.join("/"));
    let same: String = joined.nfc().collect();
    if windows { same.to_lowercase() } else { same }
}

/// Whether two spellings name the same file
pub fn is_same(one: &str, other: &str) -> bool {
    key(one) == key(other)
}

fn covers(folder: &str, path: &str) -> bool {
    path == folder || path.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/') || folder.ends_with('/'))
}

/// Whether `path` is `folder` or lies inside it
pub fn is_inside(path: &Path, folder: &Path) -> bool {
    covers(&key(&folder.to_string_lossy()), &key(&path.to_string_lossy()))
}

/// The usual way to write a path that Windows gives with \\?\ in front
pub fn plain(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|text| text.strip_prefix(r"\\?\")) {
        Some(rest) if rest.starts_with(r"UNC\") => PathBuf::from(format!(r"\\{}", &rest[4..])),
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path,
    }
}

/// The path with links and short names resolved, as far as it exists
pub fn resolved(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    for (n, there) in path.ancestors().enumerate() {
        if let Ok(real) = there.canonicalize() {
            let rest: Vec<_> = path.components().rev().take(n).collect();
            return plain(rest.into_iter().rev().fold(real, |p, part| p.join(part)));
        }
    }
    path
}

/// Both forms of a path: as it is written, and resolved
fn keys(path: &Path) -> [String; 2] {
    let written = key(&path.to_string_lossy());
    if cfg!(test) && !path.starts_with(std::env::temp_dir()) {
        return [written.clone(), written]; // tests use made-up folders, and do not look them up
    }
    [written, key(&resolved(path).to_string_lossy())]
}

fn all_keys(folders: &[PathBuf]) -> Vec<String> {
    let mut found: Vec<_> = folders.iter().flat_map(|folder| keys(folder)).collect();
    found.sort();
    found.dedup();
    found
}

/// What tells a folder apart from all others, however it was reached: a network name or a drive letter of its own can lead
/// to it too
#[cfg(windows)]
fn identity(folder: &Path) -> io::Result<(u64, u64)> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS};

    // No right to read or write is asked for, only to look at the folder itself
    let open = std::fs::File::options().access_mode(0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(folder)?;
    // SAFETY: plain numbers, for which zero is fine
    let mut about: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: the handle is open, and `about` lives through the call
    if unsafe { GetFileInformationByHandle(open.as_raw_handle().cast(), &mut about) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((about.dwVolumeSerialNumber.into(), u64::from(about.nFileIndexHigh) << 32 | u64::from(about.nFileIndexLow)))
}

#[cfg(not(windows))]
fn identity(folder: &Path) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(folder).map(|about| (about.dev(), about.ino()))
}

/// The locked folder that keeps `file` from being deleted, if there is one. An error if that cannot be found out: then the
/// file must stay too
pub fn keeper<'a>(file: &Path, locked: &'a [PathBuf]) -> io::Result<Option<&'a Path>> {
    let by_name = |forms: &[String]| {
        let is_around = |folder: &&PathBuf| keys(folder).iter().any(|folder| forms.iter().any(|form| covers(folder, form)));
        locked.iter().find(is_around).map(PathBuf::as_path)
    };
    // As it is written, before anything on the disk is looked at
    if let Some(found) = by_name(&[key(&file.to_string_lossy())]) {
        return Ok(Some(found));
    }
    let (Some(folder), Some(name)) = (file.parent(), file.file_name()) else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file"));
    };
    let folder = folder.canonicalize()?;
    let mut forms = vec![key(&folder.join(name).to_string_lossy())];
    if std::fs::symlink_metadata(file)?.is_symlink() {
        forms.push(key(&file.canonicalize()?.to_string_lossy()));
    }
    if let Some(found) = by_name(&forms) {
        return Ok(Some(found));
    }
    let above = folder.ancestors().map(identity).collect::<io::Result<Vec<_>>>()?;
    Ok(locked.iter().map(PathBuf::as_path).find(|kept| {
        let may_look = !cfg!(test) || kept.starts_with(std::env::temp_dir()); // as in `keys`
        may_look && identity(kept).is_ok_and(|kept| above.contains(&kept))
    }))
}

/// Knows the read-only folders
pub struct Guard {
    folders: RwLock<Vec<String>>,
}

impl Guard {
    pub fn new(folders: &[PathBuf]) -> Self {
        Self { folders: RwLock::new(all_keys(folders)) }
    }

    /// Protect these folders instead of the former ones
    pub fn change(&self, folders: &[PathBuf]) {
        *self.folders.write().unwrap() = all_keys(folders);
    }

    /// The same path if the app may write there, otherwise an error
    pub fn writable<'a>(&self, path: &'a Path) -> io::Result<&'a Path> {
        let forms = keys(path);
        let folders = self.folders.read().unwrap();
        if forms.iter().any(|p| folders.iter().any(|f| covers(f, p))) {
            let reason = format!("{} is inside a read-only folder", path.display());
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, reason));
        }
        Ok(path)
    }

    pub fn remove(&self, path: &Path) -> io::Result<()> {
        match std::fs::remove_file(self.writable(path)?) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    pub fn remove_folder(&self, path: &Path) -> io::Result<()> {
        match std::fs::remove_dir_all(self.writable(path)?) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Write a file in one step, so that a crash cannot leave half of it
    pub fn write(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        self.replace(path, data, None, true)
    }

    /// The same for a file that can be made again, with a time of its own. It is not forced onto the disk
    pub fn keep(&self, path: &Path, data: &[u8], time: Option<SystemTime>) -> io::Result<()> {
        self.replace(path, data, time, false)
    }

    fn replace(&self, path: &Path, data: &[u8], time: Option<SystemTime>, force: bool) -> io::Result<()> {
        use std::io::Write;

        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        self.writable(path)?;
        let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(format!(".{}{number}.tmp", std::process::id()));
        let part = path.with_file_name(name);
        let written = || {
            let mut file = std::fs::File::create(self.writable(&part)?)?;
            file.write_all(data)?;
            if let Some(time) = time {
                file.set_times(std::fs::FileTimes::new().set_modified(time))?;
            }
            if force {
                file.sync_all()?;
            }
            drop(file);
            for wait in [50, 150, 400] { // on Windows, while someone reads the old one: the window, or a virus scanner
                match std::fs::rename(&part, path) {
                    Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                        std::thread::sleep(std::time::Duration::from_millis(wait));
                    }
                    result => return result,
                }
            }
            std::fs::rename(&part, path)
        };
        let result = written();
        if result.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        result
    }
}

/// A new file in the place that its owner chose, which may be a CAD folder. An error if there is one already
pub fn save_new(path: &Path, data: &[u8]) -> io::Result<()> {
    use std::io::Write;

    let mut file = std::fs::File::create_new(path)?;
    let written = file.write_all(data).and_then(|()| file.sync_all());
    drop(file);
    if written.is_err() {
        let _ = std::fs::remove_file(path); // half of our own file, which did not exist before
    }
    written
}

#[cfg_attr(not(windows), allow(dead_code))]
/// Windows marks files that exist only in the cloud. Opening one makes OneDrive download it
pub fn is_marked_online(attributes: u32) -> bool {
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x4_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    attributes & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
}

#[cfg(windows)]
pub fn is_online_only(about: &Metadata) -> bool {
    is_marked_online(std::os::windows::fs::MetadataExt::file_attributes(about))
}

/// For the tests, a file that nobody may read is one that is only in the cloud
#[cfg(not(windows))]
pub fn is_online_only(about: &Metadata) -> bool {
    std::os::unix::fs::PermissionsExt::mode(&about.permissions()) & 0o777 == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_protected_in_every_spelling() {
        let (guard, locked) = (Guard::new(&[PathBuf::from(r"G:\CAD 2025")]), [PathBuf::from(r"G:\CAD 2025")]);
        for path in [
            r"g:\cad 2025\engine\a.step", r"G:/CAD 2025/x", r"\\?\G:\CAD 2025\x", r"G:\CAD 2025.\x", r"G:\CAD 2025 \x",
            r"G:\Other\..\CAD 2025\x", r"G:\.\CAD 2025\x",
        ] {
            assert!(guard.writable(Path::new(path)).is_err(), "{path}");
            assert!(matches!(keeper(Path::new(path), &locked), Ok(Some(_))), "{path}");
        }
        for path in [r"G:\CAD 2025 copies\x", r"G:\index", r"G:\"] {
            assert!(guard.writable(Path::new(path)).is_ok(), "{path}");
        }
    }

    #[test]
    fn folders_of_the_settings_are_protected() {
        let guard = Guard::new(&[PathBuf::from(r"\\nas\cad"), PathBuf::from("D:\\")]);
        for path in [r"\\NAS\cad\a.step", r"\\?\UNC\nas\cad\a", r"D:\a", r"d:\"] {
            assert!(guard.writable(Path::new(path)).is_err(), "{path}");
        }
        assert!(guard.writable(Path::new(r"\\nas\cad2\a")).is_ok());
        guard.change(&[]);
        assert!(guard.writable(Path::new(r"D:\a")).is_ok());
        let composed = Guard::new(&[PathBuf::from("D:\\Caf\u{e9}")]);
        assert!(composed.writable(Path::new("D:\\Cafe\u{301}\\x")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn links_do_not_lead_around_the_rule() {
        let dir = tempfile::tempdir().unwrap();
        let (cad, link) = (dir.path().join("cad"), dir.path().join("link"));
        std::fs::create_dir(&cad).unwrap();
        std::os::unix::fs::symlink(&cad, &link).unwrap();
        let guard = Guard::new(std::slice::from_ref(&cad));
        assert!(guard.write(&link.join("new/x.webp"), b"x").is_err());
        assert!(guard.remove(&link.join("a.step")).is_err());
        let guard = Guard::new(&[link]);
        assert!(guard.writable(&cad.join("x")).is_err());
    }

    #[test]
    fn a_lock_covers_all_subfolders_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let (cad, file) = (dir.path().join("cad"), dir.path().join("cad/deep/er/a.step"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "x").unwrap();
        for lock in [&cad, &cad.join("deep"), &cad.join("deep/er")] {
            assert_eq!(keeper(&file, std::slice::from_ref(lock)).unwrap(), Some(lock.as_path()));
        }
        assert_eq!(keeper(&file, &[dir.path().join("ca"), cad.join("other"), dir.path().join("away")]).unwrap(), None);
        assert!(keeper(&cad.join("gone/a.step"), &[]).is_err()); // nothing is known about its folder
    }

    #[cfg(unix)]
    #[test]
    fn no_link_leads_around_a_lock() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        std::fs::create_dir_all(at("cad/in")).unwrap();
        std::fs::create_dir(at("free")).unwrap();
        std::fs::write(at("cad/in/a.step"), "x").unwrap();
        symlink(at("cad"), at("link")).unwrap();
        symlink(at("cad/in/a.step"), at("free/a.step")).unwrap();
        for (file, lock) in [("link/in/a.step", "cad"), ("link/in/a.step", "cad/in"), ("free/a.step", "cad"), ("cad/in/a.step", "link")] {
            assert!(keeper(&at(file), &[at(lock)]).unwrap().is_some(), "{file} {lock}");
        }
    }

    /// Needs the shares that Windows has for its administrators, so it runs only when asked for by name
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn a_network_name_does_not_lead_around_a_lock() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.step"), "x").unwrap();
        let local = plain(dir.path().canonicalize().unwrap()).to_string_lossy().into_owned();
        let far = PathBuf::from(format!(r"\\localhost\{}${}", &local[..1], &local[2..]));
        assert!(far.join("a.step").is_file(), "{} cannot be reached", far.display());
        assert!(keeper(&far.join("a.step"), &[dir.path().to_path_buf()]).unwrap().is_some());
        assert_eq!(identity(&far).unwrap(), identity(dir.path()).unwrap()); // so a lock on the network name works too
    }

    #[test]
    fn a_folder_is_known_by_itself_not_only_by_its_name() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("a")).unwrap();
        let of = |path: &str| identity(&dir.path().join(path)).unwrap();
        assert_eq!(of("a"), of("a/../a"));
        assert_ne!(of("a"), of("."));
    }

    #[test]
    fn a_file_is_written_in_one_step() {
        let dir = tempfile::tempdir().unwrap();
        let guard = Guard::new(&[]);
        let path = dir.path().join("a.json");
        guard.write(&path, b"1").unwrap();
        guard.write(&path, b"2").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"2");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        guard.remove(&path).unwrap();
        guard.remove(&path).unwrap();
    }

    #[test]
    fn a_new_file_replaces_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.step");
        save_new(&path, b"1").unwrap();
        assert_eq!(save_new(&path, b"2").unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).unwrap(), b"1");
        assert!(save_new(&dir.path().join("gone/a.step"), b"1").is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn files_in_the_cloud_are_known_by_their_marks() {
        for marks in [0x1000, 0x4_0020, 0x40_0020] {
            assert!(is_marked_online(marks));
        }
        assert!(!is_marked_online(0x20) && !is_marked_online(0x8_0020)); // ordinary, or kept on this PC
    }
}
