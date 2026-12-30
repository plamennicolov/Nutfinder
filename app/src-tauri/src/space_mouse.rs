//! 3D mice (3Dconnexion SpaceMouse and its relatives). Windows delivers their raw movement to any program that asks for
//! it, so this needs neither 3Dconnexion's software nor its toolkit, and also works while that software is running.
//! Each movement goes to the page as a "space-mouse" event; the page decides what it means for the 3D view.
//!
//! The wheels of Logitech's better mice report much finer movement than a notch. Logitech's software passes it on only to
//! programs it knows, and gives all others whole notches. The reports themselves reach every program that listens, so
//! they are read here in the same way.
//!
//! Two fingers that move on a touchpad reach the page as turns of a wheel, although they mean something else there. So the
//! page is told while fingers are on a touchpad. Where they are does not matter, and is not read.

use serde::Serialize;

/// Reading of a cap pushed as far as it goes. Some models go a little further.
const FULL: f32 = 350.0;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    /// Push along and turn around the device's own axes: right, towards the user, down. About -1 to 1 each.
    Move([f32; 6]),
    /// Buttons that are held down, one bit each
    Buttons(u32),
    /// Fine movement of a Logitech wheel, in the mouse's own small steps. Up is positive.
    Wheel(i16),
    /// There are fingers on the touchpad. Always true
    Touchpad(bool),
}

/// "HID++", Logitech's own kind of report: a long one, from the wheel's movement event, with its fine steps switched on
fn wheel(report: &[u8]) -> Option<Input> {
    match report {
        [0x11, _device, _feature, 0x00, state, high, low, rest @ ..]
            if state & 0xF0 == 0x10 && state & 0x0F != 0 && rest.iter().all(|b| *b == 0) =>
        {
            let steps = i16::from_be_bytes([*high, *low]);
            (steps != 0 && steps.abs() < 1000).then_some(Input::Wheel(steps))
        }
        _ => None,
    }
}

/// Older models send pushing and turning as two reports, newer ones as a single one.
#[derive(Default)]
pub struct Decoder {
    axes: [f32; 6],
    two_reports: bool,
}

impl Decoder {
    pub fn read(&mut self, report: &[u8]) -> Option<Input> {
        let (&id, data) = report.split_first()?;
        let mut fill = |from: usize, count: usize| {
            for (axis, bytes) in self.axes[from..from + count]
                .iter_mut()
                .zip(data.as_chunks::<2>().0)
            {
                *axis =
                    (f32::from(i16::from_le_bytes(*bytes)) / FULL).clamp(-1.5, 1.5);
            }
        };
        match id {
            // Windows may pad a short report with zeros, which must not be taken for "not turning"
            1 if data.len() >= 12 && !self.two_reports => fill(0, 6),
            1 if data.len() >= 6 => fill(0, 3),
            2 if data.len() >= 6 => {
                self.two_reports = true;
                fill(3, 3);
            }
            3 => {
                let bits = data
                    .iter()
                    .take(4)
                    .enumerate()
                    .fold(0, |sum, (i, b)| sum | u32::from(*b) << (8 * i));
                return Some(Input::Buttons(bits));
            }
            _ => return None,
        }
        Some(Input::Move(self.axes))
    }
}

#[cfg(windows)]
pub use raw_input::{connected, listen};

#[cfg(not(windows))]
pub fn listen(_: impl FnMut(Input) + 'static + Send) {}

#[cfg(not(windows))]
pub fn connected() -> bool {
    false
}

#[cfg(windows)]
mod raw_input {
    use super::{wheel, Decoder, Input};
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::mem::{offset_of, size_of, zeroed};
    use std::ptr::{null, null_mut};
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::{
        GetRawInputData, GetRawInputDeviceInfoW, GetRawInputDeviceList, RegisterRawInputDevices,
        HRAWINPUT, RAWHID, RAWINPUT, RAWINPUTDEVICE, RAWINPUTDEVICELIST, RAWINPUTHEADER,
        RIDEV_INPUTSINK, RIDI_DEVICEINFO, RID_DEVICE_INFO, RID_INPUT, RIM_TYPEHID,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetAncestor, GetCursorPos,
        GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, RegisterClassW,
        WindowFromPoint, GA_ROOT, HWND_MESSAGE, MSG, WM_INPUT, WNDCLASSW,
    };

    const GENERIC_DESKTOP: u16 = 1;
    const MULTI_AXIS_CONTROLLER: u16 = 8;
    const DIGITIZER: u16 = 13;
    const TOUCHPAD: u16 = 5;
    /// A touchpad reports over a hundred times a second. See PAUSE in app/src/fingers.js, which is longer
    const TOUCHPAD_PAUSE: Duration = Duration::from_millis(40);
    const LOGITECH: u32 = 0x046D;
    /// Where Logitech's long reports arrive: over Bluetooth or a cable, and through its small USB receivers
    const LOGITECH_REPORTS: [(u16, u16); 2] = [(0xFF43, 0x0202), (0xFF00, 0x0002)];

    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Logitech,
        Touchpad,
        Other,
    }

    struct Listener {
        decoder: Decoder,
        moving: bool,
        kinds: HashMap<isize, Kind>, // of the devices
        touched: Option<Instant>,    // when the page was last told
        send: Box<dyn FnMut(Input)>,
    }

    thread_local! {
        static LISTENER: RefCell<Option<Listener>> = const { RefCell::new(None) };
    }

    /// Calls `send` for every movement while a window of this program is in front.
    pub fn listen(send: impl FnMut(Input) + 'static + Send) {
        std::thread::spawn(move || {
            LISTENER.set(Some(Listener {
                decoder: Decoder::default(),
                moving: false,
                kinds: HashMap::new(),
                touched: None,
                send: Box::new(send),
            }));
            unsafe { receive() }
        });
    }

    /// A hidden window of its own takes the messages, because the web view has the keyboard focus of the main window.
    unsafe fn receive() {
        let class: Vec<u16> = "NutfinderSpaceMouse\0".encode_utf16().collect();
        let instance = GetModuleHandleW(null());
        let description = WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        RegisterClassW(&description);
        let window = CreateWindowExW(
            0,
            class.as_ptr(),
            null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            null_mut(),
            instance,
            null(),
        );
        if window.is_null() {
            return;
        }
        let register = |page: u16, usage: u16| {
            let device = RAWINPUTDEVICE {
                usUsagePage: page,
                usUsage: usage,
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: window,
            };
            RegisterRawInputDevices(&device, 1, size_of::<RAWINPUTDEVICE>() as u32);
        };
        register(GENERIC_DESKTOP, MULTI_AXIS_CONTROLLER);
        register(DIGITIZER, TOUCHPAD);
        for (page, usage) in LOGITECH_REPORTS {
            register(page, usage);
        }
        let mut message: MSG = zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&message);
        }
    }

    unsafe extern "system" fn on_message(
        window: HWND,
        message: u32,
        w: WPARAM,
        l: LPARAM,
    ) -> LRESULT {
        if message == WM_INPUT {
            let (device, reports) = read_reports(l as HRAWINPUT);
            LISTENER.with_borrow_mut(|listener| {
                if let Some(listener) = listener {
                    for report in reports {
                        listener.handle(device, &report);
                    }
                }
            });
        }
        DefWindowProcW(window, message, w, l)
    }

    impl Listener {
        fn handle(&mut self, device: HANDLE, report: &[u8]) {
            let kind = *self.kinds.entry(device as isize).or_insert_with(|| match hid_info(device) {
                Some((LOGITECH, 0xFF00.., _)) => Kind::Logitech,
                Some((_, DIGITIZER, TOUCHPAD)) => Kind::Touchpad,
                _ => Kind::Other,
            });
            if kind == Kind::Touchpad {
                if self.touched.is_none_or(|t| t.elapsed() >= TOUCHPAD_PAUSE) && under_pointer() {
                    self.touched = Some(Instant::now());
                    (self.send)(Input::Touchpad(true));
                }
                return;
            }
            if kind == Kind::Logitech {
                if let Some(input) = wheel(report).filter(|_| under_pointer()) {
                    (self.send)(input);
                }
                return;
            }
            let Some(mut input) = self.decoder.read(report) else {
                return;
            };
            if !in_front() {
                if !self.moving {
                    return;
                }
                input = Input::Move([0.0; 6]); // the user went to another program: stop
            }
            if let Input::Move(axes) = &input {
                self.moving = axes.iter().any(|a| *a != 0.0);
            }
            (self.send)(input);
        }
    }

    unsafe fn read_reports(handle: HRAWINPUT) -> (HANDLE, Vec<Vec<u8>>) {
        let header = size_of::<RAWINPUTHEADER>() as u32;
        let mut size = 0;
        GetRawInputData(handle, RID_INPUT, null_mut(), &mut size, header);
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)]; // u64: Windows wants it aligned
        let got = GetRawInputData(
            handle,
            RID_INPUT,
            buffer.as_mut_ptr().cast::<c_void>(),
            &mut size,
            header,
        );
        let start = offset_of!(RAWINPUT, data) + offset_of!(RAWHID, bRawData);
        if got == u32::MAX || (got as usize) < start {
            return (null_mut(), Vec::new());
        }
        let base = buffer.as_ptr().cast::<u8>();
        let about = &*base.cast::<RAWINPUTHEADER>();
        if about.dwType != RIM_TYPEHID {
            return (null_mut(), Vec::new());
        }
        let hid = base.add(offset_of!(RAWINPUT, data)).cast::<RAWHID>();
        let (length, count) = ((*hid).dwSizeHid as usize, (*hid).dwCount as usize);
        if length == 0 || start + length * count > got as usize {
            return (null_mut(), Vec::new());
        }
        let reports = std::slice::from_raw_parts(base.add(start), length * count)
            .chunks(length)
            .map(<[u8]>::to_vec)
            .collect();
        (about.hDevice, reports)
    }

    fn in_front() -> bool {
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut process) };
        process == std::process::id()
    }

    /// The wheel turns what the pointer is over, whether or not that window is in front
    fn under_pointer() -> bool {
        let (mut process, mut at) = (0, POINT { x: 0, y: 0 });
        unsafe {
            GetCursorPos(&mut at);
            GetWindowThreadProcessId(GetAncestor(WindowFromPoint(at), GA_ROOT), &mut process);
        }
        process == std::process::id()
    }

    /// Maker, usage page and usage
    fn hid_info(device: HANDLE) -> Option<(u32, u16, u16)> {
        unsafe {
            let mut info: RID_DEVICE_INFO = zeroed();
            let mut size = size_of::<RID_DEVICE_INFO>() as u32;
            info.cbSize = size;
            let pointer = (&raw mut info).cast::<c_void>();
            let got = GetRawInputDeviceInfoW(device, RIDI_DEVICEINFO, pointer, &mut size);
            let hid = info.Anonymous.hid;
            (got != u32::MAX && got != 0 && info.dwType == RIM_TYPEHID)
                .then_some((hid.dwVendorId, hid.usUsagePage, hid.usUsage))
        }
    }

    pub fn connected() -> bool {
        unsafe {
            let each = size_of::<RAWINPUTDEVICELIST>() as u32;
            let mut count = 0;
            GetRawInputDeviceList(null_mut(), &mut count, each);
            let mut devices: Vec<RAWINPUTDEVICELIST> = vec![zeroed(); count as usize + 8];
            count = devices.len() as u32;
            let got = GetRawInputDeviceList(devices.as_mut_ptr(), &mut count, each);
            if got == u32::MAX {
                return false;
            }
            devices.iter().take(got as usize).filter_map(|d| hid_info(d.hDevice)).any(
                |(_, page, usage)| page == GENERIC_DESKTOP && usage == MULTI_AXIS_CONTROLLER,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{wheel, Decoder, Input};

    fn report(id: u8, values: &[i16], padding: usize) -> Vec<u8> {
        let mut out = vec![id];
        out.extend(values.iter().flat_map(|v| v.to_le_bytes()));
        out.extend(vec![0; padding]);
        out
    }

    #[test]
    fn two_reports_are_joined() {
        let mut d = Decoder::default();
        assert_eq!(
            d.read(&report(1, &[350, 0, -350], 0)),
            Some(Input::Move([1.0, 0.0, -1.0, 0.0, 0.0, 0.0]))
        );
        assert_eq!(
            d.read(&report(2, &[0, 175, 0], 0)),
            Some(Input::Move([1.0, 0.0, -1.0, 0.0, 0.5, 0.0]))
        );
        assert_eq!(
            d.read(&report(1, &[0, 0, 0], 6)),
            Some(Input::Move([0.0, 0.0, 0.0, 0.0, 0.5, 0.0]))
        );
    }

    #[test]
    fn one_report_with_all_axes() {
        let mut d = Decoder::default();
        let all = report(1, &[350, 0, 0, 0, 0, -350], 0);
        assert_eq!(
            d.read(&all),
            Some(Input::Move([1.0, 0.0, 0.0, 0.0, 0.0, -1.0]))
        );
    }

    #[test]
    fn buttons_and_unknown_reports() {
        let mut d = Decoder::default();
        assert_eq!(d.read(&[3, 2, 0]), Some(Input::Buttons(2)));
        assert_eq!(d.read(&[23, 80]), None);
        assert_eq!(d.read(&[1, 0]), None);
        assert_eq!(d.read(&[]), None);
    }

    #[test]
    fn fine_wheel_of_a_logitech_mouse() {
        let read = |bytes: &[u8]| wheel(&[bytes, &[0; 13]].concat());
        assert_eq!(read(&[0x11, 0xFF, 0x12, 0, 0x11, 0xFF, 0xFD]), Some(Input::Wheel(-3)));
        assert_eq!(read(&[0x11, 0xFF, 0x12, 0, 0x11, 0, 12]), Some(Input::Wheel(12)));
        // Whole notches come through Windows as well, and the others are about buttons
        assert_eq!(read(&[0x11, 0xFF, 0x12, 0, 0x01, 0, 1]), None);
        assert_eq!(read(&[0x11, 0xFF, 0x0D, 0, 0, 0x53, 0]), None);
        assert_eq!(read(&[0x11, 0xFF, 0x0D, 0x20, 0, 0x50, 1]), None);
        assert_eq!(wheel(&[0x11, 0xFF]), None);
    }
}
