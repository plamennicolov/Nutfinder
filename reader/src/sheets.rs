//! Flat files: PDF documents and DXF drawings.

use std::path::PathBuf;
use std::time::SystemTime;

use image::{imageops, ImageEncoder, Rgba, RgbaImage};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::drawing::Drawing;
use crate::pdfium::Document;

/// Around the thumbnail of a page, so that it stands out from a light background
const RIM: Rgba<u8> = Rgba([196, 202, 211, 255]);

pub enum Sheet {
    Document(Document),
    Drawing(Box<Drawing>),
}

impl Sheet {
    pub fn is_one(ext: &str) -> bool {
        matches!(ext, "pdf" | "dxf")
    }

    pub fn new(data: Vec<u8>, ext: &str) -> Result<Self, String> {
        if ext == "dxf" { Ok(Self::Drawing(Box::new(Drawing::new(data)?))) } else { Ok(Self::Document(Document::new(data)?)) }
    }

    pub fn count(&self) -> usize {
        match self {
            Self::Document(document) => document.count(),
            Self::Drawing(_) => 1,
        }
    }

    /// Width and height of all pages: millimetres in a PDF file, units of the drawing in the other
    pub fn pages(&self) -> Result<Vec<[f64; 2]>, String> {
        match self {
            Self::Document(document) => document.pages(),
            Self::Drawing(drawing) => Ok(vec![drawing.page()]),
        }
    }

    fn draw(&self, page: usize, width: u32, area: [f64; 4]) -> Result<RgbaImage, String> {
        match self {
            Self::Document(document) => document.draw(page, width, area),
            Self::Drawing(drawing) if page == 0 => drawing.draw(width, area),
            Self::Drawing(_) => Err("A drawing has only one page".into()),
        }
    }

    /// Like draw(), for a page turned counter-clockwise by a number of quarters. `width` and `area` are those of the
    /// turned page
    pub fn turned(&self, part: &Part) -> Result<RgbaImage, String> {
        let Part { page, width, mut area, turn } = *part;
        let mut width = f64::from(width);
        let [w, h] = *self.pages()?.get(page).ok_or("There is no such page")?;
        for _ in 0..turn % 4 {
            let [left, top, right, bottom] = area;
            area = [1.0 - bottom, left, 1.0 - top, right];
        }
        if turn % 2 == 1 {
            width *= (area[2] - area[0]) * w / ((area[3] - area[1]) * h);
        }
        let picture = self.draw(page, width.round().max(1.0) as u32, area)?;
        Ok(match turn % 4 {
            1 => imageops::rotate270(&picture),
            2 => imageops::rotate180(&picture),
            3 => imageops::rotate90(&picture),
            _ => picture,
        })
    }

    pub fn facts(&self) -> Result<Map<String, Value>, String> {
        let (size, unit, text, upright) = match self {
            Self::Document(d) => (d.pages()?[0], Some("mm"), d.text(), d.upright()),
            Self::Drawing(d) => (d.extent().map(short), d.unit(), d.text().to_string(), 0),
        };
        let mut facts = Map::new();
        for (name, value) in [("sheet", json!(true)), ("size", json!(size)), ("unit", json!(unit)),
            ("pages", json!(self.count())), ("text", json!(text))] {
            facts.insert(name.into(), value);
        }
        if upright > 0 {
            facts.insert("upright".into(), json!(upright));
        }
        Ok(facts)
    }

    /// The first page on a transparent square
    pub fn thumbnail(&self, side: u32) -> Result<RgbaImage, String> {
        let [w, h] = self.pages()?[0];
        let most = (f64::from(side) * 0.9).round();
        let [wide, high] = [w / h, h / w].map(|v| (most * v.min(1.0)).round().max(2.0) as u32);
        let mut page = self.draw(0, wide, [0.0, 0.0, 1.0, 1.0])?;
        if page.dimensions() != (wide, high) {
            page = imageops::resize(&page, wide, high, imageops::FilterType::CatmullRom);
        }
        for (x, y, pixel) in page.enumerate_pixels_mut() {
            if x == 0 || y == 0 || x == wide - 1 || y == high - 1 {
                *pixel = RIM;
            }
        }
        let mut out = RgbaImage::new(side, side);
        imageops::replace(&mut out, &page, i64::from((side - wide) / 2), i64::from((side - high) / 2));
        Ok(out)
    }
}

/// Six digits
fn short(value: f64) -> f64 {
    format!("{value:.5e}").parse().unwrap_or(value)
}

/// A part of a page
#[derive(Deserialize)]
pub struct Part {
    pub page: usize,
    /// Of the picture, in pixels
    pub width: u32,
    /// Left, top, right and bottom, from 0 to 1
    pub area: [f64; 4],
    /// Quarters counter-clockwise
    #[serde(default)]
    pub turn: usize,
}

/// A PNG file, which is made quickly rather than small
pub fn png(picture: &RgbaImage) -> Result<Vec<u8>, String> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let mut out = Vec::new();
    let rgb: Vec<u8> = picture.pixels().flat_map(|p| [p[0], p[1], p[2]]).collect();
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Sub)
        .write_image(&rgb, picture.width(), picture.height(), image::ExtendedColorType::Rgb8)
        .map_err(|e| format!("The picture could not be written: {e}"))?;
    Ok(out)
}

/// The file that was looked at last. It stays in memory, so that zooming does not read it again
#[derive(Default)]
pub struct Last(Option<(State, Sheet)>);

/// Path, length and time of a file, which tell if it was changed
type State = (PathBuf, u64, Option<SystemTime>);

impl Last {
    pub fn open(&mut self, path: &std::path::Path, ext: &str) -> Result<&Sheet, String> {
        let found = std::fs::metadata(path).map_err(|e| crate::convert::not_opened(&e))?;
        let key = (path.to_path_buf(), found.len(), found.modified().ok());
        if self.0.as_ref().is_none_or(|(k, _)| *k != key) {
            self.0 = None;
            self.0 = Some((key, Sheet::new(crate::convert::whole(path)?, ext)?));
        }
        self.0.as_ref().map(|(_, sheet)| sheet).ok_or_else(|| "The file could not be opened".into())
    }
}
