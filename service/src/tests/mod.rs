//! Tests that need more than one part of the service. Each has folders of its own; nothing touches real files.

mod delete;
mod index;
mod notes;
mod scans;
mod search;
mod viewer;
mod whole;

use std::path::Path;
use std::sync::Arc;

use crate::library::{File, Library};
use crate::safety::Guard;
use crate::scan::{scan, Found};

pub fn write(path: &Path, data: impl AsRef<[u8]>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, data).unwrap();
}

/// Set the time when a file was changed, in seconds since 1970
pub fn date(path: &Path, seconds: u64) {
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
    std::fs::File::options().write(true).open(path).unwrap().set_modified(time).unwrap();
}

pub fn library(root: &Path) -> Library {
    let library = Library::open(&root.join("index"), Arc::new(Guard::new(&[]))).unwrap();
    library.use_model(Some("test")).unwrap();
    library
}

pub fn named(library: &Library, name: &str) -> Arc<File> {
    library.files().into_iter().find(|f| f.name() == name).unwrap_or_else(|| panic!("{name} is not there"))
}

pub fn found_in(root: &Path) -> Vec<Found> {
    let mut files = scan(&[root.to_path_buf()]).files;
    files.sort_by_key(shown);
    files
}

pub fn shown(f: &Found) -> String {
    Path::new(f.label.as_ref().unwrap_or(&f.path)).file_name().unwrap().to_string_lossy().into_owned()
}

pub fn names(files: &[Found]) -> Vec<String> {
    files.iter().map(shown).collect()
}
