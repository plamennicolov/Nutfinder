//! The models as icons in Explorer. Explorer loads a small library of ours, see explorer/, which looks up pictures that
//! the gallery has made. The library is copied out of the program's folder first: Explorer keeps it open, and an update
//! must be able to replace that folder.

#![cfg_attr(not(windows), allow(dead_code))]

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use nutfinder_service::{Icons, PICTURES, PLAIN_ICON};
use tauri::{AppHandle, Manager};

use crate::file_types;
use crate::gallery::{self, Gallery};

const LIBRARY: &str = "nutfinder_explorer.dll";
/// For files without a picture
const PLAIN: &[u8] = include_bytes!("../icons/icon.ico");

fn home(app: &AppHandle) -> tauri::Result<PathBuf> {
    Ok(app.path().app_local_data_dir()?.join("explorer"))
}

/// Another content gets another folder, so nothing that Explorer has open is ever overwritten
fn version(library: &[u8]) -> String {
    let hash = library.iter().fold(0xcbf2_9ce4_8422_2325u64, |sum, b| (sum ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}")
}

/// Write a file that others may read at any time
fn place(path: &Path, data: &[u8]) -> io::Result<()> {
    if fs::read(path).is_ok_and(|there| there == data) {
        return Ok(());
    }
    let part = path.with_extension("new");
    fs::write(&part, data)?;
    fs::rename(part, path)
}

/// Copy the library to a place of its own, which is returned
fn install(source: &Path, home: &Path) -> io::Result<PathBuf> {
    let data = fs::read(source)?;
    let name = version(&data);
    let library = home.join(&name).join(LIBRARY);
    fs::create_dir_all(home.join(&name))?;
    place(&library, &data)?;
    place(&home.join(PLAIN_ICON), PLAIN)?;
    Ok(library)
}

/// Remove former versions, unless Explorer still has them open
fn tidy(home: &Path, library: &Path) {
    let now = library.parent().and_then(Path::file_name);
    remove(home, |other| other != PICTURES && now.is_none_or(|now| now != other));
}

/// Remove folders of ours. What is open stays until the next time
fn remove(home: &Path, which: impl Fn(&str) -> bool) {
    for entry in fs::read_dir(home).into_iter().flatten().flatten() {
        if entry.path().is_dir() && entry.file_name().to_str().is_some_and(&which) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// Let the gallery make the pictures that are wanted now, or none
pub fn follow(app: &AppHandle) {
    let Some(service) = app.state::<Gallery>().service() else { return };
    let endings = file_types::with_icons(app);
    let Ok(home) = home(app) else { return };
    if endings.is_empty() {
        service.set_icons(None);
        return remove(&home, |_| true);
    }
    service.set_icons(Some(Icons { home, endings, tell: file_types::changed }));
}

/// Show the models as icons for the types that Nutfinder is offered for, or no longer
#[tauri::command(async)]
pub fn set_icons(app: AppHandle, on: bool) -> Result<(), String> {
    let home = home(&app).map_err(|e| e.to_string())?;
    let library = if on { Some(install(&source(), &home).map_err(|e| e.to_string())?) } else { None };
    file_types::set_library(&app, library.as_deref()).map_err(|e| e.to_string())?;
    if let Some(library) = library {
        tidy(&home, &library);
    }
    follow(&app);
    Ok(())
}

fn source() -> PathBuf {
    gallery::root().join("explorer").join(LIBRARY)
}

/// After an update, let Explorer use the new library
pub fn renew(app: &AppHandle) {
    let Some(now) = file_types::library(app) else { return };
    let Ok(home) = home(app) else { return };
    match install(&source(), &home) {
        Ok(new) if new == now || file_types::set_library(app, Some(&new)).is_ok() => tidy(&home, &new),
        _ => {} // the former one goes on
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_library_does_not_touch_the_one_in_use() {
        let folder = std::env::temp_dir().join(format!("nutfinder-icons-{}", std::process::id()));
        let (source, home) = (folder.join("new.dll"), folder.join("explorer"));
        fs::create_dir_all(home.join(PICTURES)).unwrap();
        fs::write(&source, "one").unwrap();
        let first = install(&source, &home).unwrap();
        assert_eq!((fs::read(&first).unwrap(), install(&source, &home).unwrap()), (b"one".to_vec(), first.clone()));

        let mut options = fs::File::options();
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 1); // others may only read it, as when it is loaded
        let in_use = options.read(true).open(&first).unwrap();
        fs::write(&source, "two").unwrap();
        let second = install(&source, &home).unwrap();
        tidy(&home, &second);
        assert!(second != first && fs::read(&second).unwrap() == b"two");
        assert_eq!(first.exists(), cfg!(windows));
        drop(in_use);
        tidy(&home, &second);
        assert!(!first.exists() && second.exists() && home.join(PICTURES).exists() && home.join(PLAIN_ICON).exists());
        remove(&home, |_| true);
        assert!(!second.exists() && !home.join(PICTURES).exists());
        fs::remove_dir_all(folder).unwrap();
    }
}
