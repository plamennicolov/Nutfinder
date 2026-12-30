//! Pictures: the ones stored in files, and the WebP files for the gallery.

use std::io::Read;

use image::{ImageFormat, RgbaImage};
use libwebp_sys as webp;

use crate::fusion::Package;

/// Marks the beginning of a section in a SolidWorks file
const SECTION: &[u8] = b"\x14\x00\x06\x00\x08\x00";
/// Bytes one unpacked section may have
const MOST: usize = 200 << 20;
/// Bytes at the beginning of a BLEND file that are searched for its picture
const BLEND_START: u64 = 1 << 20;

/// `side`: the longest side the picture may have. It only gets smaller
pub fn smaller(picture: RgbaImage, side: u32) -> RgbaImage {
    let (w, h) = picture.dimensions();
    if w.max(h) <= side {
        return picture;
    }
    let scaled = |v: u32| ((f64::from(v) * f64::from(side) / f64::from(w.max(h))).round() as u32).max(1);
    image::imageops::resize(&picture, scaled(w), scaled(h), image::imageops::FilterType::CatmullRom)
}

/// A WebP file
pub fn webp(pixels: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    encoded(pixels, width, height, 88.0)
}

/// A WebP file, turned counter-clockwise. The result is not made again from the CAD file, so it loses little
pub fn turned(data: &[u8], quarters: usize) -> Result<Vec<u8>, String> {
    let (mut width, mut height) = (0, 0);
    // SAFETY: the decoder gets the length of the data. Its result has 4 bytes for each point, and is freed once
    let picture = unsafe {
        let found = webp::WebPDecodeRGBA(data.as_ptr(), data.len(), &mut width, &mut height);
        if found.is_null() {
            return Err("The picture could not be read".into());
        }
        let pixels = std::slice::from_raw_parts(found, 4 * width as usize * height as usize).to_vec();
        webp::WebPFree(found.cast());
        RgbaImage::from_raw(width as u32, height as u32, pixels).ok_or("The picture could not be read")?
    };
    let picture = match quarters % 4 {
        1 => image::imageops::rotate270(&picture),
        2 => image::imageops::rotate180(&picture),
        3 => image::imageops::rotate90(&picture),
        _ => picture,
    };
    encoded(&picture, picture.width(), picture.height(), 95.0)
}

fn encoded(pixels: &[u8], width: u32, height: u32, quality: f32) -> Result<Vec<u8>, String> {
    let failed = || "The picture could not be written".to_string();
    if pixels.len() as u64 != 4 * u64::from(width) * u64::from(height) {
        return Err(failed());
    }
    let mut config = webp::WebPConfig::new().map_err(|()| failed())?;
    (config.quality, config.method) = (quality, 2);
    let mut picture = webp::WebPPicture::new().map_err(|()| failed())?;
    (picture.width, picture.height, picture.use_argb) = (width as i32, height as i32, 0);
    let mut out = Vec::new();
    // SAFETY: the pixels have the size that was given; the writer gets `out`, which lives until the end; and the picture
    // is freed once, after its last use
    unsafe {
        extern "C" fn write(data: *const u8, size: usize, picture: *const webp::WebPPicture) -> i32 {
            unsafe { (*(*picture).custom_ptr.cast::<Vec<u8>>()).extend(std::slice::from_raw_parts(data, size)) };
            1
        }
        picture.writer = Some(write);
        picture.custom_ptr = (&raw mut out).cast();
        let fine = webp::WebPPictureImportRGBA(&mut picture, pixels.as_ptr(), 4 * width as i32) != 0
            && webp::WebPEncode(&config, &mut picture) != 0;
        webp::WebPPictureFree(&mut picture);
        if fine { Ok(out) } else { Err(failed()) }
    }
}

/// The picture that SolidWorks, Fusion, FreeCAD, SolidCraft or a slicer stored inside a file. Formats without public documentation
/// are read carefully: anything unexpected means "no picture", never a guess
pub fn stored(data: &[u8], ext: &str) -> Option<RgbaImage> {
    match ext {
        "sldprt" | "sldasm" | "slddrw" | "sldblk" => solidworks(data),
        "f3d" | "f3z" => fusion(data),
        "fcstd" => png(&Package::new(data).ok()?.read("thumbnails/Thumbnail.png").ok()?),
        "sc" | "scprt" | "scasm" | "solidcraft" => png(&Package::new(data).ok()?.read("cache/thumbnail.png").ok()?),
        "3mf" => sliced(data),
        "blend" => blender(data),
        _ => None,
    }
}

pub fn png(data: &[u8]) -> Option<RgbaImage> {
    Some(image::load_from_memory_with_format(data, ImageFormat::Png).ok()?.into_rgba8())
}

fn number(data: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(*data.get(at..)?.first_chunk()?) as usize)
}

/// Files since 2015 are a row of packed sections, each with a name. Each byte of a name is turned by a few bits
fn solidworks(data: &[u8]) -> Option<RgbaImage> {
    let turn = u32::from(data.get(7)? & 7);
    let mut old = None;
    for at in memchr::memmem::find_iter(data, SECTION) {
        let Some((packed, full, length)) =
            number(data, at + 14).zip(number(data, at + 18)).zip(number(data, at + 22)).map(|((a, b), c)| (a, b, c))
        else { break };
        let start = at + 26 + length;
        if length == 0 || length >= 500 || packed == 0 || full > MOST {
            continue;
        }
        let Some(body) = data.get(start..start + packed) else { continue };
        let name: Vec<u8> = data[at + 26..start].iter().map(|b| b.rotate_left(turn)).collect();
        if name != b"PreviewPNG" && name != b"Preview" {
            continue;
        }
        let mut out = Vec::new();
        // The directory at the end uses the same mark, so this can be something else
        if flate2::read::DeflateDecoder::new(body).take(MOST as u64).read_to_end(&mut out).is_err() || out.len() != full {
            continue;
        }
        if name == b"PreviewPNG" {
            return png(&out);
        }
        old = Some(out);
    }
    bitmap(&old?)
}

/// A Windows bitmap without its file header, after four bytes with its length. Only blocks still need it
fn bitmap(body: &[u8]) -> Option<RgbaImage> {
    let (head, bits, compression, used) = (number(body, 4)?, number(body, 18)? & 0xffff, number(body, 20)?, number(body, 36)?);
    let colors = match bits {
        ..=8 if used == 0 => 1 << bits,
        ..=8 => used,
        _ => used + if compression == 3 { 3 } else { 0 },
    };
    let mut file = b"BM".to_vec();
    for n in [14 + body.len() - 4, 0, 14 + head + 4 * colors] {
        file.extend((n as u32).to_le_bytes());
    }
    file.extend(&body[4..]);
    Some(image::load_from_memory_with_format(&file, ImageFormat::Bmp).ok()?.into_rgba8())
}

/// An F3D is a ZIP file. An F3Z is a ZIP file with several F3D files and the name of the main one
fn fusion(data: &[u8]) -> Option<RgbaImage> {
    let mut package = Package::new(data).ok()?;
    let inner: Vec<String> = package.names.iter().filter(|n| n.to_lowercase().ends_with(".f3d")).cloned().collect();
    if let Some(first) = inner.first() {
        let manifest: Option<serde_json::Value> =
            package.read("Manifest.json").ok().and_then(|text| serde_json::from_slice(&text).ok());
        let root = manifest.as_ref().and_then(|m| m["root"].as_str()).filter(|r| inner.iter().any(|n| n == r));
        let design = package.read(root.unwrap_or(first)).ok()?;
        return fusion(&design);
    }
    let name = ["/previews/big.png", "/previews/small.png"].iter()
        .find_map(|wanted| package.names.iter().find(|n| format!("/{}", n.to_lowercase()).ends_with(wanted)))?.clone();
    png(&package.read(&name).ok()?)
}

/// The preview that a slicer saved in a 3MF file, for files that hold only print instructions and no geometry
fn sliced(data: &[u8]) -> Option<RgbaImage> {
    let mut package = Package::new(data).ok()?;
    let names: Vec<String> = package.names.iter().filter(|n| n.to_lowercase().ends_with(".png")).cloned().collect();
    let found = names.iter().filter_map(|n| Some((n.to_lowercase().contains("plate_1.png"), package.read(n).ok()?)));
    png(&found.max_by_key(|(first, picture)| (*first, picture.len()))?.1)
}

/// The small picture that Blender saves at the beginning of a file
fn blender(start: &[u8]) -> Option<RgbaImage> {
    let mut data = Vec::new();
    // A file that is cut off still gives its beginning
    let _ = if start.starts_with(b"\x28\xb5\x2f\xfd") {
        let mut start = start;
        ruzstd::decoding::StreamingDecoder::new(&mut start).ok()?.take(BLEND_START).read_to_end(&mut data)
    } else if start.starts_with(b"\x1f\x8b") {
        flate2::read::GzDecoder::new(start).take(BLEND_START).read_to_end(&mut data)
    } else {
        data.extend(start);
        Ok(0)
    };
    if !data.starts_with(b"BLENDER") {
        return None;
    }
    // Since 5.0 the header starts with its own length
    let own = data.get(7..9).and_then(|n| std::str::from_utf8(n).ok()?.parse::<usize>().ok());
    let big = own.is_none() && data.get(8) == Some(&b'V');
    let pointer = if data.get(7) == Some(&b'_') { 4 } else { 8 };
    let int = |at: usize| -> Option<i32> {
        let bytes = *data.get(at..)?.first_chunk()?;
        Some(if big { i32::from_be_bytes(bytes) } else { i32::from_le_bytes(bytes) })
    };
    let mut at = own.unwrap_or(12);
    for _ in 0..50 {
        let (size, head) = match own {
            Some(_) => (i64::from_le_bytes(*data.get(at + 16..)?.first_chunk()?), 32),
            None => (i64::from(int(at + 4)?), 16 + pointer),
        };
        let (code, size) = (data.get(at..at + 4)?, usize::try_from(size).ok()?);
        at += head;
        match code {
            b"TEST" => {
                let (w, h) = (u32::try_from(int(at)?).ok()?, u32::try_from(int(at + 4)?).ok()?);
                let bytes = 4 * w.min(1025) as usize * h.min(1025) as usize;
                if !(1..=1024).contains(&w) || !(1..=1024).contains(&h) || size < 8 + bytes {
                    return None;
                }
                let picture = RgbaImage::from_raw(w, h, data.get(at + 8..at + 8 + bytes)?.to_vec())?;
                return Some(image::imageops::flip_vertical(&picture));
            }
            b"ENDB" => return None,
            _ => at = at.checked_add(size)?,
        }
    }
    None
}
