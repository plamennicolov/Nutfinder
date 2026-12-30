//! Asks the library for an icon as Explorer does: ask <library> <file>. Nothing has to be registered for this
#[cfg(windows)]
fn main() {
    use windows::Win32::System::Com::{IClassFactory, IPersistFile, STGM_READ};
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::Win32::UI::Shell::IExtractIconW;
    use windows_core::{s, Interface, GUID, HRESULT, HSTRING};
    type Get = unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut std::ffi::c_void) -> HRESULT;
    let mut given = std::env::args().skip(1);
    let (library, file) = (HSTRING::from(given.next().unwrap()), HSTRING::from(given.next().unwrap()));
    unsafe {
        let get: Get = std::mem::transmute(GetProcAddress(LoadLibraryW(&library).unwrap(), s!("DllGetClassObject")).unwrap());
        let mut made = std::ptr::null_mut();
        get(&GUID::from_u128(0x8a3f6c10_52d4_4e0b_9b0e_2f7d1c64e5a1), &IClassFactory::IID, &mut made).ok().unwrap();
        let icon: IExtractIconW = IClassFactory::from_raw(made).CreateInstance(None).unwrap();
        icon.cast::<IPersistFile>().unwrap().Load(&file, STGM_READ).unwrap();
        let (mut place, mut index, mut flags) = ([0u16; 260], 0, 0);
        let result = icon.GetIconLocation(0, &mut place, &mut index, &mut flags);
        println!("{result:?} {}", String::from_utf16_lossy(&place).trim_end_matches('\0'));
    }
}
#[cfg(not(windows))]
fn main() {}
