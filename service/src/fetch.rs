//! Files that exist only in OneDrive. Reading one makes OneDrive download it. That happens only here, and only for a file
//! that its owner opens, never while the folders are searched. The file is opened for reading, nothing is written.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::error::{Error, Result};
use crate::library::File;
use crate::revo::each_source;
use crate::safety::is_online_only;

const BLOCK: usize = 1 << 20;
/// Windows may need this long to mark a complete file as present
const SETTLE: Duration = Duration::from_secs(10);

/// Bytes of a file that are on this PC. Grows while OneDrive downloads it. 0 if Windows does not tell
#[cfg(windows)]
fn on_disk(path: &Path) -> u64 {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{GetLastError, SetLastError};
    use windows_sys::Win32::Storage::FileSystem::GetCompressedFileSizeW;

    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut high = 0;
    // SAFETY: the name ends with a zero, and both live through the call
    let low = unsafe {
        SetLastError(0);
        GetCompressedFileSizeW(name.as_ptr(), &mut high)
    };
    if low == u32::MAX && unsafe { GetLastError() } != 0 { 0 } else { u64::from(high) << 32 | u64::from(low) }
}

#[cfg(not(windows))]
fn on_disk(_: &Path) -> u64 {
    0
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Download,
    Prepare,
    Done,
    Stopped,
    Error,
}

struct State {
    stage: Stage,
    /// What is read now: a scan has two files
    path: PathBuf,
    done: u64,
    total: u64,
    error: Option<String>,
}

pub struct Fetch {
    stop: AtomicBool,
    state: Mutex<State>,
}

impl Fetch {
    /// `prepare` is called with the file once it is there
    pub fn start(file: Arc<File>, prepare: impl FnOnce(&File) -> Result<()> + Send + 'static) -> Arc<Self> {
        let state = State {
            stage: Stage::Download, path: PathBuf::from(&file.path), done: 0, total: file.size as u64, error: None,
        };
        let fetch = Arc::new(Self { stop: AtomicBool::new(false), state: Mutex::new(state) });
        let mine = fetch.clone();
        std::thread::spawn(move || {
            let result = mine.read(Path::new(&file.path)).and_then(|there| {
                if there {
                    mine.state.lock().unwrap().stage = Stage::Prepare;
                    prepare(&file)?;
                }
                Ok(there)
            });
            let mut state = mine.state.lock().unwrap();
            state.stage = match result {
                Ok(true) => Stage::Done,
                Ok(false) => Stage::Stopped,
                Err(e) => {
                    log::warn!("cannot fetch {}: {e}", file.path);
                    state.error = Some(e.to_string());
                    Stage::Error
                }
            };
        });
        fetch
    }

    /// Read no further. OneDrive may finish the file nevertheless; then it is prepared all the same
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn go_on(&self) {
        self.stop.store(false, Ordering::Relaxed);
    }

    fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn is_over(&self) -> bool {
        !matches!(self.state.lock().unwrap().stage, Stage::Download | Stage::Prepare)
    }

    pub fn report(&self) -> Value {
        let state = self.state.lock().unwrap();
        let mut done = state.done;
        if state.stage == Stage::Download { // the first read returns only when OneDrive has the whole file
            done = done.max(on_disk(&state.path)).min(state.total);
        }
        let stage = ["download", "prepare", "done", "stopped", "error"][state.stage as usize];
        json!({"stage": stage, "done": done, "total": state.total, "error": state.error})
    }

    /// Whether the files are there
    fn read(&self, path: &Path) -> Result<bool> {
        match each_source(path, |p| if self.read_one(p)? { Ok(()) } else { Err(Error::Cancelled) }) {
            Err(Error::Cancelled) => Ok(false),
            result => result.map(|()| true),
        }
    }

    fn read_one(&self, path: &Path) -> Result<bool> {
        let mut file = std::fs::File::open(path)?;
        {
            let mut state = self.state.lock().unwrap();
            (state.path, state.done, state.total) = (path.to_path_buf(), 0, file.metadata()?.len());
        }
        let mut block = vec![0; BLOCK];
        while !self.is_stopped() {
            match file.read(&mut block)? {
                0 => break,
                n => self.state.lock().unwrap().done += n as u64,
            }
        }
        drop(file);
        let online = || std::fs::metadata(path).map(|about| is_online_only(&about));
        let end = Instant::now() + SETTLE;
        while !self.is_stopped() && Instant::now() < end && online()? {
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(!self.is_stopped() || !online()?)
    }
}
