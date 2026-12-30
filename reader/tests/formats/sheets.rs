//! PDF files and DXF drawings

use std::path::PathBuf;

use image::imageops::{crop_imm, resize, rotate270, FilterType};
use image::{GrayImage, RgbaImage};
use serde_json::{json, Value};

use crate::support::{all_near, bounds, near, open, Reader};

/// A flat file that is open in the reader
struct Sheet {
    reader: Reader,
    path: PathBuf,
}

const WHOLE: [f64; 4] = [0.0, 0.0, 1.0, 1.0];

impl Sheet {
    fn new(name: &str, data: impl AsRef<[u8]>) -> Self {
        let reader = Reader::new();
        let path = reader.folder.file(name, data);
        Sheet { reader, path }
    }

    fn facts(&mut self) -> Value {
        self.reader.read(&self.path, json!({})).unwrap().facts
    }

    fn pages(&mut self) -> Vec<[f64; 2]> {
        serde_json::from_value(self.reader.ask(&self.path, json!({"pages": true})).unwrap().0["pages"].take()).unwrap()
    }

    fn draw(&mut self, page: usize, width: u32, area: [f64; 4], turn: u64) -> Result<RgbaImage, String> {
        let draw = json!({"page": page, "width": width, "area": area, "turn": turn});
        self.reader.ask(&self.path, json!({"draw": draw})).map(|(_, picture, _)| open(&picture))
    }
}

fn grey(picture: &RgbaImage) -> GrayImage {
    image::DynamicImage::ImageRgba8(picture.clone()).into_luma8()
}

fn is_dark(picture: &GrayImage, x: u32, y: u32) -> bool {
    picture.get_pixel(x, y).0[0] < 200
}

/// The average difference of two pictures of the same size
fn difference(a: &GrayImage, b: &GrayImage) -> f64 {
    assert_eq!(a.dimensions(), b.dimensions());
    a.iter().zip(b.iter()).map(|(a, b)| f64::from(a.abs_diff(*b))).sum::<f64>() / a.len() as f64
}

// ---- DXF ----

/// Pairs of a code and a value. Every value is written as it is
type Codes<'a> = Vec<(u32, &'a str)>;

/// A drawing in millimetres. `paper`: its entities are on a paper layout. The entities come as "TYPE code=value ..."
fn dxf(entities: &[&str], paper: bool) -> String {
    let mut out: Vec<Codes> = Vec::new();
    let section = |name| vec![(0, "SECTION"), (2, name)];
    let end = || vec![(0, "ENDSEC")];
    out.extend([section("HEADER"), vec![(9, "$ACADVER"), (1, "AC1024"), (9, "$INSUNITS"), (70, "4")], end()]);
    out.push(section("TABLES"));
    let layer = |name, color| vec![(0, "LAYER"), (100, "AcDbSymbolTableRecord"), (100, "AcDbLayerTableRecord"), (2, name),
        (70, "0"), (62, color), (6, "Continuous")];
    // A layer with a negative colour is switched off
    out.extend([vec![(0, "TABLE"), (2, "LAYER"), (70, "3")], layer("0", "7"), layer("OFF", "-7"), layer("Defpoints", "7"),
        vec![(0, "ENDTAB")]]);
    out.extend([vec![(0, "TABLE"), (2, "STYLE"), (70, "1")], vec![(0, "STYLE"), (100, "AcDbSymbolTableRecord"),
        (100, "AcDbTextStyleTableRecord"), (2, "PLAN"), (70, "0"), (40, "0"), (41, "1"), (50, "0"), (71, "0"), (3, "isocp.shx")],
        vec![(0, "ENDTAB")]]);
    let blocks = [("*Model_Space", "1F", "22"), ("*Paper_Space", "1B", "1E"), ("UNUSED", "2F", "0")];
    out.push(vec![(0, "TABLE"), (2, "BLOCK_RECORD"), (70, "3")]);
    for (name, handle, layout) in blocks {
        out.push(vec![(0, "BLOCK_RECORD"), (5, handle), (100, "AcDbSymbolTableRecord"), (100, "AcDbBlockTableRecord"),
            (2, name), (340, layout)]);
    }
    out.extend([vec![(0, "ENDTAB")], end(), section("BLOCKS")]);
    for (name, handle, _) in blocks {
        out.push(vec![(0, "BLOCK"), (330, handle), (100, "AcDbEntity"), (8, "0"), (100, "AcDbBlockBegin"), (2, name),
            (70, "0"), (10, "0"), (20, "0"), (30, "0"), (3, name)]);
        if name == "UNUSED" { // far away and large, but nowhere to be seen
            out.push(vec![(0, "CIRCLE"), (330, handle), (100, "AcDbEntity"), (8, "0"), (100, "AcDbCircle"), (10, "9999"),
                (20, "9999"), (40, "5000")]);
        }
        out.push(vec![(0, "ENDBLK"), (330, handle), (100, "AcDbEntity"), (8, "0"), (100, "AcDbBlockEnd")]);
    }
    out.extend([end(), section("ENTITIES")]);
    for entity in entities {
        let (kind, values) = entity.split_once(' ').unwrap();
        let mut codes = vec![(0, kind), (330, if paper { "1B" } else { "1F" }), (100, "AcDbEntity")];
        codes.extend(paper.then_some((67, "1")));
        codes.extend(values.split(" | ").map(|v| v.split_once('=').unwrap()).map(|(code, v)| (code.parse().unwrap(), v)));
        out.push(codes);
    }
    out.extend([end(), section("OBJECTS")]);
    out.push(vec![(0, "DICTIONARY"), (5, "C"), (330, "0"), (100, "AcDbDictionary"), (3, "ACAD_LAYOUT"), (350, "1A")]);
    out.push(vec![(0, "DICTIONARY"), (5, "1A"), (330, "C"), (100, "AcDbDictionary"), (3, "Layout1"), (350, "1E"),
        (3, "Model"), (350, "22")]);
    for (name, handle, order, block) in [("Model", "22", "0", "1F"), ("Layout1", "1E", "1", "1B")] {
        out.push(vec![(0, "LAYOUT"), (5, handle), (330, "1A"), (100, "AcDbPlotSettings"), (1, ""), (100, "AcDbLayout"),
            (1, name), (70, "1"), (71, order), (330, block)]);
    }
    out.extend([end(), vec![(0, "EOF")]]);
    out.iter().flatten().map(|(code, value)| format!("{code}\n{value}\n")).collect()
}

/// A plate of 200 x 80 with a round hole and a text, `far` from the origin
fn drawing(far: f64, paper: bool) -> String {
    let [right, top, x, y, text] = [200.0, 80.0, 50.0, 40.0, 100.0].map(|v| far + v);
    dxf(&[
        &format!("LWPOLYLINE 8=0 | 100=AcDbPolyline | 90=4 | 70=1 | 10={far} | 20={far} | 10={right} | 20={far} | 10={right} \
            | 20={top} | 10={far} | 20={top}"),
        &format!("CIRCLE 8=0 | 62=2 | 100=AcDbCircle | 10={x} | 20={y} | 30=0 | 40=10"),
        &format!("TEXT 8=0 | 100=AcDbText | 10={text} | 20={y} | 30=0 | 40=10 | 1=Flange M8 | 100=AcDbText"),
    ], paper)
}

#[test]
fn drawing_size_text_and_sharp_details() {
    for far in [0.0, 5e6] {
        let mut sheet = Sheet::new("a.dxf", drawing(far, false));
        assert_eq!(sheet.facts(), json!({"sheet": true, "size": [200.0, 80.0], "unit": "mm", "pages": 1, "text": "Flange M8"}));
        let pages = sheet.pages();
        let [w, h] = pages[0];
        assert_eq!(pages.len(), 1);
        all_near(&[w, h], &[212.0, 92.0], 1e-3);
        let whole = grey(&sheet.draw(0, 1060, WHOLE, 0).unwrap());
        // 6 mm margin at 5 pixels for each mm
        assert!((30..35).any(|y| is_dark(&whole, 500, y)) && !(50..100).any(|y| is_dark(&whole, 500, y)));
        // A closer look at the circle: still a thin, round line in the right place
        let area = [(6.0 + 38.0) / w, (h - 6.0 - 52.0) / h, (6.0 + 62.0) / w, (h - 6.0 - 28.0) / h];
        let close = grey(&sheet.draw(0, 1000, area, 0).unwrap());
        let across: Vec<u32> = (0..1000).filter(|x| is_dark(&close, *x, 500)).collect();
        assert!(across.len() < 10);
        near(f64::from(across[0]), 1000.0 * 2.0 / 24.0, 3.0);
        near(f64::from(across[across.len() - 1]), 1000.0 * 22.0 / 24.0, 3.0);
    }
}

#[test]
fn drawing_on_a_paper_layout_and_empty_drawing() {
    assert_eq!(Sheet::new("a.dxf", drawing(0.0, true)).facts()["size"], json!([200.0, 80.0]));
    assert!(Reader::new().show("a.dxf", dxf(&[], false)).unwrap_err().contains("empty"));
}

/// Cyrillic letters in a font that this computer does not have, changes of the font inside a text, and one seen from behind
#[test]
fn texts_in_a_drawing() {
    let mut sheet = Sheet::new("a.dxf", dxf(&[
        "TEXT 8=0 | 100=AcDbText | 10=0 | 20=0 | 30=0 | 40=10 | 1=Фланец | 7=PLAN | 100=AcDbText",
        r"MTEXT 8=0 | 100=AcDbMText | 10=0 | 20=40 | 30=0 | 40=10 | 41=200 | 71=1 | 1={\fTahoma|b0|i0;Отвор} \C1;8x",
        "TEXT 8=0 | 100=AcDbText | 10=-100 | 20=0 | 30=0 | 40=10 | 1=back | 210=0 | 220=0 | 230=-1 | 100=AcDbText",
    ], false));
    let facts = sheet.facts();
    assert_eq!(facts["text"], "Фланец Отвор 8x back");
    near(facts["size"][0].as_f64().unwrap(), 98.0, 2.0); // ends where the last text begins
    near(facts["size"][1].as_f64().unwrap(), 42.0, 4.0);
    let picture = sheet.draw(0, 1000, WHOLE, 0).unwrap();
    let (ink, middle) = (grey(&picture), picture.height() / 2);
    for rows in [0..middle, middle..picture.height()] { // letters with an area
        assert!(rows.flat_map(|y| (0..400).map(move |x| (x, y))).filter(|(x, y)| is_dark(&ink, *x, *y)).count() > 2000);
    }
    assert!(picture.pixels().filter(|p| i32::from(p.0[0]) - i32::from(p.0[1]) > 100).count() > 300);
}

#[test]
fn lines_without_an_end_and_hidden_things() {
    let mut sheet = Sheet::new("a.dxf", dxf(&[
        "LINE 8=0 | 100=AcDbLine | 10=0 | 20=0 | 30=0 | 11=100 | 21=0 | 31=0",
        "LINE 8=0 | 100=AcDbLine | 10=0 | 20=50 | 30=0 | 11=100 | 21=50 | 31=0",
        "XLINE 8=0 | 100=AcDbXline | 10=0 | 20=25 | 30=0 | 11=1 | 21=0 | 31=0",
        "CIRCLE 8=OFF | 100=AcDbCircle | 10=500 | 20=500 | 30=0 | 40=5",
        "CIRCLE 8=Defpoints | 100=AcDbCircle | 10=900 | 20=500 | 30=0 | 40=5",
    ], false));
    assert_eq!(sheet.facts()["size"], json!([100.0, 50.0]));
    let ink = grey(&sheet.draw(0, 1060, WHOLE, 0).unwrap());
    let middle = ink.height() / 2;
    assert!((100..900).all(|x| (middle - 2..middle + 3).any(|y| is_dark(&ink, x, y))));
}

// ---- PDF ----

/// `body`: what is on the first page. `pages`: their sizes in points
fn pdf(body: &str, pages: &[(u32, u32)], rotate: u32) -> String {
    let kids: String = (0..pages.len()).map(|i| format!("{} 0 R ", 5 + i)).collect();
    let mut parts = vec!["<</Type/Catalog/Pages 2 0 R>>".to_string(),
        format!("<</Type/Pages/Kids[{kids}]/Count {}>>", pages.len()),
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".into(),
        format!("<</Length {}>>stream\n{body}\nendstream", body.len())];
    parts.extend(pages.iter().enumerate().map(|(i, (w, h))| {
        let contents = if i == 0 { "/Contents 4 0 R" } else { "" };
        format!("<</Type/Page/Parent 2 0 R/Rotate {rotate}/MediaBox[0 0 {w} {h}]/Resources<</Font<</F1 3 0 R>>>>{contents}>>")
    }));
    let (mut out, mut places) = ("%PDF-1.4\n".to_string(), String::new());
    for (i, part) in parts.iter().enumerate() {
        places += &format!("{:010} 00000 n \n", out.len());
        out += &format!("{} 0 obj{part}\nendobj\n", i + 1);
    }
    let (count, start) = (parts.len() + 1, out.len());
    format!("{out}xref\n0 {count}\n0000000000 65535 f \n{places}trailer<</Size {count}/Root 1 0 R>>\nstartxref\n{start}\n%%EOF")
}

fn two_pages() -> Sheet {
    let body = "2 w 20 20 200 80 re S BT /F1 30 Tf 60 50 Td (Flange M8) Tj ET";
    Sheet::new("a.pdf", pdf(body, &[(300, 150), (100, 200)], 0))
}

#[test]
fn pages_of_a_pdf() {
    let mut sheet = two_pages();
    assert_eq!(sheet.facts(),
        json!({"sheet": true, "size": [105.83, 52.92], "unit": "mm", "pages": 2, "text": "Flange M8"}));
    assert_eq!(sheet.pages(), [[105.83, 52.92], [35.28, 70.56]]);
    assert_eq!(sheet.draw(1, 300, WHOLE, 0).unwrap().dimensions(), (300, 600));
    let part = sheet.draw(0, 400, [0.25, 0.25, 0.75, 0.75], 0).unwrap();
    let whole = sheet.draw(0, 800, WHOLE, 0).unwrap();
    let cut = crop_imm(&whole, 200, whole.height() / 4, 400, part.height()).to_image();
    assert!(difference(&grey(&part), &grey(&cut)) < 6.0);
    let large = sheet.draw(0, 1_000_000, WHOLE, 0).unwrap();
    assert!((20_000_000..24_300_000).contains(&(large.width() * large.height())));
    sheet.draw(2, 300, WHOLE, 0).unwrap_err();
}

#[test]
fn broken_flat_files_give_a_reason() {
    for name in ["a.pdf", "a.dxf"] {
        assert!(!Reader::new().show(name, "nonsense".repeat(50)).unwrap_err().is_empty());
    }
}

#[test]
fn a_turned_page_shows_the_same_as_the_whole_page_turned() {
    let mut sheet = two_pages();
    let mut expected = sheet.draw(0, 1060, WHOLE, 0).unwrap();
    for quarters in 0..4 {
        let (w, h) = expected.dimensions();
        let (width, height) = (w / 4, h * 3 / 4);
        let fit = |p: &RgbaImage| grey(&resize(p, width, height, FilterType::CatmullRom));
        let part = fit(&sheet.draw(0, width, [0.5, 0.25, 0.75, 1.0], quarters).unwrap());
        let wanted = fit(&crop_imm(&expected, w / 2, h / 4, width, height).to_image());
        assert!(wanted.pixels().any(|p| p.0[0] < 200) && difference(&part, &wanted) < 6.0);
        expected = rotate270(&expected); // counter-clockwise by a quarter
    }
}

#[test]
fn text_is_put_upright() {
    /// The beginning of a text at an angle, on a page that turns it once more
    fn seen(angle: u32, rotate: u32) -> Vec<bool> {
        let (s, c) = f64::from(angle).to_radians().sin_cos();
        let body = format!("BT /F1 20 Tf {c:.6} {s:.6} {:.6} {c:.6} 150 150 Tm (Bracket upper) Tj ET", -s);
        let mut sheet = Sheet::new("a.pdf", pdf(&body, &[(300, 300)], rotate));
        let turn = sheet.facts()["upright"].as_u64().unwrap_or(0);
        let picture = sheet.draw(0, 300, WHOLE, turn).unwrap();
        let ink = grey(&picture);
        let [left, top, ..] = bounds(&image::DynamicImage::ImageLuma8(ink.clone()).into_rgba8(), |p| p[0] < 200);
        crop_imm(&ink, left, top, 120, 16).to_image().pixels().map(|p| p.0[0] < 200).collect()
    }
    let wanted = seen(0, 0);
    assert_eq!(wanted.len(), 120 * 16);
    for angle in [0, 90, 180, 270] {
        for rotate in [0, 90, 180, 270] {
            let same = seen(angle, rotate).iter().zip(&wanted).filter(|(a, b)| a == b).count();
            assert!(same as f64 > 0.9 * wanted.len() as f64, "{angle} {rotate}");
        }
    }
}
