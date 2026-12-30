//! DXF drawings, seen from above. A drawing is turned into a PDF page in memory, so that PDFium draws it too and it
//! stays sharp at any zoom. acadrust reads the file and works out what is to be drawn.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use acadrust::entities::mtext_format::{parse_mtext, parse_plain_text};
use acadrust::entities::EntityType;
use acadrust::objects::ObjectType;
use acadrust::render::{compile, curve_bounds, CompileOptions, Curve, DisplaySpace, DrawPath, Fill, GlyphRun, Scene,
    SolidStyle, StandardVisualStyle, Stroke, Style, VisualStyleRequest};
use acadrust::tables::TextStyle;
use acadrust::types::{Matrix3, Vector3};
use acadrust::{CadDocument, DxfReader, DxfReaderConfiguration};
use image::RgbaImage;
use ttf_parser::{Face, GlyphId, OutlineBuilder};

use crate::pdfium::{tidy, Document};

/// Width of the lines, in pixels of the picture
const LINE: f64 = 1.5;
/// Around the drawing, compared with its larger side
const MARGIN: f64 = 0.03;
/// Points on the longer side of the page. PDF allows 14,400. The real size is kept separately
const PAGE: f64 = 2000.0;
/// Points of all lines together. What comes after that is left out, rather than using up the memory
const MOST_POINTS: usize = 10_000_000;
/// Lines of one hatch. A denser one is drawn as a light area
const MOST_HATCH: usize = 20_000;
/// The brightest a colour may be. Yellow and the like cannot be seen on white
const LIGHT: f64 = 0.62;
/// The fonts for text whose own font is not on this computer, the first of them that is. They must know Cyrillic
const FONTS: [&str; 3] = ["arial", "segoe ui", "DejaVuSans"];

type Point = [f64; 2];

pub struct Drawing {
    /// The commands of the page, in units of the drawing
    body: Vec<u8>,
    low: Point,
    extent: Point,
    text: String,
    unit: Option<&'static str>,
    /// The page as it was drawn last. It belongs to a zoom, because the lines keep their width on the screen
    page: RefCell<Option<(i32, Document)>>,
}

impl Drawing {
    pub fn new(data: Vec<u8>) -> Result<Self, String> {
        let broken = |_| "The DXF file could not be read".to_string();
        let careful = DxfReaderConfiguration { failsafe: true, ..DxfReaderConfiguration::default() };
        let read = DxfReader::from_reader(Cursor::new(data)).map_err(broken)?.with_configuration(careful)
            .read_with_stats().map_err(broken)?;
        if !read.stats.has_usable_drawing_data() {
            return Err("The DXF file could not be read".into());
        }
        let mut document = read.document;
        place_texts(&mut document);
        // Pictures and other drawings are separate files next to this one. They are left out rather than opened
        let mut options = CompileOptions {
            font_files: choose_fonts(&mut document),
            visual_style: VisualStyleRequest::Standard(StandardVisualStyle::Wireframe2D),
            solid_style: SolidStyle::Wireframe,
            max_vertices: Some(MOST_POINTS),
            max_hatch_pattern_lines: Some(MOST_HATCH),
            linetypes: Some(true),
            curve_samples: false,
            ..CompileOptions::default()
        };
        let layouts = layouts(&document);
        // Everything may be on a paper layout, or on a layer that is not printed. That usually has only help lines
        for ((name, block), printed) in [true, false].iter().flat_map(|p| layouts.iter().zip(std::iter::repeat(p))) {
            options.space = DisplaySpace::Layout(name.clone());
            options.skip_non_plot_layers = *printed;
            let mut pen = Pen::default();
            pen.draw(compile(&document, &options));
            if pen.low[0] > pen.high[0] {
                continue;
            }
            return Ok(Self {
                body: pen.body,
                low: pen.low,
                extent: [pen.high[0] - pen.low[0], pen.high[1] - pen.low[1]],
                text: text(&document, block),
                unit: match document.header.insertion_units {
                    1 => Some("in"),
                    2 => Some("ft"),
                    4 => Some("mm"),
                    5 => Some("cm"),
                    6 => Some("m"),
                    _ => None,
                },
                page: RefCell::default(),
            });
        }
        Err("The drawing is empty".into())
    }

    /// The space around the drawing
    fn pad(&self) -> f64 {
        self.extent[0].max(self.extent[1]).max(1e-9) * MARGIN
    }

    pub fn page(&self) -> [f64; 2] {
        self.extent.map(|v| v + 2.0 * self.pad())
    }

    pub fn extent(&self) -> [f64; 2] {
        self.extent
    }

    pub fn unit(&self) -> Option<&'static str> {
        self.unit
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn draw(&self, width: u32, area: [f64; 4]) -> Result<RgbaImage, String> {
        let zoom = ((f64::from(width) / (area[2] - area[0]) / self.page()[0]).log2() * 4.0).round();
        let mut page = self.page.borrow_mut();
        if page.as_ref().is_none_or(|(z, _)| *z != zoom as i32) {
            *page = None; // before the next one needs memory
            *page = Some((zoom as i32, Document::new(self.pdf(LINE / (zoom / 4.0).exp2()))?));
        }
        page.as_ref().map_or_else(|| Err("The page could not be drawn".into()), |(_, d)| d.draw(0, width, area))
    }

    /// `line`: width of the lines, in units of the drawing
    fn pdf(&self, line: f64) -> Vec<u8> {
        let [w, h] = self.page();
        let scale = PAGE / w.max(h);
        let [x, y] = self.low.map(|v| (self.pad() - v) * scale);
        let start = format!("1 J 1 j {0} 0 0 {0} {1} {2} cm {3} w\n", plain(scale), plain(x), plain(y), plain(line));
        let length = start.len() + self.body.len();
        let head = [
            "<</Type/Catalog/Pages 2 0 R>>\nendobj\n".to_string(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>\nendobj\n".to_string(),
            format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 {:.6} {:.6}]/Contents 4 0 R>>\nendobj\n", w * scale, h * scale),
            format!("<</Length {length}>>stream\n{start}"),
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut places = String::new();
        for (i, part) in head.iter().enumerate() {
            places += &format!("{:010} 00000 n \n", out.len());
            out.extend(format!("{} 0 obj{part}", i + 1).as_bytes());
        }
        out.extend(&self.body);
        out.extend(b"\nendstream\nendobj\n");
        let table = out.len();
        out.extend(format!("xref\n0 5\n0000000000 65535 f \n{places}trailer<</Size 5/Root 1 0 R>>\nstartxref\n{table}\n\
            %%EOF").as_bytes());
        out
    }
}

/// Nine digits, never as 1e-13: PDF does not know that form
fn plain(value: f64) -> String {
    if value == 0.0 || !value.is_finite() {
        return "0".into();
    }
    let digits = 8 - value.abs().log10().floor() as i32;
    format!("{value:.*}", digits.clamp(0, 300) as usize)
}

/// The names of all layouts with the names of their blocks: the model, then the sheets in the order of their tabs
fn layouts(document: &CadDocument) -> Vec<(String, String)> {
    let mut sheets: Vec<_> = document.objects.values().filter_map(|object| match object {
        ObjectType::Layout(layout) if !layout.name.eq_ignore_ascii_case("Model") => {
            let block = document.block_records.iter().find(|b| b.handle == layout.block_record)?;
            Some((layout.tab_order, layout.name.clone(), block.name.clone()))
        }
        _ => None,
    }).collect();
    sheets.sort();
    let model = ("Model".to_string(), "*Model_Space".to_string());
    std::iter::once(model).chain(sheets.into_iter().map(|(_, name, block)| (name, block))).collect()
}

fn text(document: &CadDocument, block: &str) -> String {
    let mut out = Vec::new();
    for entity in document.entities_in_block(block) {
        match entity {
            EntityType::Text(text) => out.push(parse_plain_text(&text.value).to_plain_text()),
            EntityType::MText(text) => out.push(parse_mtext(&text.value, true).to_plain_text()),
            EntityType::Insert(insert) => {
                out.extend(insert.attributes.iter().map(|a| parse_plain_text(&a.value).to_plain_text()));
            }
            _ => {}
        }
    }
    tidy(&out.join(" "))
}

fn font_folders() -> Vec<PathBuf> {
    if cfg!(windows) {
        let below = |name: &str, rest: &str| std::env::var_os(name).map(|folder| Path::new(&folder).join(rest));
        [below("SystemRoot", "Fonts"), below("LOCALAPPDATA", r"Microsoft\Windows\Fonts")].into_iter().flatten().collect()
    } else {
        ["dejavu", "liberation"].map(|name| Path::new("/usr/share/fonts/truetype").join(name)).into()
    }
}

/// The name of the file for a font, which a drawing may call by its own name or by that of a file on another computer
fn font_file(name: &str) -> String {
    let name = name.rsplit(['\\', '/']).next().unwrap_or(name).to_lowercase();
    let stem = match name.strip_suffix(".ttf").unwrap_or(&name) {
        "arial narrow" => "arialn",
        "courier new" => "cour",
        "segoe ui" => "segoeui",
        "times new roman" => "times",
        stem => stem,
    };
    format!("{stem}.ttf")
}

/// Upper and lower case may be different on Linux
fn read_font(folder: &Path, file: &str) -> Option<Vec<u8>> {
    let same = |name: &std::ffi::OsStr| name.to_string_lossy().eq_ignore_ascii_case(file);
    std::fs::read(folder.join(file)).ok().or_else(|| {
        let mut files = std::fs::read_dir(folder).ok().filter(|_| !cfg!(windows))?;
        files.find_map(|f| f.ok().filter(|f| same(&f.file_name()))).and_then(|f| std::fs::read(f.path()).ok())
    })
}

/// Fonts by the names of their files
#[derive(Default)]
struct Fonts {
    folders: Vec<PathBuf>,
    loaded: Vec<(String, Vec<u8>)>,
}

impl Fonts {
    /// The file for this font, if it is on this computer
    fn find(&mut self, name: &str) -> Option<String> {
        let file = font_file(name);
        if !self.loaded.iter().any(|(loaded, _)| *loaded == file) {
            let mut data = self.folders.iter().find_map(|folder| read_font(folder, &file))?;
            measure_capitals(&mut data)?;
            self.loaded.push((file.clone(), data));
        }
        Some(file)
    }
}

/// The height of a text is that of its capital letters, but the letters of a font are measured in another unit. Make it
/// the same: then everything that calculates with the font agrees
fn measure_capitals(font: &mut [u8]) -> Option<()> {
    let face = Face::parse(font, 0).ok()?;
    let height = face.glyph_bounding_box(face.glyph_index('H')?)?.height();
    let height = u16::try_from(height).ok().filter(|h| (16..=16384).contains(h))?;
    let table = |i: usize| font.get(12 + 16 * i..28 + 16 * i);
    let head = (0..).map_while(table).take(200).find(|entry| entry.starts_with(b"head"))?;
    let place = u32::from_be_bytes(*head[8..].first_chunk()?) as usize + 18;
    font.get_mut(place..place + 2)?.copy_from_slice(&height.to_be_bytes());
    Some(())
}

/// Most drawings use the fonts of a CAD program. Those that are not on this computer are replaced
fn choose_fonts(document: &mut CadDocument) -> Vec<(String, Vec<u8>)> {
    let mut fonts = Fonts { folders: font_folders(), loaded: Vec::new() };
    let Some(other) = FONTS.into_iter().find_map(|name| fonts.find(name)) else { return Vec::new() };
    for style in document.text_styles.iter_mut().filter(|s| !s.is_shape_file) {
        let known = [&style.font_file, &style.true_type_font].into_iter().filter(|n| !n.is_empty())
            .find_map(|name| fonts.find(name));
        style.font_file = known.unwrap_or_else(|| other.clone());
        style.true_type_font.clear();
        style.big_font_file.clear();
    }
    // A text can change its font inside, or use a style that the file does not explain
    let mut used = BTreeSet::from(["Standard".to_string()]);
    for entity in document.entities() {
        match entity {
            EntityType::Text(text) => drop(used.insert(text.style.clone())),
            EntityType::Insert(insert) => used.extend(insert.attributes.iter().map(|a| a.text_style.clone())),
            EntityType::MText(text) => {
                used.insert(text.style.clone());
                used.extend(text.value.split(['\\', '{']).filter_map(|part| part.strip_prefix(['f', 'F']))
                    .filter_map(|part| part.split(['|', ';']).next()).map(str::to_string));
            }
            _ => {}
        }
    }
    for name in used {
        if document.text_styles.get(&name).is_none() {
            let mut style = TextStyle::new(&name);
            style.font_file = fonts.find(&name).unwrap_or_else(|| other.clone());
            document.text_styles.add_or_replace(style);
        }
    }
    fonts.loaded
}

/// A text has coordinates of its own if it is seen from behind. acadrust 0.7.0 takes them for those of the drawing
fn place_texts(document: &mut CadDocument) {
    let place = |normal: Vector3, points: &mut [&mut Vector3]| {
        if normal != Vector3::UNIT_Z && normal != Vector3::ZERO {
            let axes = Matrix3::arbitrary_axis(normal);
            points.iter_mut().for_each(|p| **p = axes * **p);
        }
    };
    for entity in document.entities_mut() {
        match entity {
            EntityType::Text(text) => {
                place(text.normal, &mut [&mut text.insertion_point]);
                place(text.normal, &mut text.alignment_point.iter_mut().collect::<Vec<_>>());
            }
            EntityType::Insert(insert) => for a in &mut insert.attributes {
                place(a.normal, &mut [&mut a.insertion_point, &mut a.alignment_point]);
            },
            _ => {}
        }
    }
}

/// Writes a drawing as the commands of a PDF page. Coordinates are relative to the first point: PDF libraries calculate
/// in single precision, which is too coarse for a drawing far away from its origin
struct Pen {
    body: Vec<u8>,
    color: Option<[u8; 3]>,
    origin: Option<Point>,
    low: Point,
    high: Point,
}

impl Default for Pen {
    fn default() -> Self {
        Self { body: Vec::new(), color: None, origin: None, low: [f64::INFINITY; 2], high: [f64::NEG_INFINITY; 2] }
    }
}

enum Item<'a> {
    Fill(&'a Fill),
    Stroke(&'a Stroke),
    Glyphs(&'a GlyphRun),
}

impl Pen {
    fn draw(&mut self, scene: Scene) {
        let mut items: Vec<(u32, Item)> = scene.fills.iter().map(|f| (f.order, Item::Fill(f)))
            .chain(scene.strokes.iter().map(|s| (s.order, Item::Stroke(s))))
            .chain(scene.glyphs.iter().map(|g| (g.order, Item::Glyphs(g))))
            .collect();
        items.sort_by_key(|(order, _)| *order);
        let mut endless = Vec::new();
        for (_, item) in items {
            match item {
                Item::Fill(fill) => self.fill(fill),
                Item::Stroke(stroke) if stroke.path == DrawPath::Infinite => endless.push(stroke),
                Item::Stroke(stroke) => self.stroke(stroke),
                Item::Glyphs(run) => {
                    let font = scene.fonts.iter().find(|(name, _)| *name == run.font);
                    if let Some(face) = font.and_then(|(_, data)| Face::parse(data, 0).ok()) {
                        self.glyphs(run, &face);
                    }
                }
            }
        }
        endless.into_iter().for_each(|s| self.endless(s));
    }

    /// The part of a line without an end that is next to the rest of the drawing
    fn endless(&mut self, stroke: &Stroke) {
        let [Some(a), Some(b)] = [stroke.points.first(), stroke.points.last()] else { return };
        if self.low[0] > self.high[0] || !finite(*a) || !finite(*b) {
            return;
        }
        let (a, b) = (self.near(*a), self.near(*b));
        let along = [b[0] - a[0], b[1] - a[1]];
        let (mut from, mut to) = (0.0f64, 1.0f64);
        for i in 0..2 {
            if along[i] == 0.0 {
                if a[i] < self.low[i] || a[i] > self.high[i] {
                    return;
                }
                continue;
            }
            let ends = [self.low[i], self.high[i]].map(|v| (v - a[i]) / along[i]);
            from = from.max(ends[0].min(ends[1]));
            to = to.min(ends[0].max(ends[1]));
        }
        if from < to {
            self.style(&stroke.style);
            let at = |t: f64| [a[0] + along[0] * t, a[1] + along[1] * t];
            self.put(&[at(from)], "m");
            self.put(&[at(to)], "l");
            self.body.extend(b"S\n");
        }
    }

    fn near(&mut self, p: Vector3) -> Point {
        let origin = *self.origin.get_or_insert([p.x, p.y]);
        [p.x - origin[0], p.y - origin[1]]
    }

    fn include(&mut self, p: Point) {
        for i in 0..2 {
            self.low[i] = self.low[i].min(p[i]);
            self.high[i] = self.high[i].max(p[i]);
        }
    }

    fn put(&mut self, points: &[Point], command: &str) {
        for p in points {
            // Writing to memory does not fail
            let _ = write!(self.body, "{:.9} {:.9} ", p[0], p[1]);
        }
        self.body.extend(command.as_bytes());
        self.body.push(b' ');
    }

    /// Changes to this colour. `opacity`: what is see-through gets paler
    fn paint(&mut self, rgb: [u8; 3], black: bool, opacity: f32) {
        let rgb = if black { [0; 3] } else { rgb };
        let [r, g, b] = rgb.map(|v| f64::from(v) / 255.0);
        let light = 0.3 * r + 0.59 * g + 0.11 * b;
        let darker = if light > LIGHT { LIGHT / light } else { 1.0 };
        let opacity = f64::from(opacity).clamp(0.0, 1.0);
        self.paint_exactly([r, g, b].map(|v| ((1.0 - (1.0 - v * darker) * opacity) * 255.0).round() as u8));
    }

    fn paint_exactly(&mut self, rgb: [u8; 3]) {
        if self.color != Some(rgb) {
            self.color = Some(rgb);
            let text = rgb.map(|v| format!("{:.3}", f64::from(v) / 255.0)).join(" ");
            self.body.extend(format!("{text} RG {text} rg\n").as_bytes());
        }
    }

    fn style(&mut self, style: &Style) {
        self.paint(style.rgb, style.aci7, style.opacity);
    }

    fn fill(&mut self, fill: &Fill) {
        if fill.background {
            self.paint_exactly([255; 3]);
        } else {
            self.style(&fill.style);
        }
        for triangle in fill.triangles.as_chunks::<3>().0 {
            if triangle.iter().any(|p| !finite(*p)) {
                continue;
            }
            let [a, mut b, mut c] = triangle.map(|p| self.near(p));
            // All the same way round, or else a thin line stays free between two of them
            if (b[0] - a[0]) * (c[1] - a[1]) < (b[1] - a[1]) * (c[0] - a[0]) {
                std::mem::swap(&mut b, &mut c);
            }
            [a, b, c].into_iter().for_each(|p| self.include(p));
            self.put(&[a], "m");
            self.put(&[b], "l");
            self.put(&[c], "l");
        }
        self.body.extend(b"f\n");
    }

    fn stroke(&mut self, stroke: &Stroke) {
        let curved = !stroke.curves.is_empty();
        let bounds: Vec<Vector3> = if curved {
            stroke.curves.iter().flat_map(|c| <[Vector3; 2]>::from(curve_bounds(c))).collect()
        } else {
            stroke.points.clone()
        };
        if bounds.is_empty() || bounds.iter().any(|p| !finite(*p)) {
            return;
        }
        self.style(&stroke.style);
        for p in bounds {
            let p = self.near(p);
            self.include(p);
        }
        if curved {
            let mut here = None;
            for curve in &stroke.curves {
                self.curve(curve, &mut here);
            }
        } else {
            let points: Vec<Point> = stroke.points.iter().map(|p| self.near(*p)).collect();
            self.put(&points[..1], "m");
            for p in points.iter().skip(1).chain((points.len() == 1).then_some(&points[0])) {
                self.put(&[*p], "l");
            }
        }
        self.body.extend(if stroke.closed { &b"s\n"[..] } else { b"S\n" });
    }

    /// `here`: where the path has got to
    fn curve(&mut self, curve: &Curve, here: &mut Option<Point>) {
        let mut pieces = Vec::new();
        match curve {
            Curve::Line { start, end } => pieces.push([*start, *start + (*end - *start) * (1.0 / 3.0),
                *start + (*end - *start) * (2.0 / 3.0), *end]),
            Curve::Elliptic { center, u, v, start, sweep } => {
                let count = (sweep.abs() / std::f64::consts::FRAC_PI_4).ceil().clamp(1.0, 64.0);
                let step = sweep / count;
                let reach = 4.0 / 3.0 * (step / 4.0).tan();
                for i in 0..count as usize {
                    let ends = [start + step * i as f64, start + step * (i + 1) as f64];
                    let [(p, along), (q, on)] = ends.map(|t| {
                        let (sin, cos) = t.sin_cos();
                        (*center + *u * cos + *v * sin, *v * cos - *u * sin)
                    });
                    pieces.push([p, p + along * reach, q - on * reach, q]);
                }
            }
            Curve::Cubic { p0, p1, p2, p3, weights: w } => {
                let p = [*p0, *p1, *p2, *p3];
                if w.iter().all(|v| (v - w[0]).abs() <= 1e-9 * w[0].abs()) {
                    pieces.push(p);
                } else {
                    // PDF has no weights, so this becomes short lines
                    let at = |t: f64| {
                        let s = 1.0 - t;
                        let b = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
                        let sum: f64 = (0..4).map(|i| b[i] * w[i]).sum();
                        (0..4).fold(Vector3::ZERO, |all, i| all + p[i] * (b[i] * w[i] / sum))
                    };
                    let points: Vec<Vector3> = (0..=64).map(|i| at(f64::from(i) / 64.0)).collect();
                    pieces.extend(points.windows(2).map(|w| [w[0], w[0], w[1], w[1]]));
                }
            }
        }
        for piece in pieces.into_iter().filter(|p| p.iter().all(|p| finite(*p))) {
            let [a, b, c, d] = piece.map(|p| self.near(p));
            if here.is_none_or(|h| (h[0] - a[0]).hypot(h[1] - a[1]) > 1e-9 * (1.0 + a[0].hypot(a[1]))) {
                self.put(&[a], "m");
            }
            if matches!(curve, Curve::Line { .. }) {
                self.put(&[d], "l");
            } else {
                self.put(&[b, c, d], "c");
            }
            *here = Some(d);
        }
    }

    fn glyphs(&mut self, run: &GlyphRun, face: &Face) {
        let glyph = |c: char| face.glyph_index(c).unwrap_or_default();
        let high = run.height / f64::from(face.units_per_em()); // see measure_capitals
        let wide = high * run.width_factor.abs();
        let advance = |g: GlyphId| f64::from(face.glyph_hor_advance(g).unwrap_or(0)) * wide;
        let letters: Vec<GlyphId> = run.text.chars().filter(|c| !c.is_control()).map(glyph).collect();
        let width: f64 = letters.iter().map(|g| advance(*g)).sum();
        let mut left = match run.horizontal {
            1 | 4 => -width / 2.0,
            2 => -width,
            _ => 0.0,
        };
        let below = match run.vertical {
            2 | 4 => -run.height / 2.0,
            3 => -run.height,
            _ => 0.0,
        };
        if !finite(run.anchor) || !(width.is_finite() && high.is_finite()) {
            return;
        }
        self.paint(run.rgb, run.aci7, run.opacity);
        let anchor = self.near(run.anchor);
        for letter in letters {
            let place = |x: f32, y: f32| {
                let (mut x, mut y) = (left + f64::from(x) * wide, below + f64::from(y) * high);
                if run.backward {
                    x = -x;
                }
                if run.upside_down {
                    y = -y;
                }
                x += y * run.oblique.tan();
                [anchor[0] + run.axis_x.x * x + run.axis_y.x * y, anchor[1] + run.axis_x.y * x + run.axis_y.y * y]
            };
            face.outline_glyph(letter, &mut Outline { pen: self, place, here: [0.0; 2] });
            left += advance(letter);
        }
        self.body.extend(b"f\n");
    }
}

fn finite(p: Vector3) -> bool {
    p.x.is_finite() && p.y.is_finite()
}

/// Writes one letter
struct Outline<'a, F> {
    pen: &'a mut Pen,
    place: F,
    here: Point,
}

impl<F: Fn(f32, f32) -> Point> Outline<'_, F> {
    fn go(&mut self, between: &[Point], to: Point, command: &str) {
        self.pen.include(to);
        self.pen.put(between, "");
        self.pen.put(&[to], command);
        self.here = to;
    }
}

impl<F: Fn(f32, f32) -> Point> OutlineBuilder for Outline<'_, F> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.go(&[], (self.place)(x, y), "m");
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.go(&[], (self.place)(x, y), "l");
    }

    /// PDF knows only curves with two control points
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (from, by, to) = (self.here, (self.place)(x1, y1), (self.place)(x, y));
        let towards = |p: Point| [0, 1].map(|i| p[i] + (by[i] - p[i]) * 2.0 / 3.0);
        self.go(&[towards(from), towards(to)], to, "c");
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.go(&[(self.place)(x1, y1), (self.place)(x2, y2)], (self.place)(x, y), "c");
    }

    fn close(&mut self) {
        self.pen.put(&[], "h");
    }
}

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn numbers_never_have_an_exponent() {
        assert_eq!(plain(1e-13), "0.000000000000100000000");
        assert_eq!(plain(-3e15), "-3000000000000000");
        assert_eq!(plain(123.456789012), "123.456789");
        assert_eq!(plain(f64::NAN), "0");
    }
}
