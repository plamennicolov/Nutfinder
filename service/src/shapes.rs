//! Find similar without AI: compares the outline and the edges in the thumbnails, the proportions and the names.

use std::path::Path;

use crate::error::{Error, Result};
use crate::library::File;

/// Points on each side of the small picture, and of the grids for its outline and its edges
const SIDE: usize = 96;
const CELLS: usize = 12;
const BLOCKS: usize = 6;
/// Directions of an edge
const ANGLES: usize = 8;
/// What the measures and the name count, compared with 1 for the picture
pub const MEASURED: f32 = 0.2;
pub const NAMED: f32 = 0.4;

pub fn picture(path: &Path) -> Result<image::RgbaImage> {
    image::load_from_memory_with_format(&std::fs::read(path)?, image::ImageFormat::WebP)
        .map(image::DynamicImage::into_rgba8)
        .map_err(|e| Error::File(e.to_string()))
}

/// Divided by its length
fn unit(values: impl Iterator<Item = f32> + Clone) -> impl Iterator<Item = f32> {
    let length = values.clone().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
    values.map(move |v| v / length / std::f32::consts::SQRT_2)
}

/// The outline of a thumbnail, and how many edges run in which direction in each part of it
pub fn vector(path: &Path) -> Result<Vec<f32>> {
    let picture = picture(path)?;
    let (width, height) = (picture.width() as usize, picture.height() as usize);
    let (mut solid, mut light) = (vec![0f32; SIDE * SIDE], vec![0f32; SIDE * SIDE]);
    for y in 0..SIDE {
        for x in 0..SIDE {
            // The mean of the points in this square. What is transparent has no colour
            let range = |n: usize, all: usize| n * all / SIDE..((n + 1) * all).div_ceil(SIDE);
            let (mut alpha, mut colour, mut count) = (0.0, 0.0, 0.0);
            for v in range(y, height) {
                for u in range(x, width) {
                    let [r, g, b, a] = picture.get_pixel(u as u32, v as u32).0.map(|c| f32::from(c) / 255.0);
                    alpha += a;
                    colour += (r + g + b) / 3.0 * a;
                    count += 1.0;
                }
            }
            solid[y * SIDE + x] = alpha / count;
            light[y * SIDE + x] = colour / count + 1.0 - alpha / count;
        }
    }
    let mut outline = [0f32; CELLS * CELLS];
    let mut edges = [0f32; BLOCKS * BLOCKS * ANGLES];
    let (cell, block) = (SIDE / CELLS, SIDE / BLOCKS);
    for y in 0..SIDE {
        for x in 0..SIDE {
            outline[y / cell * CELLS + x / cell] += solid[y * SIDE + x] / (cell * cell) as f32;
            let slope = |at: usize, step: usize, n: usize| {
                let (before, after) = (n.min(1), (SIDE - 1 - n).min(1));
                (light[at + after * step] - light[at - before * step]) / (before + after) as f32
            };
            let (down, right) = (slope(y * SIDE + x, SIDE, y), slope(y * SIDE + x, 1, x));
            let angle = down.atan2(right).rem_euclid(std::f32::consts::PI) / std::f32::consts::PI * ANGLES as f32;
            let (first, share) = (angle as usize, angle.fract()); // an edge between two directions counts for both
            let place = (y / block * BLOCKS + x / block) * ANGLES;
            edges[place + first % ANGLES] += down.hypot(right) * (1.0 - share);
            edges[place + (first + 1) % ANGLES] += down.hypot(right) * share;
        }
    }
    let mean = outline.iter().sum::<f32>() / outline.len() as f32;
    Ok(unit(outline.iter().map(|v| v - mean)).chain(unit(edges.iter().map(|v| v.sqrt()))).collect())
}

/// Proportions, length, how full the box around it is and the number of faces, as far as they are known
fn measures(file: &File) -> [Option<f64>; 5] {
    let size: Vec<f64> = file.facts.get("size").and_then(|s| s.as_array()).into_iter().flatten().filter_map(|v| v.as_f64()).collect();
    let most = size.iter().copied().fold(0.0, f64::max);
    if most <= 0.0 {
        return [None; 5];
    }
    let mut sides = [most / 1000.0; 3]; // a flat one is not quite flat
    sides.iter_mut().zip(&size).for_each(|(side, v)| *side = v.max(most / 1000.0));
    sides.sort_by(|a, b| b.total_cmp(a));
    let [long, middle, short] = sides;
    let full = file.number("volume").unwrap_or(0.0) / (long * middle * short);
    [
        Some((middle / long).ln()),
        Some(0.5 * (short / long).ln()),
        Some(0.25 * long.ln()),
        (full > 0.0).then(|| 0.7 * full.ln()),
        file.number("faces").filter(|n| *n > 0.0).map(|n| 0.3 * n.ln()),
    ]
}

/// 0 to 1: how close the measures of two files are
pub fn measured(file: &File, other: &File) -> f32 {
    let apart: Vec<f64> = measures(file).into_iter().zip(measures(other)).filter_map(|(a, b)| Some((a? - b?).abs())).collect();
    if apart.is_empty() { 0.3 } else { (-2.0 * apart.iter().sum::<f64>() / apart.len() as f64).exp() as f32 }
}
