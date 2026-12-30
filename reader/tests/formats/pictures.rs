//! Pictures that are stored in SolidWorks, Fusion and BLEND files, and BLEND files as models

use std::io::Cursor;

use image::RgbaImage;
use ruzstd::encoding::{compress_to_vec, CompressionLevel};
use serde_json::json;

use crate::support::{png, solidworks, tree, zip, Folder, Mesh, Reader};

const RED: [u8; 3] = [255, 0, 0];

/// The thumbnail of a file that has only a picture
fn stored(name: &str, data: impl AsRef<[u8]>) -> Option<RgbaImage> {
    let found = Reader::new().show(name, data).ok()?;
    assert_eq!(found.facts["picture_only"], true);
    Some(found.seen())
}

#[test]
fn solidworks_picture() {
    let data = solidworks(&[("Other", b"x"), ("PreviewPNG", &png(64, 64, RED))]);
    assert_eq!(stored("a.sldprt", data).unwrap().dimensions(), (64, 64));
    // A bitmap without the 14 bytes at the beginning of a file
    let grey = image::GrayImage::from_fn(30, 20, |x, y| image::Luma([(7 * x + 3 * y) as u8]));
    let mut file = Cursor::new(Vec::new());
    grey.write_to(&mut file, image::ImageFormat::Bmp).unwrap();
    let bitmap = &file.get_ref()[14..];
    let preview = [&(bitmap.len() as u32).to_le_bytes(), bitmap].concat();
    assert_eq!(stored("a.sldblk", solidworks(&[("Preview", &preview)])).unwrap().dimensions(), (30, 20));
    assert!(stored("a.sldprt", solidworks(&[("Other", b"x")])).is_none());
    assert!(stored("a.sldprt", "").is_none());
}

/// With the Zstandard compression that Fusion uses
fn f3d(picture: &[u8]) -> Vec<u8> {
    let (packed, name) = (compress_to_vec(picture, CompressionLevel::Fastest), b"Design 1/Previews/small.png");
    let mut sum = flate2::Crc::new();
    sum.update(picture);
    let short = |values: &[u16]| values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let long = |values: &[u32]| values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let fields = [short(&[0, 93, 0, 0]), long(&[sum.sum(), packed.len() as u32, picture.len() as u32]),
        short(&[name.len() as u16, 0])].concat();
    let local = [b"PK\x03\x04", &short(&[63])[..], &fields, name, &packed].concat();
    let entry = [b"PK\x01\x02", &short(&[63, 63])[..], &fields, &[0; 14], name].concat();
    let end = [short(&[0, 0, 1, 1]), long(&[entry.len() as u32, local.len() as u32]), short(&[0])].concat();
    [&local, &entry, &b"PK\x05\x06"[..], &end].concat()
}

#[test]
fn fusion_picture_is_that_of_the_main_design() {
    let (small, large) = (f3d(&png(32, 32, RED)), f3d(&png(48, 48, RED)));
    assert_eq!(stored("a.f3d", &small).unwrap().dimensions(), (32, 32));
    let both = zip(&[("a.f3d", &small), ("b.f3d", &large), ("Manifest.json", br#"{"root": "b.f3d"}"#)]);
    assert_eq!(stored("a.f3z", both).unwrap().dimensions(), (48, 48));
    assert!(stored("a.f3d", b"PK\x03\x04 broken").is_none());
}

/// A file with a picture of 2 x 2 pixels, as Blender 5 or older versions write it
fn blend(new: bool) -> Vec<u8> {
    let body = [2, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 255, 1, 0, 0, 255, 2, 0, 0, 255, 2, 0, 0, 255];
    let head = |code: &[u8], size: usize| if new {
        [code, &[0; 12], &(size as u64).to_le_bytes(), &1u64.to_le_bytes()].concat()
    } else {
        [code, &(size as u32).to_le_bytes(), &[0; 12], &1u32.to_le_bytes()].concat()
    };
    let start: &[u8] = if new { b"BLENDER17-01v0501" } else { b"BLENDER-v403" };
    [start, &head(b"REND", 8), &[0; 8], &head(b"TEST", body.len()), &body].concat()
}

#[test]
fn picture_stored_by_blender() {
    for data in [blend(false), blend(true), compress_to_vec(&blend(true)[..], CompressionLevel::Fastest)] {
        let picture = stored("a.blend", data).unwrap();
        assert_eq!(picture.dimensions(), (2, 2));
        assert!(picture.get_pixel(0, 0).0[0] < 8);
    }
}

#[test]
fn blender_reads_a_copy() {
    let folder = Folder::new();
    let mut reader = Reader::with(folder.file("answer.glb", Mesh::block([10.0, 20.0, 30.0]).glb()).to_str().unwrap());
    let (good, broken) = (reader.folder.file("in/a.blend", blend(false)), reader.folder.file("in/b.blend", "broken"));
    let before = tree(&reader.folder.path("in"));
    let all = json!({"picture": true, "model": true});
    let found = reader.read(&good, all.clone()).unwrap();
    assert_eq!((found.size(), &found.facts["unit"]), ([10.0, 20.0, 30.0], &json!("mm")));
    assert_eq!(found.number("volume"), 6000.0);
    assert!(found.model.starts_with(b"glTF") && found.seen().dimensions() == (768, 768));
    assert!(reader.read(&broken, all).unwrap_err().contains("not a blend file"));
    assert_eq!(tree(&reader.folder.path("in")), before);
}

#[test]
fn without_blender_the_stored_picture_is_shown() {
    let found = Reader::new().show("a.blend", blend(true)).unwrap();
    assert_eq!(found.facts, json!({"picture_only": true, "reason": "Blender is not installed"}));
    assert!(found.model.is_empty());
}
