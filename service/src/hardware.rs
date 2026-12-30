//! What this computer has, to say before a download whether a search model suits it. Nothing of this leaves the app.

use std::path::Path;
use std::sync::OnceLock;

use serde_json::{json, Value};

use crate::models::Model;

/// Built-in graphics have less memory of their own than this, and borrow the rest from the computer
const OWN_MEMORY: u64 = 3 << 30;
/// Seconds for one picture with EmbeddingGemma 2 on a small processor
const ON_PROCESSOR: f64 = 3.5;
/// Bytes that stay free on the disk
pub const SPARE: u64 = 256 << 20;

/// Bytes of installed memory, or None if the system does not tell
#[cfg(windows)]
fn read_memory() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    // SAFETY: a structure of numbers, with its size set as Windows asks
    unsafe {
        let mut status: MEMORYSTATUSEX = std::mem::zeroed();
        status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&mut status) != 0).then_some(status.ullTotalPhys)
    }
}

#[cfg(not(windows))]
fn read_memory() -> Option<u64> {
    // SAFETY: only asks for two numbers
    let (pages, size) = unsafe { (libc::sysconf(libc::_SC_PHYS_PAGES), libc::sysconf(libc::_SC_PAGESIZE)) };
    (pages > 0 && size > 0).then(|| pages as u64 * size as u64)
}

pub fn memory() -> Option<u64> {
    static FOUND: OnceLock<Option<u64>> = OnceLock::new();
    *FOUND.get_or_init(read_memory)
}

/// Bytes of memory that each graphics card has of its own
#[cfg(windows)]
fn read_graphics() -> Vec<u64> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};

    // SAFETY: the calls have no conditions; the results release themselves
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else { return Vec::new() };
        (0..).map_while(|n| factory.EnumAdapters1(n).ok()).filter_map(|card| card.GetDesc1().ok())
            .filter(|about| about.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0)
            .map(|about| about.DedicatedVideoMemory as u64).collect()
    }
}

#[cfg(not(windows))]
fn read_graphics() -> Vec<u64> {
    Vec::new()
}

fn graphics() -> &'static [u64] {
    static FOUND: OnceLock<Vec<u64>> = OnceLock::new();
    FOUND.get_or_init(|| {
        let found = read_graphics();
        log::info!("this computer: {:?} bytes of memory, graphics cards with {found:?}", memory());
        found
    })
}

/// Free bytes on the disk where a folder is or will be
#[cfg(windows)]
pub fn free_space(folder: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let folder = folder.ancestors().find(|f| f.is_dir())?;
    let name: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    // SAFETY: the name ends with a zero, and both live through the call
    let fine = unsafe { GetDiskFreeSpaceExW(name.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (fine != 0).then_some(free)
}

#[cfg(not(windows))]
pub fn free_space(folder: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;

    let folder = folder.ancestors().find(|f| f.is_dir())?;
    let name = std::ffi::CString::new(folder.as_os_str().as_bytes()).ok()?;
    // SAFETY: a structure of numbers, and a name that ends with a zero
    unsafe {
        let mut about: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(name.as_ptr(), &mut about) == 0).then(|| about.f_bavail as u64 * about.f_frsize as u64)
    }
}

/// Whether a model suits this computer. `missing`: bytes still to load; `files`: how many there are to look at
pub fn suits(model: &Model, missing: u64, folder: &Path, files: usize) -> Value {
    judge(model, missing, files, free_space(folder), memory(), graphics())
}

fn judge(model: &Model, missing: u64, files: usize, free: Option<u64>, memory: Option<u64>, graphics: &[u64]) -> Value {
    let no = |reason, needs, has| json!({"level": "no", "reason": reason, "needs": needs, "has": has});
    if let Some(free) = free.filter(|free| missing > 0 && *free < missing + SPARE) {
        return no("disk", missing + SPARE, free);
    }
    if graphics.iter().any(|own| *own >= model.graphics.max(OWN_MEMORY)) {
        return json!({"level": "good"});
    }
    if let Some(memory) = memory.filter(|memory| model.memory > memory / 4 * 3) {
        return no("memory", model.memory, memory);
    }
    json!({"level": "slow", "minutes": (files as f64 * ON_PROCESSOR / 60.0).round_ties_even()})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::MODELS;

    #[test]
    fn a_model_is_judged_by_what_the_computer_has() {
        let gb = 1 << 30;
        let (_, model) = &MODELS[0];
        let level = |missing, free, memory, graphics: &[u64]| {
            let found = judge(model, missing, 60, Some(free), Some(memory), graphics);
            (found["level"].as_str().unwrap().to_string(), found["reason"].as_str().unwrap_or_default().to_string())
        };
        assert_eq!(level(0, 0, 8 * gb, &[24 * gb]).0, "good");
        assert_eq!(level(0, 0, 8 * gb, &[gb / 8]).0, "slow");
        assert_eq!(level(gb, gb, 8 * gb, &[24 * gb]), ("no".into(), "disk".into()));
        assert_eq!(level(gb, 2 * gb, 2 * gb, &[]), ("no".into(), "memory".into()));
        assert_eq!(judge(model, 0, 60, None, None, &[])["minutes"], 4.0);
        assert!(memory().unwrap() > 0 && free_space(Path::new("/none/such")).unwrap() > 0);
    }
}
