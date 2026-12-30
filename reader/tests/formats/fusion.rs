//! Fusion files. The one used here is made from scratch: a cylinder, 20 mm wide and 30 mm high, in a small design.

use std::collections::BTreeMap;
use std::f64::consts::PI;

use serde_json::json;

use crate::support::{all_near, near, png, zip, Found, Model, Reader};

const HERE: &str = "11111111-2222-3333-4444-555555555555";
const OTHER: &str = "99999999-2222-3333-4444-555555555555";
const LOOK: &str = "ABCDEF01-2222-3333-4444-555555555555";
const VOLUME: f64 = PI * 100.0 * 30.0;

/// Bytes with a way to write the values that these files hold
#[derive(Clone, Default)]
struct Bytes(Vec<u8>);

impl Bytes {
    fn raw(mut self, data: &[u8]) -> Self {
        self.0.extend(data);
        self
    }

    fn zeros(self, count: usize) -> Self {
        self.raw(&vec![0; count])
    }

    fn number(self, value: u32) -> Self {
        self.raw(&value.to_le_bytes())
    }

    fn long(self, value: u64) -> Self {
        self.raw(&value.to_le_bytes())
    }

    fn real(self, value: f64) -> Self {
        self.raw(&value.to_le_bytes())
    }

    fn text(self, value: &str) -> Self {
        self.number(value.len() as u32).raw(value.as_bytes())
    }

    /// Text with two bytes for each letter
    fn wide(self, value: &str) -> Self {
        let letters: Vec<u8> = value.encode_utf16().flat_map(u16::to_le_bytes).collect();
        self.number(value.len() as u32).raw(&letters)
    }

    fn link(self, number: u64) -> Self {
        self.raw(&[1]).long(number)
    }
}

fn bytes() -> Bytes {
    Bytes::default()
}

// ---- The solids ----

enum Value {
    /// To another record
    Pointer(i64),
    Whole(i64),
    Real(f64),
    Yes(bool),
    Place([f64; 3]),
    Direction([f64; 3]),
}

use Value::{Direction, Place, Pointer, Real, Whole, Yes};

const NONE: Value = Pointer(-1);
const UP: Value = Direction([0.0, 0.0, 1.0]);
const X: Value = Direction([1.0, 0.0, 0.0]);

fn record(kind: &str, values: &[Value]) -> Vec<u8> {
    let start = bytes().raw(&[0x0d, kind.len() as u8]).raw(kind.as_bytes());
    let place = |out: Bytes, code: u8, v: &[f64; 3]| v.iter().fold(out.raw(&[code]), |out, v| out.real(*v));
    values.iter().fold(start, |out, value| match value {
        Pointer(v) => out.raw(&[0x0c]).raw(&v.to_le_bytes()),
        Whole(v) => out.raw(&[0x04]).raw(&v.to_le_bytes()),
        Real(v) => out.raw(&[0x06]).real(*v),
        Yes(v) => out.raw(&[if *v { 0x0a } else { 0x0b }]),
        Place(v) => place(out, 0x13, v),
        Direction(v) => place(out, 0x14, v),
    }).raw(&[0x11]).0
}

/// The records of a body from number `first` on. `surface`: the kind of its side
fn cylinder(first: usize, key: i64, surface: &str) -> Vec<Vec<u8>> {
    let at = |i: usize| (first + i) as i64;
    let to = |i: usize| Pointer(at(i));
    let [body, lump, shell, side, top, bottom] = [0, 1, 2, 3, 4, 5];
    let (loops, sides, edges, corners, points, circles, faces) = (6, 10, 14, 16, 18, 20, 22);
    let mut out = vec![
        record("body", &[NONE, NONE, to(lump), NONE, Whole(key)]),
        record("lump", &[NONE, NONE, NONE, to(shell), to(body)]),
        record("shell", &[NONE, NONE, NONE, NONE, to(side), NONE, to(lump)]),
        record("face", &[NONE, NONE, to(top), to(loops), to(shell), NONE, to(faces), Yes(false)]),
        record("face", &[NONE, NONE, to(bottom), to(loops + 2), to(shell), NONE, to(faces + 1), Yes(false)]),
        record("face", &[NONE, NONE, NONE, to(loops + 3), to(shell), NONE, to(faces + 2), Yes(true)]),
    ];
    // The side has a ring at the bottom and one at the top. Each cap has one of them, the other way round.
    // Edge, face, the same ring on the other face, backwards, next ring of the face
    let around = [(0, side, 3, false, Some(loops + 1)), (1, side, 2, true, None), (1, top, 1, false, None),
        (0, bottom, 0, true, None)];
    out.extend(around.iter().enumerate().map(|(i, (_, face, _, _, after))| {
        record("loop", &[NONE, NONE, after.map_or(NONE, to), to(sides + i), to(*face)])
    }));
    out.extend(around.iter().enumerate().map(|(i, (edge, _, other, back, _))| record("coedge", &[NONE, NONE, to(sides + i),
        to(sides + i), to(sides + other), to(edges + edge), Yes(*back), to(loops + i)])));
    out.extend([0, 1].map(|i| record("edge", &[NONE, NONE, to(corners + i), to(corners + i), to(sides + 1 - i),
        to(circles + i), Real(0.0), Real(2.0 * PI), Yes(false)])));
    out.extend([0, 1].map(|i| record("vertex", &[NONE, NONE, to(edges + i), to(points + i)])));
    out.extend([3.0, 0.0].map(|z| record("point", &[Place([1.0, 0.0, z])])));
    out.extend([3.0, 0.0].map(|z| record("ellipse", &[Place([0.0, 0.0, z]), UP, X, Real(1.0)])));
    out.push(if surface == "barrel" {
        record("torus", &[Place([0.0, 0.0, 1.5]), UP, X, Real(-1.0), Real(2.5)])
    } else {
        record(surface, &[Place([0.0; 3]), UP, X, Real(1.0), Real(0.0), Real(1.0)])
    });
    out.extend([3.0, 0.0].map(|z| record("plane", &[Place([0.0, 0.0, z]), UP, X])));
    out
}

fn solids(bodies: &[(i64, &str)]) -> Vec<u8> {
    let mut records = vec![record("asmheader", &[])];
    for (key, surface) in bodies {
        records.extend(cylinder(records.len(), *key, surface));
    }
    let head = [1, 0, 1, 0].iter().fold(bytes().raw(b"ASM BinaryFile8"), |out, v| out.long(*v));
    let first = head.raw(&b"\x07\x01x".repeat(3)).raw(&[&[6][..], &[0; 8]].concat().repeat(3));
    first.raw(&records.concat()).0
}

// ---- The design ----

/// How a body looks: a colour, a material from the library, or nothing special
enum Look<'a> {
    Plain,
    Red,
    Material(&'a str),
}

fn body(shown: bool, look: &Look) -> Bytes {
    let color = |out: Bytes, red: f32| [red, 0.0, 0.0, 1.0].iter().fold(out, |out, v| out.raw(&v.to_le_bytes())).link(1);
    let out = match look {
        Look::Plain => bytes().zeros(6),
        Look::Red => color(bytes().zeros(6), 1.0).raw(&[0, 0, 1]).wide(&format!("{OTHER}_Post2015$")),
        Look::Material(name) => color(bytes().zeros(6), 0.0).raw(&[0, 0, 0]).wide(&format!("{name}_Post2015$")),
    };
    (0..4).fold(out.raw(&[1, u8::from(shown)]), |out, _| out.real(-1.0)).raw(&[0, 0, 0x80, 0x3f])
}

/// A place that is moved along x, in centimetres
fn moved(x: f64) -> Bytes {
    [1., 0., 0., x, 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.].iter().fold(bytes(), |out, v| out.real(*v))
}

/// The positions of a copy along x, of which the last but one is the present one
fn history(first: u64, places: &[Option<f64>]) -> Bytes {
    let start = bytes().zeros(18).raw(&[3]).number(1).number(1).link(2).raw(&[0, 1, 1, 0, 0, 0]).link(3).zeros(2)
        .number(places.len() as u32 - 2).number(places.len() as u32);
    places.iter().fold(start, |out, place| {
        let out = out.raw(&[1, 0]).link(first).zeros(2);
        match place {
            None => out.raw(&[1]),
            Some(x) => out.raw(&[0]).raw(&moved(*x).0),
        }
    }).raw(&[3, 0, 0, 0])
}

/// A library with one blue appearance, in pages of 64 bytes
fn materials(name: &str) -> Vec<u8> {
    let entry = ["PrismOpaqueSchema", name, "Prism-1", OTHER].iter().fold(bytes(), |out, v| out.text(v)).zeros(8);
    let entry = [0.0, 0.0, 1.0, 1.0].iter().fold(entry, |out, v| out.real(*v)).0;
    let pages: Vec<&[u8]> = entry.chunks(56).collect();
    let table = pages.iter().enumerate().fold(bytes().number(64).number(u32::MAX).number(u32::MAX).number(0), |out, (i, page)| {
        let after = if i + 1 < pages.len() { i as u32 + 1 } else { u32::MAX };
        out.number(after).raw(&(page.len() as u16).to_le_bytes()).raw(&u16::from(i == 0).to_le_bytes()).raw(page)
            .zeros(56 - page.len())
    });
    zip(&[("1/AssetData/InstanceProperties.bin", &table.0)])
}

/// One component with three bodies of which one is hidden and one deleted. It is used twice, 100 mm apart
struct Design<'a> {
    surface: &'a str,
    name: &'a str,
    /// Another design that is used in this one
    linked: Option<&'a str>,
    /// With a stored picture
    picture: bool,
    moves: &'a [Option<f64>],
    look: Look<'a>,
    copies: bool,
}

impl Default for Design<'_> {
    fn default() -> Self {
        Design { surface: "cone", name: HERE, linked: None, picture: false, moves: &[], look: Look::Red, copies: true }
    }
}

impl Design<'_> {
    fn file(&self) -> Vec<u8> {
        let blob = format!("BREP.{HERE}.smbh");
        let instances = bytes().text("ComponentInstancesRoot");
        let mut things = BTreeMap::from([
            (1, bytes().zeros(4)),
            (2, bytes().text("ComponentsRoot").link(10).link(13)),
            (3, if self.copies { instances.link(30).link(31) } else { instances }),
            (10, bytes().zeros(2).link(11).wide(self.name)),
            (13, bytes().zeros(2)),
            (11, bytes().zeros(2).link(12).link(20).link(21)),
            (12, [5, 20, 9, 21, 7, 22].iter().fold(bytes().zeros(6).number(3), |out, v| out.long(*v)).wide(&blob)),
            (20, body(true, &self.look)),
            (21, body(false, &Look::Plain)),
            (22, body(true, &Look::Plain)),
            (30, bytes().zeros(2).link(10).raw(&[0, 0, 1])),
            (31, bytes().zeros(2).link(10).zeros(3).raw(&moved(10.0).0)),
        ]);
        let mut more = |number: u64, link| {
            let old = things.remove(&number).unwrap();
            things.insert(number, old.link(link));
        };
        if self.linked.is_some() {
            more(3, 32);
        }
        if !self.moves.is_empty() {
            more(31, 40);
            things.extend([(40, bytes().zeros(2)), (41, history(40, self.moves))]);
        }
        if let Some(linked) = self.linked {
            things.insert(32, bytes().wide(linked).link(13).raw(&[1]).zeros(9).text(HERE).raw(&[0, 1]));
        }
        let (mut places, mut bulk) = (bytes(), bytes());
        for (number, thing) in &things {
            places = places.long(*number).long(bulk.0.len() as u64);
            bulk = bulk.raw(&thing.0);
        }
        let meta = bytes().text("a").zeros(4).wide("b").zeros(16).text("Design").text("").zeros(16)
            .number(things.len() as u32).raw(&places.0).zeros(4);
        let bulk = bytes().text("a").zeros(8).raw(&bulk.0);
        let solids = solids(&[(5, self.surface), (9, "cone"), (7, "cone")]);
        let blob = format!("Part[Active]/Breps.BlobParts/{blob}");
        let (library, picture) = (materials(&format!("{LOOK}_Post2015_Post2015")), png(40, 40, [255, 0, 0]));
        let mut files: Vec<(&str, &[u8])> = vec![("Part[Active]/FusionDesign1/MetaStream.dat", &meta.0),
            ("Part[Active]/FusionDesign1/BulkStream.dat", &bulk.0), (&blob, &solids)];
        if matches!(self.look, Look::Material(_)) {
            files.push(("Part[Active]/ProteinAssets.BlobParts/1.protein", &library));
        }
        if self.picture {
            files.push(("Design 1/Previews/small.png", &picture));
        }
        zip(&files)
    }
}

pub fn plain() -> Vec<u8> {
    Design::default().file()
}

/// Two designs in one file, of which "main" is the one to show. `ids`: how the file names the other one, if it says what
/// it is there for
fn package(other: &[u8], main: &[u8], ids: Option<[serde_json::Value; 2]>) -> Vec<u8> {
    let roles = ids.map(|[first, second]| json!({"designDescription": {"designGraphs": [{"designObjects": [
        {"id": first, "relativePath": "other.f3d"}, {"id": second, "relativePath": "main.f3d"},
        {"id": "design", "references": [{"relationships": [{"id": first, "metadata": {"neutronRole": OTHER}}]}]},
    ]}]}}).to_string());
    let mut files: Vec<(&str, &[u8])> =
        vec![("other.f3d", other), ("main.f3d", main), ("Manifest.json", br#"{"root": "main.f3d"}"#)];
    files.extend(roles.as_ref().map(|r| ("DesignDescription.json", r.as_bytes())));
    zip(&files)
}

fn read(data: &[u8]) -> Found {
    Reader::new().model("a.f3d", data).unwrap()
}

/// The lowest and highest corner, in millimetres
fn extent(found: &Found) -> [[f64; 3]; 2] {
    Model::new(&found.model).bounds().map(|corner| corner.map(|v| 1000.0 * v))
}

/// The colours in a model, which holds them as intensities of light
fn colors(found: &Found) -> Vec<[f64; 3]> {
    let document = Model::new(&found.model).document;
    let materials = document["materials"].as_array().into_iter().flatten();
    materials.filter_map(|m| serde_json::from_value::<[f64; 4]>(m["pbrMetallicRoughness"]["baseColorFactor"].clone()).ok())
        .map(|[r, g, b, _]| [r, g, b].map(f64::round)).collect()
}

#[test]
fn solids_with_their_places_and_colors() {
    let found = read(&Design::default().file());
    assert!(!found.has("missing_faces") && !found.has("missing_links"));
    assert_eq!(found.facts["faces"], 6); // one of the three bodies is hidden and one deleted
    near(found.number("volume"), 2.0 * VOLUME, 2e-3 * VOLUME);
    let [low, high] = extent(&found);
    all_near(&low, &[-10.0, -10.0, 0.0], 0.1);
    all_near(&high, &[110.0, 10.0, 30.0], 0.1);
    assert_eq!(colors(&found), [[1.0, 0.0, 0.0]]);
}

#[test]
fn linked_designs_come_from_the_package() {
    let main = Design { linked: Some(OTHER), ..Design::default() }.file();
    assert_eq!(read(&main).facts["missing_links"], 1);
    let found = read(&package(&Design { name: OTHER, ..Design::default() }.file(), &main, None));
    assert!(!found.has("missing_links") && found.facts["faces"] == 9);
}

#[test]
fn linked_designs_are_also_found_by_their_role() {
    let main = Design { linked: Some(OTHER), ..Design::default() }.file();
    let other = Design { name: "55555555-4444-3333-2222-111111111111", ..Design::default() }.file();
    assert_eq!(read(&package(&other, &main, None)).facts["missing_links"], 1);
    for ids in [[json!(7), json!(8)], [json!("other"), json!("main")]] { // Fusion itself writes numbers
        let found = read(&package(&other, &main, Some(ids)));
        assert!(!found.has("missing_links") && found.facts["faces"] == 9);
    }
}

#[test]
fn moved_copies_stand_where_they_are_now() {
    let found = read(&Design { moves: &[Some(10.0), None, Some(20.0), Some(30.0)], ..Design::default() }.file());
    let [low, high] = extent(&found);
    all_near(&[low[0], high[0]], &[-10.0, 210.0], 0.1);
}

#[test]
fn colors_from_the_library_of_materials() {
    let look = |name| colors(&read(&Design { look: Look::Material(name), ..Design::default() }.file()));
    assert_eq!(look(LOOK), [[0.0, 0.0, 1.0]]);
    assert!(look(HERE).is_empty());
}

/// The wall is bent outwards like a barrel. The outside of the ring would be far bigger
#[test]
fn inside_of_a_ring_that_overlaps_itself() {
    let found = read(&Design { surface: "barrel", ..Design::default() }.file());
    let slices = (0..2000).map(|i| (f64::from(i) + 0.5) * 3.0 / 2000.0 - 1.5);
    let volume: f64 = slices.map(|h| PI * ((2.5f64.powi(2) - h * h).sqrt() - 1.0).powi(2) * 3000.0 / 2000.0).sum();
    assert!(!found.has("missing_faces"));
    near(found.number("volume"), 2.0 * volume, 0.02 * volume);
}

#[test]
fn names_of_components_and_bodies() {
    let data = Design { name: "Rear brace v2", ..Design::default() }.file();
    assert_eq!(Reader::new().names("a.f3d", data), ["Rear brace"]);
}

#[test]
fn thumbnail_and_facts() {
    let found = Reader::new().show("a.f3d", Design { linked: Some(OTHER), ..Design::default() }.file()).unwrap();
    assert_eq!((&found.facts["unit"], &found.facts["missing_links"]), (&json!("mm"), &json!(1)));
    all_near(&found.size(), &[120.0, 20.0, 30.0], 0.1);
    near(found.number("volume"), 2.0 * VOLUME, 2e-3 * VOLUME);
    assert!(!found.model.is_empty() && found.seen().width() > 0);
}

#[test]
fn faces_that_cannot_be_read_are_counted() {
    let found = read(&Design { surface: "unheard", ..Design::default() }.file());
    assert_eq!((&found.facts["missing_faces"], &found.facts["faces"]), (&json!(1), &json!(4)));
}

#[test]
fn broken_files() {
    let whole = Design::default().file();
    for data in [&b"PK\x03\x04 broken"[..], b"", &whole[..whole.len() - 300]] {
        assert!(!Reader::new().show("a.f3d", data).unwrap_err().is_empty());
    }
}

#[test]
fn stored_picture_if_there_is_no_solid() {
    let found = Reader::new().show("a.f3d", Design { picture: true, copies: false, ..Design::default() }.file()).unwrap();
    assert!(found.facts["picture_only"] == true && found.facts["reason"].as_str().unwrap().contains("no solid"));
    assert_eq!(found.seen().dimensions(), (40, 40));
}
