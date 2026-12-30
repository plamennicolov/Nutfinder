//! Pictures of the models for Explorer, which shows them as the icons of the files if the owner wants that. They are made
//! from the thumbnails, in a folder of the app. The library in explorer/ looks them up there by their name; nothing is
//! written next to the CAD files, and the files are not even opened for this.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use image::codecs::ico::{IcoEncoder, IcoFrame};
use image::imageops::{crop_imm, resize, FilterType};
use image::{ExtendedColorType, ImageError, ImageResult, Rgba32FImage, RgbaImage};

use crate::error::Result;
use crate::library::{File, Library, Status};
use crate::safety::Guard;

#[path = "../../explorer/src/picture.rs"]
mod picture;
pub use picture::{FOLDER, PLAIN};

const SIDES: [u32; 7] = [256, 96, 64, 48, 32, 24, 16];
/// Of a pixel that belongs to the model
const SEEN: f32 = 0.1;

/// What the owner wants to see in Explorer
#[derive(Clone)]
pub struct Icons {
    /// Holds the folder of the pictures
    pub home: PathBuf,
    /// The endings of these files
    pub endings: BTreeSet<String>,
    /// Hears the paths of the files that look different now
    pub tell: fn(&[String]),
}

/// The picture of a model in all sizes that Explorer uses. The model fills it, so that it can be recognized when it is small
fn icon(thumbnail: &[u8]) -> ImageResult<Vec<u8>> {
    let mut whole = image::load_from_memory(thumbnail)?.to_rgba32f();
    let (mut left, mut top, mut right, mut bottom) = (whole.width(), whole.height(), 0, 0);
    for (x, y, p) in whole.enumerate_pixels_mut() {
        if p[3] > SEEN {
            (left, top, right, bottom) = (left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1));
        }
        for i in 0..3 {
            p[i] *= p[3]; // or the colour of what cannot be seen would show at the edges
        }
    }
    if right <= left {
        (left, top, right, bottom) = (0, 0, whole.width(), whole.height());
    }
    let model = crop_imm(&whole, left, top, right - left, bottom - top).to_image();
    let side = model.width().max(model.height());
    let mut square = Rgba32FImage::new(side, side);
    image::imageops::replace(&mut square, &model, ((side - model.width()) / 2).into(), ((side - model.height()) / 2).into());
    let frames = SIDES.map(|side| {
        let mut small = RgbaImage::new(side, side);
        for (to, p) in small.pixels_mut().zip(resize(&square, side, side, FilterType::CatmullRom).pixels()) {
            let opacity = p[3].clamp(0.0, 1.0);
            let color = |v: f32| if opacity > 0.0 { (v / opacity * 255.0).round().clamp(0.0, 255.0) as u8 } else { 0 };
            to.0 = [color(p[0]), color(p[1]), color(p[2]), (opacity * 255.0).round() as u8];
        }
        IcoFrame::as_png(&small, side, side, ExtendedColorType::Rgba8)
    });
    let mut out = Vec::new();
    IcoEncoder::new(&mut out).encode_images(&frames.into_iter().collect::<ImageResult<Vec<_>>>()?)?;
    Ok(out)
}

fn name_of(file: &File) -> Option<String> {
    let ticks = u64::try_from(file.mtime_ns).ok()? / 100;
    Some(picture::name(&file.path, file.size.try_into().ok()?, ticks))
}

/// Keeps the pictures like the gallery
pub struct Pictures {
    icons: Icons,
    /// The revision of the thumbnail that each one shows, as far as that was looked at
    made: HashMap<String, i64>,
}

impl Pictures {
    pub fn new(icons: Icons) -> Self {
        Self { icons, made: HashMap::new() }
    }

    fn folder(&self) -> PathBuf {
        self.icons.home.join(FOLDER)
    }

    /// Make what is missing and remove what no file has any more
    pub fn update(&mut self, library: &Library, guard: &Guard, is_over: &dyn Fn() -> bool) -> Result<()> {
        let folder = self.folder();
        std::fs::create_dir_all(guard.writable(&folder)?)?;
        let mut wanted = HashMap::new();
        for file in library.files().into_iter().filter(|f| f.status == Status::Ready && self.icons.endings.contains(&f.ending())) {
            if let Some(name) = name_of(&file) {
                wanted.insert(name, file);
            }
        }
        let there: HashSet<_> = std::fs::read_dir(&folder)?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        let mut changed = Vec::new();
        for (name, file) in &wanted {
            if is_over() {
                break;
            }
            if self.made.get(name) == Some(&file.revision) && there.contains(name) {
                continue;
            }
            let (thumb, place) = (library.thumb(file.id), folder.join(name));
            if !is_newer(&place, &thumb) {
                match std::fs::read(&thumb).map_err(ImageError::IoError).and_then(|data| icon(&data)) {
                    Ok(data) => guard.keep(&place, &data, None)?,
                    Err(e) => {
                        log::warn!("no icon for {}: {e}", file.path);
                        continue; // its thumbnail may be written just now, so the next round tries again
                    }
                }
                changed.push(file.path.clone());
            }
            self.made.insert(name.clone(), file.revision);
        }
        for name in there.iter().filter(|name| !wanted.contains_key(*name)) {
            let _ = guard.remove(&folder.join(name)); // Explorer may be reading it
            self.made.remove(name);
        }
        if !changed.is_empty() {
            log::info!("icons for {} files", changed.len());
            (self.icons.tell)(&changed);
        }
        Ok(())
    }
}

fn is_newer(place: &Path, than: &Path) -> bool {
    let time = |path: &Path| std::fs::metadata(path).and_then(|m| m.modified()).ok();
    time(place).zip(time(than)).is_some_and(|(place, than)| place >= than)
}

#[cfg(test)]
mod tests {
    use image::codecs::webp::WebPEncoder;
    use image::Rgba;

    use super::*;

    fn picture_of(model: impl Fn(u32, u32) -> Rgba<u8>) -> Vec<u8> {
        let mut data = Vec::new();
        RgbaImage::from_fn(200, 200, model).write_with_encoder(WebPEncoder::new_lossless(&mut data)).unwrap();
        data
    }

    #[test]
    fn a_model_fills_its_icon() {
        // A red bar in the middle. What cannot be seen is white
        let data = picture_of(|x, y| if (50..150).contains(&x) && (90..110).contains(&y) { Rgba([200, 0, 0, 255]) } else { Rgba([255, 255, 255, 0]) });
        let made = icon(&data).unwrap();
        assert_eq!(made[..6], [0, 0, 1, 0, SIDES.len() as u8, 0]);
        let large = image::load_from_memory(&made).unwrap().to_rgba8(); // the largest one
        assert_eq!(large.dimensions(), (256, 256));
        assert_eq!((large[(2, 128)].0, large[(253, 128)].0, large[(128, 60)][3]), ([200, 0, 0, 255], [200, 0, 0, 255], 0));
        assert!(large.pixels().all(|p| p[3] == 0 || p[1] < 3), "white shows at the edges");
        icon(&picture_of(|_, _| Rgba([0; 4]))).unwrap();
        assert!(icon(b"no picture").is_err());
    }
}
