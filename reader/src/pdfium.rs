//! PDF files, drawn by PDFium, a library of its own next to the program: pdfium.dll, or libpdfium.so on Linux.

use std::cell::Cell;
use std::ffi::{c_char, c_double, c_float, c_int, c_uint, c_ulong, c_ushort, c_void};
use std::path::PathBuf;
use std::ptr::null;
use std::sync::OnceLock;

use image::RgbaImage;
use libloading::Library;

const POINT: f64 = 25.4 / 72.0; // millimetres
/// In one picture
const MOST_PIXELS: f64 = 24e6;
/// Pages that are read for the search
const READ: usize = 5;
/// Letters kept for the search
const TEXT: usize = 4000;
/// Letters of a page that are asked which way up they are
const ASKED: c_int = 3000;

const PASSWORD: c_ulong = 4;
const ANNOTATIONS: c_int = 0x01;
const RED_FIRST: c_int = 0x10;
const FOUR_BYTES: c_int = 3; // the last of them is not used

type Handle = *mut c_void;

/// The functions of PDFium that are used, by their own names
macro_rules! functions {
    ($($name:ident: fn($($kind:ty),*) $(-> $out:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct Pdfium { $($name: unsafe extern "C" fn($($kind),*) $(-> $out)?,)* _library: Library }

        impl Pdfium {
            fn load(library: Library) -> Result<Self, libloading::Error> {
                // SAFETY: the types are those of PDFium's public headers, which do not change. The library stays loaded
                // as long as the functions, because they are kept together
                unsafe { Ok(Self { $($name: *library.get(stringify!($name).as_bytes())?,)* _library: library }) }
            }
        }
    };
}

functions! {
    FPDF_InitLibrary: fn();
    FPDF_GetLastError: fn() -> c_ulong;
    FPDF_LoadMemDocument64: fn(*const c_void, usize, *const c_char) -> Handle;
    FPDF_CloseDocument: fn(Handle);
    FPDF_GetPageCount: fn(Handle) -> c_int;
    FPDF_GetPageSizeByIndex: fn(Handle, c_int, *mut c_double, *mut c_double) -> c_int;
    FPDF_LoadPage: fn(Handle, c_int) -> Handle;
    FPDF_ClosePage: fn(Handle);
    FPDFPage_GetRotation: fn(Handle) -> c_int;
    FPDFBitmap_CreateEx: fn(c_int, c_int, c_int, *mut c_void, c_int) -> Handle;
    FPDFBitmap_Destroy: fn(Handle);
    FPDF_RenderPageBitmap: fn(Handle, Handle, c_int, c_int, c_int, c_int, c_int, c_int);
    FPDFText_LoadPage: fn(Handle) -> Handle;
    FPDFText_ClosePage: fn(Handle);
    FPDFText_CountChars: fn(Handle) -> c_int;
    FPDFText_GetText: fn(Handle, c_int, c_int, *mut c_ushort) -> c_int;
    FPDFText_GetUnicode: fn(Handle, c_int) -> c_uint;
    FPDFText_GetCharAngle: fn(Handle, c_int) -> c_float;
}

fn pdfium() -> Result<&'static Pdfium, String> {
    static LOADED: OnceLock<Result<Pdfium, String>> = OnceLock::new();
    LOADED.get_or_init(|| {
        let own = || Some(std::env::current_exe().ok()?.with_file_name(libloading::library_filename("pdfium")));
        let path = std::env::var_os("NUTFINDER_PDFIUM").map(PathBuf::from).or_else(own).unwrap_or_default();
        // SAFETY: it is the library that comes with this program, given by its full path
        let library = unsafe { Library::new(path) };
        let pdfium = library.and_then(Pdfium::load).map_err(|e| format!("The PDF library could not be used: {e}"))?;
        // SAFETY: once, before anything else
        unsafe { (pdfium.FPDF_InitLibrary)() };
        Ok(pdfium)
    }).as_ref().map_err(Clone::clone)
}

/// PDFium must not be used from two threads at once, and the raw handles here keep these types in one thread
pub struct Document {
    pdfium: &'static Pdfium,
    handle: Handle,
    count: usize,
    _data: Vec<u8>, // PDFium reads from it as long as the document is open
}

impl Drop for Document {
    fn drop(&mut self) {
        // SAFETY: every Page borrows the document, so all of them are closed
        unsafe { (self.pdfium.FPDF_CloseDocument)(self.handle) }
    }
}

struct Page<'a> {
    document: &'a Document,
    handle: Handle,
    text: Cell<Handle>,
}

impl Drop for Page<'_> {
    fn drop(&mut self) {
        // SAFETY: both were opened by PDFium, and are closed once
        unsafe {
            if !self.text.get().is_null() {
                (self.document.pdfium.FPDFText_ClosePage)(self.text.get());
            }
            (self.document.pdfium.FPDF_ClosePage)(self.handle);
        }
    }
}

impl Document {
    pub fn new(data: Vec<u8>) -> Result<Self, String> {
        let pdfium = pdfium()?;
        // SAFETY: the data does not move while it is kept in the document
        let handle = unsafe { (pdfium.FPDF_LoadMemDocument64)(data.as_ptr().cast(), data.len(), null()) };
        if handle.is_null() {
            // SAFETY: always allowed
            return Err(match unsafe { (pdfium.FPDF_GetLastError)() } {
                PASSWORD => "This PDF is protected with a password",
                _ => "The PDF file could not be read",
            }.into());
        }
        let mut document = Self { pdfium, handle, count: 0, _data: data };
        // SAFETY: the document is open
        document.count = usize::try_from(unsafe { (pdfium.FPDF_GetPageCount)(handle) }).unwrap_or(0);
        if document.count == 0 { Err("The PDF file has no pages".into()) } else { Ok(document) }
    }

    pub fn count(&self) -> usize {
        self.count
    }

    /// Width and height in points, as shown on the screen
    fn size(&self, page: usize) -> Result<[f64; 2], String> {
        let (mut w, mut h) = (0.0, 0.0);
        // SAFETY: the document is open, and the numbers outlive the call
        let fine = page < self.count
            && unsafe { (self.pdfium.FPDF_GetPageSizeByIndex)(self.handle, page as c_int, &mut w, &mut h) } != 0;
        if fine && w > 0.0 && h > 0.0 { Ok([w, h]) } else { Err(format!("Page {} could not be read", page + 1)) }
    }

    /// The sizes of all pages in millimetres. An unreadable page is as large as the first
    pub fn pages(&self) -> Result<Vec<[f64; 2]>, String> {
        let first = self.size(0)?;
        let rounded = |v: f64| (v * POINT * 100.0).round() / 100.0;
        Ok((0..self.count).map(|i| self.size(i).unwrap_or(first).map(rounded)).collect())
    }

    fn open(&self, page: usize) -> Result<Page<'_>, String> {
        self.size(page)?;
        // SAFETY: there is such a page
        let handle = unsafe { (self.pdfium.FPDF_LoadPage)(self.handle, page as c_int) };
        if handle.is_null() {
            return Err(format!("Page {} could not be read", page + 1));
        }
        Ok(Page { document: self, handle, text: Cell::default() })
    }

    /// A picture of a part of a page. `area`: left, top, right and bottom, from 0 to 1. `width` in pixels
    pub fn draw(&self, page: usize, width: u32, area: [f64; 4]) -> Result<RgbaImage, String> {
        let [w, h] = self.size(page)?;
        let [left, top, right, bottom] = area;
        let (wide, high) = (((right - left) * w).max(1e-6), ((bottom - top) * h).max(1e-6));
        let scale = (f64::from(width) / wide).min((MOST_PIXELS / (wide * high)).sqrt());
        // The rest of the page lies outside the picture. A page is drawn as a whole number of pixels
        let whole = [w, h].map(|v| (v * scale).ceil().clamp(1.0, f64::from(1 << 30)));
        let start = [(left * w * scale).floor(), (top * h * scale).floor()];
        let size = [0, 1].map(|i| ([wide, high][i] * scale).round().clamp(1.0, whole[i]) as u32);
        let opened = self.open(page)?;
        let mut picture = RgbaImage::from_pixel(size[0], size[1], image::Rgba([255; 4]));
        // SAFETY: the bitmap uses the memory of the picture, which has four bytes for each pixel and lives longer
        unsafe {
            let (w, h) = (size[0] as c_int, size[1] as c_int);
            let bitmap = (self.pdfium.FPDFBitmap_CreateEx)(w, h, FOUR_BYTES, picture.as_mut_ptr().cast(), 4 * w);
            if bitmap.is_null() {
                return Err("The page could not be drawn".into());
            }
            (self.pdfium.FPDF_RenderPageBitmap)(bitmap, opened.handle, -start[0] as c_int, -start[1] as c_int,
                whole[0] as c_int, whole[1] as c_int, 0, ANNOTATIONS | RED_FIRST);
            (self.pdfium.FPDFBitmap_Destroy)(bitmap);
        }
        picture.pixels_mut().for_each(|p| p[3] = 255);
        Ok(picture)
    }

    fn first_pages(&self) -> impl Iterator<Item = Page<'_>> {
        (0..self.count.min(READ)).filter_map(|i| self.open(i).ok())
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        for page in self.first_pages() {
            out += " ";
            out += &page.text();
            if out.len() > 4 * TEXT {
                break;
            }
        }
        tidy(&out)
    }

    /// Quarter turns counter-clockwise that put most of the text upright. 0 if the text does not tell
    pub fn upright(&self) -> usize {
        let mut count = [0usize; 4];
        for page in self.first_pages() {
            let letters = page.letters();
            // SAFETY: the page is open, and has this many letters
            unsafe {
                let own = f64::from((self.pdfium.FPDFPage_GetRotation)(page.handle));
                for n in 0..letters.min(ASKED) {
                    let letter = char::from_u32((self.pdfium.FPDFText_GetUnicode)(page.text.get(), n));
                    let angle = f64::from((self.pdfium.FPDFText_GetCharAngle)(page.text.get(), n));
                    if letter.is_some_and(char::is_alphanumeric) && angle >= 0.0 {
                        let quarter = (angle.to_degrees() / 90.0 + own).round();
                        count[quarter.rem_euclid(4.0) as usize] += 1;
                    }
                }
            }
        }
        let best = (0..4).rev().max_by_key(|&i| count[i]).unwrap_or(0);
        if count[best] >= 10 && 10 * count[best] > 6 * count.iter().sum::<usize>() { best } else { 0 }
    }
}

impl Page<'_> {
    /// How many letters the page has. Afterwards the text is open, unless there are none
    fn letters(&self) -> c_int {
        let pdfium = self.document.pdfium;
        // SAFETY: the page is open
        unsafe {
            if self.text.get().is_null() {
                self.text.set((pdfium.FPDFText_LoadPage)(self.handle));
            }
            if self.text.get().is_null() { 0 } else { (pdfium.FPDFText_CountChars)(self.text.get()).max(0) }
        }
    }

    fn text(&self) -> String {
        let count = self.letters().min(8 * TEXT as c_int);
        if count == 0 {
            return String::new();
        }
        let mut out = vec![0; count as usize + 1];
        // SAFETY: the text is open, and there is room for the letters and a zero
        let written = unsafe {
            (self.document.pdfium.FPDFText_GetText)(self.text.get(), 0, count, out.as_mut_ptr())
        };
        out.truncate(usize::try_from(written - 1).unwrap_or(0));
        String::from_utf16_lossy(&out)
    }
}

/// One line without signs that cannot be shown
pub fn tidy(text: &str) -> String {
    let shown = text.replace(|c: char| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}' | '\u{fffd}'), " ");
    shown.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(TEXT).collect()
}
