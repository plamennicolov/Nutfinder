//! Moves a file into the Recycle Bin of Windows, or leaves it where it is. It never deletes a file for good.
//!
//! Windows does not help with that: it takes a file that is larger than the whole Recycle Bin without a word, and to make
//! room it removes older files for good. So the app looks beforehand whether there is room, and refuses if that is not
//! certain.
//!
//! This is the only place where the app touches a CAD file. Whether it may is decided in service.rs and safety.rs.

use std::path::Path;

use crate::error::{Error, Result};

/// Returns whether Windows said that the file is in the Recycle Bin now
pub type Bin = Box<dyn Fn(&Path) -> Result<bool> + Send + Sync>;

/// The Recycle Bin of a drive, in bytes
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug)]
struct Room {
    all: u64,
    used: u64,
}

#[cfg_attr(not(windows), allow(dead_code))]
fn fits(room: Option<Room>, size: u64) -> Result<()> {
    let refuse = |code| Err(Error::Known(code, String::new()));
    match room {
        None => refuse("delete_no_bin"),
        Some(room) if size >= room.all => refuse("delete_too_large"),
        Some(room) if room.used.saturating_add(size) >= room.all => refuse("delete_bin_full"),
        Some(_) => Ok(()),
    }
}

/// Refuse a file that the Recycle Bin of its drive cannot take without losing something. This changes nothing
#[cfg(windows)]
pub fn check(file: &Path, size: u64) -> Result<()> {
    fits(room::of(file.parent().unwrap_or(file)), size)
}

#[cfg(not(windows))]
pub fn check(_: &Path, _: u64) -> Result<()> {
    Ok(())
}

#[cfg(windows)]
mod room {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW};
    use windows_sys::Win32::System::WindowsProgramming::DRIVE_FIXED;
    use windows_sys::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;

    use super::Room;

    const SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket";
    const POLICIES: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
    const MB: u64 = 1 << 20;

    /// None: there is no Recycle Bin, it is switched off, or nothing certain is known about it
    pub fn of(folder: &Path) -> Option<Room> {
        let name: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
        let (mut root, mut volume) = (vec![0u16; name.len().max(260) + 1], [0u16; 64]);
        let (mut free, mut total, mut all_free) = (0, 0, 0);
        // SAFETY: plain numbers, for which zero is fine
        let mut bin: SHQUERYRBINFO = unsafe { std::mem::zeroed() };
        bin.cbSize = std::mem::size_of::<SHQUERYRBINFO>() as u32;
        // SAFETY: the names end with a zero, the lengths are the room in the buffers, and all of them live through the calls
        let is_known = unsafe {
            GetVolumePathNameW(name.as_ptr(), root.as_mut_ptr(), root.len() as u32) != 0
                && GetDriveTypeW(root.as_ptr()) == DRIVE_FIXED // sticks and network drives have none
                && GetVolumeNameForVolumeMountPointW(root.as_ptr(), volume.as_mut_ptr(), volume.len() as u32) != 0
                && GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut total, &mut all_free) != 0
                && SHQueryRecycleBinW(root.as_ptr(), &mut bin) == 0
        };
        if !is_known {
            return None;
        }
        let volume = String::from_utf16_lossy(&volume);
        let id = &volume[volume.find('{')?..=volume.find('}')?];
        let mut all = total / 20; // Windows takes at least this much by itself
        for owner in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            let Ok(rules) = RegKey::predef(owner).open_subkey(POLICIES) else { continue };
            if rules.get_value::<u32, _>("NoRecycleFiles").is_ok_and(|v| v != 0) {
                return None;
            }
            if let Ok(percent) = rules.get_value::<u32, _>("RecycleBinSize") {
                all = all.min(total / 100 * u64::from(percent));
            }
        }
        // Folders such as Documents can have a limit of their own. Which one counts is not certain, so the smallest does
        let mut limits = Vec::new();
        if let Ok(settings) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(SETTINGS) {
            limits.extend(settings.open_subkey(format!(r"Volume\{id}")));
            if let Ok(own) = settings.open_subkey("KnownFolder") {
                limits.extend(own.enum_keys().flatten().filter_map(|name| own.open_subkey(name).ok()));
            }
        }
        for limit in limits {
            if limit.get_value::<u32, _>("NukeOnDelete").is_ok_and(|v| v != 0) {
                return None;
            }
            if let Ok(most) = limit.get_value::<u32, _>("MaxCapacity") {
                all = all.min(u64::from(most) * MB);
            }
        }
        Some(Room { all, used: u64::try_from(bin.i64Size).ok()? })
    }
}

#[cfg(not(windows))]
pub fn recycle(_: &Path) -> Result<bool> {
    Err(Error::Known("windows_only", String::new()))
}

/// On a thread of its own, because the shell of Windows wants one that it can set up in its way
#[cfg(windows)]
pub fn recycle(file: &Path) -> Result<bool> {
    check(file, std::fs::symlink_metadata(file)?.len())?;
    let failed = |_| Error::Known("delete_failed", "the thread ended".into());
    std::thread::scope(|scope| scope.spawn(|| shell::recycle(file)).join()).map_err(failed)?
}

#[cfg(windows)]
mod shell {
    use std::cell::Cell;
    use std::path::Path;
    use std::rc::Rc;

    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
    use windows::Win32::UI::Shell::{
        FileOperation, IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem, SHCreateItemFromParsingName,
        COPYENGINE_E_ACCESS_DENIED_SRC, COPYENGINE_E_REQUIRES_ELEVATION, COPYENGINE_E_SHARING_VIOLATION_SRC, FOFX_EARLYFAILURE,
        FOFX_RECYCLEONDELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_NO_CONNECTED_ELEMENTS, FOF_SILENT,
        TSF_DELETE_RECYCLE_IF_POSSIBLE,
    };
    use windows_core::{implement, Ref, HRESULT, HSTRING, PCWSTR};

    use crate::error::{Error, Result};

    const E_ABORT: HRESULT = HRESULT(0x8000_4004_u32 as i32);
    const IN_USE: [HRESULT; 3] = [COPYENGINE_E_SHARING_VIOLATION_SRC, HRESULT(0x8007_0020_u32 as i32), HRESULT(0x8007_0021_u32 as i32)];
    const DENIED: [HRESULT; 3] = [COPYENGINE_E_ACCESS_DENIED_SRC, COPYENGINE_E_REQUIRES_ELEVATION, HRESULT(0x8007_0005_u32 as i32)];

    #[derive(Default)]
    struct Seen {
        /// Windows would have deleted the file for good, and was stopped
        no_bin: Cell<bool>,
        result: Cell<HRESULT>,
        /// The file has a place in the Recycle Bin
        kept: Cell<bool>,
    }

    /// Windows asks this before it deletes something, and tells it what became of it
    #[implement(IFileOperationProgressSink)]
    struct Watch(Rc<Seen>);

    #[allow(non_snake_case)]
    impl IFileOperationProgressSink_Impl for Watch_Impl {
        fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> windows_core::Result<()> {
            // Missing if there is no Recycle Bin. It is there even for a file that is too large, so this is not enough: see `check`
            if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 != 0 {
                return Ok(());
            }
            self.0.no_bin.set(true);
            Err(E_ABORT.into())
        }

        fn PostDeleteItem(&self, _: u32, _: Ref<IShellItem>, result: HRESULT, kept: Ref<IShellItem>) -> windows_core::Result<()> {
            self.0.result.set(result);
            self.0.kept.set(kept.is_some());
            Ok(())
        }

        fn StartOperations(&self) -> windows_core::Result<()> {
            Ok(())
        }
        fn FinishOperations(&self, _: HRESULT) -> windows_core::Result<()> {
            Ok(())
        }
        fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows_core::Result<()> {
            Ok(())
        }
        fn PostRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> windows_core::Result<()> {
            Ok(())
        }
        fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> windows_core::Result<()> {
            Ok(())
        }
        fn PostMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> windows_core::Result<()> {
            Ok(())
        }
        fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> windows_core::Result<()> {
            Ok(())
        }
        fn PostCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> windows_core::Result<()> {
            Ok(())
        }
        fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows_core::Result<()> {
            Ok(())
        }
        fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Ref<IShellItem>) -> windows_core::Result<()> {
            Ok(())
        }
        fn UpdateProgress(&self, _: u32, _: u32) -> windows_core::Result<()> {
            Ok(())
        }
        fn ResetTimer(&self) -> windows_core::Result<()> {
            Ok(())
        }
        fn PauseTimer(&self) -> windows_core::Result<()> {
            Ok(())
        }
        fn ResumeTimer(&self) -> windows_core::Result<()> {
            Ok(())
        }
    }

    pub fn recycle(file: &Path) -> Result<bool> {
        let seen = Rc::new(Seen::default());
        // SAFETY: this thread is new, so nothing else has set it up, and everything made in `run` is gone at its end
        let done = unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok().and_then(|()| {
                let done = run(file, seen.clone());
                CoUninitialize();
                done
            })
        };
        let result = if seen.result.get().is_err() { seen.result.get() } else { done.err().map_or(HRESULT(0), |e| e.code()) };
        let is_gone = std::fs::symlink_metadata(file).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
        if is_gone {
            if !seen.kept.get() {
                log::warn!("Windows did not say where {} is in the Recycle Bin", file.display());
            }
            return Ok(seen.kept.get());
        }
        log::warn!("{} was not deleted: {result:?}, no Recycle Bin: {}", file.display(), seen.no_bin.get());
        Err(match result {
            _ if seen.no_bin.get() => Error::Known("delete_no_bin", String::new()),
            code if IN_USE.contains(&code) => Error::Known("delete_in_use", String::new()),
            code if DENIED.contains(&code) => Error::Known("delete_denied", String::new()),
            code => Error::Known("delete_failed", code.message()),
        })
    }

    /// # Safety
    /// COM must have been set up on this thread
    unsafe fn run(file: &Path, seen: Rc<Seen>) -> windows_core::Result<()> {
        let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        // No questions and no windows, because the app has asked already. Without "connected elements" Windows takes along
        // no folder that merely has a similar name
        operation.SetOperationFlags(FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI
            | FOF_NO_CONNECTED_ELEMENTS | FOFX_EARLYFAILURE)?;
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(file), None)?;
        let watch: IFileOperationProgressSink = Watch(seen).into();
        operation.DeleteItem(&item, &watch)?;
        operation.PerformOperations()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Never try this with a real file: Windows takes it, and may then remove for good what is in the Recycle Bin
    #[test]
    fn a_file_stays_unless_there_is_room_for_it() {
        let code = |room, size| fits(room, size).err().and_then(|e| e.code());
        let room = Some(Room { all: 100, used: 60 });
        assert_eq!(code(room, 39), None);
        assert_eq!(code(room, 40), Some("delete_bin_full"));
        assert_eq!(code(room, 100), Some("delete_too_large"));
        assert_eq!(code(room, u64::MAX), Some("delete_too_large"));
        assert_eq!(code(Some(Room { all: 100, used: u64::MAX }), 1), Some("delete_bin_full"));
        assert_eq!(code(Some(Room { all: 0, used: 0 }), 0), Some("delete_too_large"));
        assert_eq!(code(None, 1), Some("delete_no_bin"));
    }

    /// Only asks Windows for the limits. No file is touched
    #[cfg(windows)]
    #[test]
    fn the_recycle_bin_is_smaller_than_its_drive() {
        let here = std::env::temp_dir();
        println!("{:?}", room::of(&here));
        assert_eq!(check(&here.join("not there.step"), 8 << 40).unwrap_err().code().map(|c| c.starts_with("delete_")), Some(true));
        assert!(room::of(Path::new(r"\\localhost\nowhere")).is_none());
    }

    /// Puts a file of its own into the real Recycle Bin, so it runs only when asked for by name
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn a_file_goes_into_the_recycle_bin_or_stays() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Nutfinder test Опора.step");
        std::fs::write(&file, "x").unwrap();
        std::fs::create_dir(dir.path().join("Nutfinder test Опора_files")).unwrap();

        let open = std::fs::File::options().read(true).share_mode(1).open(&file).unwrap(); // others may only read
        assert_eq!(recycle(&file).unwrap_err().code(), Some("delete_in_use"));
        assert!(file.exists());
        drop(open);

        assert!(recycle(&file).unwrap()); // and Windows says where it is
        assert!(!file.exists() && dir.path().join("Nutfinder test Опора_files").exists());
    }
}
