//! Pictures as the models read them. They must be prepared exactly as when the vectors in the index were made, so this scales
//! as Pillow does, to the last digit: https://github.com/python-pillow/Pillow/blob/main/src/libImaging/Resample.c

use std::path::Path;

use image::RgbImage;

use crate::model::Result;

/// EmbeddingGemma 2 cuts a picture into patches of 16 x 16 pixels; 3 x 3 of them become one of at most 280 tokens
pub const PATCH: usize = 16;
pub const POOL: usize = 3;
pub const IMAGE_TOKENS: usize = 280;
/// Pixels of a picture for Mistral
const LONG_SIDE: f64 = 448.0;
const STEP: f64 = 28.0;
/// Of the pictures that it was trained with
const AVERAGE: [f32; 3] = [0.481_454_66, 0.457_827_5, 0.408_210_73];
const SPREAD: [f32; 3] = [0.268_629_54, 0.261_302_6, 0.275_777_1];
/// Behind the transparent thumbnails
const BACKGROUND: [u8; 3] = [244, 245, 247];

pub fn open(path: &Path) -> Result<RgbImage> {
    let picture = image::load_from_memory_with_format(&std::fs::read(path)?, image::ImageFormat::WebP)?.into_rgba8();
    Ok(RgbImage::from_fn(picture.width(), picture.height(), |x, y| {
        let [r, g, b, alpha] = picture.get_pixel(x, y).0;
        let mix = |(colour, behind): (u8, u8)| {
            let sum = u32::from(colour) * u32::from(alpha) + u32::from(behind) * (255 - u32::from(alpha)) + 128;
            ((sum + (sum >> 8)) >> 8) as u8
        };
        image::Rgb([mix((r, BACKGROUND[0])), mix((g, BACKGROUND[1])), mix((b, BACKGROUND[2]))])
    }))
}

#[derive(Clone, Copy)]
enum Filter {
    Box,
    Cubic,
}

impl Filter {
    /// How far it reaches, in pixels
    fn reach(self) -> f64 {
        match self {
            Self::Box => 0.5,
            Self::Cubic => 2.0,
        }
    }

    fn weight(self, x: f64) -> f64 {
        const A: f64 = -0.5;
        let far = x.abs();
        match self {
            Self::Box => if x > -0.5 && x <= 0.5 { 1.0 } else { 0.0 },
            Self::Cubic if far < 1.0 => ((A + 2.0) * far - (A + 3.0)) * far * far + 1.0,
            Self::Cubic if far < 2.0 => (((far - 5.0) * far + 8.0) * far - 4.0) * A,
            Self::Cubic => 0.0,
        }
    }
}

/// For each new pixel in a row: the first old one that counts, and the weights from there on in fixed point
fn weights(old: u32, new: u32, filter: Filter) -> Vec<(u32, Vec<i32>)> {
    let scale = f64::from(old) / f64::from(new);
    let wide = scale.max(1.0);
    let reach = filter.reach() * wide;
    (0..new).map(|n| {
        let centre = (f64::from(n) + 0.5) * scale;
        let first = (centre - reach + 0.5).max(0.0) as u32;
        let end = ((centre + reach + 0.5) as u32).min(old);
        let all: Vec<f64> = (first..end).map(|x| filter.weight((f64::from(x) - centre + 0.5) / wide)).collect();
        let sum: f64 = all.iter().sum();
        (first, all.iter().map(|w| (w / sum * f64::from(1 << BITS)).round() as i32).collect())
    }).collect()
}

const BITS: u32 = 22;

fn resize(picture: &RgbImage, width: u32, height: u32, filter: Filter) -> RgbImage {
    let mix = |picture: &RgbImage, weights: &[i32], at: &dyn Fn(u32) -> (u32, u32)| {
        let mut sums = [1i32 << (BITS - 1); 3];
        for (n, weight) in weights.iter().enumerate() {
            let (x, y) = at(n as u32);
            sums.iter_mut().zip(picture.get_pixel(x, y).0).for_each(|(sum, v)| *sum += i32::from(v) * weight);
        }
        image::Rgb(sums.map(|sum| (sum >> BITS).clamp(0, 255) as u8))
    };
    let across = weights(picture.width(), width, filter);
    let half = RgbImage::from_fn(width, picture.height(), |x, y| {
        let (first, weights) = &across[x as usize];
        mix(picture, weights, &|n| (first + n, y))
    });
    let down = weights(picture.height(), height, filter);
    RgbImage::from_fn(width, height, |x, y| {
        let (first, weights) = &down[y as usize];
        mix(&half, weights, &|n| (x, first + n))
    })
}

/// For EmbeddingGemma: the patches of a picture as rows of numbers from 0 to 1, and the column and row of each
pub fn patches(picture: &RgbImage) -> (Vec<f32>, Vec<[i64; 2]>) {
    let side = (PATCH * POOL) as u32;
    let (width, height) = picture.dimensions();
    let scale = (IMAGE_TOKENS as f64 * f64::from(side * side) / (f64::from(width) * f64::from(height))).sqrt();
    let [mut wide, mut high] = [width, height].map(|v| (scale * f64::from(v) / f64::from(side)) as u32 * side);
    if wide == 0 || high == 0 { // extremely long: one row of tokens
        let long = (width.max(height) / width.min(height)).min(IMAGE_TOKENS as u32) * side;
        (wide, high) = if width > height { (long, side) } else { (side, long) };
    }
    let picture = resize(picture, wide, high, Filter::Cubic);
    let (columns, rows, patch) = (wide / PATCH as u32, high / PATCH as u32, PATCH as u32);
    let places: Vec<[u32; 2]> = (0..rows).flat_map(|row| (0..columns).map(move |column| [column, row])).collect();
    let mut pixels = Vec::with_capacity(places.len() * 3 * PATCH * PATCH);
    for [column, row] in &places {
        for y in 0..patch {
            for x in 0..patch {
                pixels.extend(picture.get_pixel(column * patch + x, row * patch + y).0.map(|v| f32::from(v) / 255.0));
            }
        }
    }
    (pixels, places.into_iter().map(|place| place.map(i64::from)).collect())
}

/// For Mistral: the red, green and blue values one after the other, with their shape
pub fn normalized(picture: &RgbImage) -> ([usize; 4], Vec<f32>) {
    let (width, height) = picture.dimensions();
    let scale = LONG_SIDE / f64::from(width.max(height));
    let [wide, high] = [width, height].map(|v| ((f64::from(v) * scale).round_ties_even().max(1.0) / STEP).ceil() * STEP);
    let picture = resize(picture, wide as u32, high as u32, Filter::Box);
    let pixels = (0..3).flat_map(|c| picture.pixels().map(move |p| (f32::from(p.0[c]) / 255.0 - AVERAGE[c]) / SPREAD[c])).collect();
    ([1, 3, high as usize, wide as usize], pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn white(width: u32, height: u32) -> RgbImage {
        RgbImage::from_pixel(width, height, [255; 3].into())
    }

    #[test]
    fn a_picture_is_cut_into_patches() {
        let cut = |width, height| {
            let (pixels, places) = patches(&white(width, height));
            assert!(pixels.len() == places.len() * 768 && pixels.iter().all(|v| *v == 1.0) && places.len() <= 9 * IMAGE_TOKENS);
            let [column, row] = places[places.len() - 1];
            (column + 1, row + 1)
        };
        assert_eq!((cut(768, 768), cut(256, 256)), ((48, 48), (48, 48)));
        assert_eq!((cut(3000, 20), cut(20, 3000)), ((612, 3), (3, 612)));
        let (columns, rows) = cut(900, 100);
        assert!(columns % 3 == 0 && rows % 3 == 0);
        let mut picture = RgbImage::new(768, 768);
        picture.put_pixel(17, 2, [255, 0, 0].into()); // second patch, third row, second pixel
        let (pixels, places) = patches(&picture);
        assert_eq!((pixels.iter().position(|v| *v == 1.0), pixels.iter().sum::<f32>()), (Some(768 + (2 * 16 + 1) * 3), 1.0));
        assert_eq!(places[1], [1, 0]);
    }

    #[test]
    fn a_picture_is_made_ready_for_mistral() {
        for ((width, height), shape) in [((768, 768), [448, 448]), ((900, 100), [56, 448]), ((1, 3000), [448, 28])] {
            assert_eq!(normalized(&white(width, height)).0[2..], shape);
        }
        let (_, pixels) = normalized(&white(56, 28));
        assert!((pixels[0] - (1.0 - AVERAGE[0]) / SPREAD[0]).abs() < 1e-6);
    }
}
