//! The object that Explorer asks for the icon of one file. Thumbnails would be the other way, but OneDrive takes those away.

use std::ffi::{c_void, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;

use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_NOTIMPL, HINSTANCE, HMODULE, MAX_PATH, S_FALSE, S_OK};
use windows::Win32::Storage::FileSystem::{FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, WIN32_FIND_DATAW};
use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl, IPersistFile, IPersistFile_Impl, IPersist_Impl, STGM};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::UI::Shell::{IExtractIconW, IExtractIconW_Impl, GIL_PERINSTANCE};
use windows::Win32::UI::WindowsAndMessaging::HICON;
use windows_core::{implement, Error, IUnknown, Interface, Ref, Result, BOOL, GUID, HRESULT, PCWSTR, PWSTR};

use crate::picture::{name, FOLDER, PLAIN};

/// The same as in app/src-tauri/src/file_types.rs. A test copy of the app has another one, and so its own pictures
const ICONS: [GUID; 2] = [
    GUID::from_u128(0x8a3f6c10_52d4_4e0b_9b0e_2f7d1c64e5a1),
    GUID::from_u128(0x8a3f6c10_52d4_4e0b_9b0e_2f7d1c64e5a2),
];

/// From 1601, where Windows begins to count, to 1970
const SINCE_1601: u64 = 116_444_736_000_000_000;

static MODULE: AtomicIsize = AtomicIsize::new(0);
/// Objects in use. While there are any, Windows keeps this library loaded
static IN_USE: AtomicIsize = AtomicIsize::new(0);

struct Use;

impl Use {
    fn new() -> Self {
        IN_USE.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for Use {
    fn drop(&mut self) {
        IN_USE.fetch_sub(1, Ordering::SeqCst);
    }
}

/// `...\explorer`, when this library is `...\explorer\<version>\nutfinder_explorer.dll`
fn home() -> Option<PathBuf> {
    let mut name = [0u16; 1024];
    let module = HMODULE(MODULE.load(Ordering::SeqCst) as *mut c_void);
    // SAFETY: Windows gave this module's handle to DllMain
    let length = unsafe { GetModuleFileNameW(Some(module), &mut name) } as usize;
    let own = PathBuf::from(OsString::from_wide(name.get(..length)?));
    Some(own.parent()?.parent()?.to_path_buf())
}

/// Size and time as the folder lists them. This does not open the file, so OneDrive never downloads it
fn listed(file: &Path) -> Option<(u64, u64)> {
    let mut about = WIN32_FIND_DATAW::default();
    // SAFETY: the name ends with a zero, and the search is closed at once
    unsafe {
        let search = FindFirstFileExW(PCWSTR(wide(file).as_ptr()), FindExInfoBasic, (&raw mut about).cast(), FindExSearchNameMatch, None, Default::default());
        let _ = FindClose(search.ok()?);
    }
    let both = |high: u32, low: u32| u64::from(high) << 32 | u64::from(low);
    let time = both(about.ftLastWriteTime.dwHighDateTime, about.ftLastWriteTime.dwLowDateTime);
    Some((both(about.nFileSizeHigh, about.nFileSizeLow), time.checked_sub(SINCE_1601)?))
}

/// The picture of this file, or else the plain one
fn picture(file: &Path) -> Option<PathBuf> {
    let home = home()?;
    let own = file.to_str().zip(listed(file)).map(|(path, (size, ticks))| home.join(FOLDER).join(name(path, size, ticks)));
    own.into_iter().chain([home.join(PLAIN)]).find(|p| p.is_file())
}

unsafe fn path_from(text: &PCWSTR) -> PathBuf {
    if text.is_null() { PathBuf::new() } else { OsString::from_wide(text.as_wide()).into() }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

#[implement(IExtractIconW, IPersistFile)]
struct Icon {
    class: GUID,
    file: Mutex<PathBuf>,
    _in_use: Use,
}

impl IExtractIconW_Impl for Icon_Impl {
    fn GetIconLocation(&self, _: u32, place: PWSTR, most: u32, index: *mut i32, flags: *mut u32) -> Result<()> {
        let path = wide(&picture(&self.file.lock().map_err(|_| Error::from(E_FAIL))?).ok_or(Error::from_hresult(S_FALSE))?);
        if path.len() > most as usize || path.len() > MAX_PATH as usize {
            return Err(S_FALSE.into());
        }
        // SAFETY: there is room for `most` characters, and Explorer passes both pointers
        unsafe {
            std::ptr::copy_nonoverlapping(path.as_ptr(), place.0, path.len());
            index.write(0);
            flags.write(GIL_PERINSTANCE);
        }
        Ok(())
    }

    /// Windows reads the picture itself
    fn Extract(&self, _: &PCWSTR, _: u32, _: *mut HICON, _: *mut HICON, _: u32) -> Result<()> {
        Err(S_FALSE.into())
    }
}

impl IPersist_Impl for Icon_Impl {
    fn GetClassID(&self) -> Result<GUID> {
        Ok(self.class)
    }
}

impl IPersistFile_Impl for Icon_Impl {
    fn IsDirty(&self) -> HRESULT {
        S_FALSE
    }

    fn Load(&self, name: &PCWSTR, _: STGM) -> Result<()> {
        // SAFETY: Explorer passes a text that ends with a zero
        *self.file.lock().map_err(|_| Error::from(E_FAIL))? = unsafe { path_from(name) };
        Ok(())
    }

    fn Save(&self, _: &PCWSTR, _: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn SaveCompleted(&self, _: &PCWSTR) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetCurFile(&self) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }
}

#[implement(IClassFactory)]
struct Factory {
    class: GUID,
    _in_use: Use,
}

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<IUnknown>, interface: *const GUID, object: *mut *mut c_void) -> Result<()> {
        if !outer.is_null() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let made: IUnknown = Icon { class: self.class, file: Mutex::default(), _in_use: Use::new() }.into();
        // SAFETY: the caller passes both pointers
        unsafe { made.query(interface, object).ok() }
    }

    fn LockServer(&self, is_locked: BOOL) -> Result<()> {
        IN_USE.fetch_add(if is_locked.as_bool() { 1 } else { -1 }, Ordering::SeqCst);
        Ok(())
    }
}

#[no_mangle]
extern "system" fn DllMain(module: HINSTANCE, reason: u32, _: *mut c_void) -> BOOL {
    if reason == 1 {
        MODULE.store(module.0 as isize, Ordering::SeqCst);
    }
    true.into()
}

/// # Safety
/// Called by Windows with valid pointers
#[no_mangle]
unsafe extern "system" fn DllGetClassObject(class: *const GUID, interface: *const GUID, object: *mut *mut c_void) -> HRESULT {
    if !ICONS.contains(&*class) {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let factory: IClassFactory = Factory { class: *class, _in_use: Use::new() }.into();
    factory.query(interface, object)
}

#[no_mangle]
extern "system" fn DllCanUnloadNow() -> HRESULT {
    if IN_USE.load(Ordering::SeqCst) == 0 { S_OK } else { S_FALSE }
}
