//! The ready-made 3D copies that let a STEP file open at once. They take nearly all the space of the index, so they are
//! stored in one of two smaller forms:
//!
//! plain    the GLB file, compressed. Exactly the same after unpacking.
//! compact  positions and directions rounded to 16 bits before compressing. A position moves by less than 1/65,000 of
//!          the size of its part.

use std::io::{self, ErrorKind, Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use flate2::Compression;
use serde_json::{json, Value};

use crate::safety::Guard;
use crate::scan::nanoseconds;

const MAGIC: &[u8] = b"CADSMALL1";
const LEVEL: Compression = Compression::new(6);
/// Numbers in a component of a GLB file
const FLOAT: u64 = 5126;
const LONG: u64 = 5125;
const SHORT: u64 = 5123;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Plain,
    Compact,
    /// No copies are kept
    None,
}

impl Form {
    pub fn chosen(name: &str) -> Option<Self> {
        [Self::Plain, Self::Compact, Self::None].into_iter().find(|f| f.name() == name)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Compact => "compact",
            Self::None => "none",
        }
    }

    fn suffix(self) -> Option<&'static str> {
        match self {
            Self::Plain => Some(".glb.gz"),
            Self::Compact => Some(".small"),
            Self::None => None,
        }
    }
}

const STORED: [Form; 2] = [Form::Plain, Form::Compact];

/// Bytes that a copy takes in each form, stored or not
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sizes {
    pub plain: u64,
    pub compact: u64,
}

impl Sizes {
    pub fn of(&self, form: Form) -> u64 {
        match form {
            Form::Plain => self.plain,
            Form::Compact => self.compact,
            Form::None => 0,
        }
    }
}

pub fn compress(glb: &[u8]) -> Vec<u8> {
    let mut packer = flate2::write::GzEncoder::new(Vec::new(), LEVEL);
    packer.write_all(glb).and_then(|()| packer.finish()).expect("writing to memory")
}

pub fn decompress(packed: &[u8]) -> io::Result<Vec<u8>> {
    let mut glb = Vec::new();
    flate2::read::GzDecoder::new(packed).read_to_end(&mut glb)?;
    Ok(glb)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Position,
    Normal,
    Index,
    ShortIndex,
}

impl Kind {
    fn name(self) -> &'static str {
        ["POSITION", "NORMAL", "INDEX", "SHORT INDEX"][self as usize]
    }

    fn named(name: &str) -> Option<Self> {
        [Self::Position, Self::Normal, Self::Index, Self::ShortIndex].into_iter().find(|k| k.name() == name)
    }

    /// Bytes for each entry
    fn width(self) -> usize {
        [12, 12, 4, 2][self as usize]
    }
}

/// Where the GLB file holds lists of numbers: (kind, offset, count), sorted, without overlaps. None if it is not one
fn numbers(glb: &[u8]) -> Option<Vec<(Kind, usize, usize)>> {
    let size = u32::from_le_bytes(*glb.get(12..)?.first_chunk()?) as usize;
    let doc: Value = serde_json::from_slice(glb.get(20..20 + size)?).ok()?;
    let start = 28 + size;
    let mut found = Vec::new();
    let mut add = |kind: Option<Kind>, accessor: &Value| {
        let about = &doc["accessors"][accessor.as_u64()? as usize];
        if about["bufferView"].is_null() || !about["sparse"].is_null() {
            return None;
        }
        let view = &doc["bufferViews"][about["bufferView"].as_u64()? as usize];
        let number = about["componentType"].as_u64()?;
        let kind = kind.unwrap_or(if number == SHORT { Kind::ShortIndex } else { Kind::Index });
        let usual = match kind {
            Kind::Position | Kind::Normal => ("VEC3", FLOAT),
            Kind::Index => ("SCALAR", LONG),
            Kind::ShortIndex => ("SCALAR", SHORT),
        };
        let packed = view["byteStride"].as_u64().is_none_or(|s| s as usize == kind.width());
        let count = about["count"].as_u64()? as usize;
        if (about["type"].as_str()?, number) != usual || !packed || count == 0 {
            return None;
        }
        let offset = |v: &Value| v["byteOffset"].as_u64().unwrap_or(0) as usize;
        let at = start + offset(view) + offset(about);
        (at + count * kind.width() <= glb.len()).then(|| found.push((kind, at, count)))
    };
    for part in doc["meshes"].as_array().into_iter().flatten().filter_map(|m| m["primitives"].as_array()).flatten() {
        add(Some(Kind::Position), &part["attributes"]["POSITION"]);
        add(Some(Kind::Normal), &part["attributes"]["NORMAL"]);
        add(None, &part["indices"]);
    }
    found.sort_by_key(|&(_, at, _)| at);
    let mut end = 0;
    found.retain(|&(kind, at, count)| {
        let free = at >= end;
        if free {
            end = at + count * kind.width();
        }
        free
    });
    Some(found)
}

/// Neighbouring numbers are alike: store the differences, first all low bytes, then all high bytes. `columns` numbers
/// belong together, `width` is the size of one
fn planes(values: &[u32], columns: usize, width: usize) -> Vec<u8> {
    let count = values.len();
    let rows = count / columns;
    let mut out = vec![0; count * width];
    for column in 0..columns {
        let mut last = 0;
        for row in 0..rows {
            let value = values[row * columns + column];
            let step = value.wrapping_sub(last).to_le_bytes();
            last = value;
            for (plane, byte) in step[..width].iter().enumerate() {
                out[plane * count + column * rows + row] = *byte;
            }
        }
    }
    out
}

fn from_planes(data: &[u8], columns: usize, width: usize) -> Vec<u32> {
    let count = data.len() / width;
    let rows = count / columns;
    let most = if width == 2 { 0xffff } else { u32::MAX };
    let mut values = vec![0; count];
    for column in 0..columns {
        let mut last = 0u32;
        for row in 0..rows {
            let step = (0..width).fold(0, |s, plane| s | u32::from(data[plane * count + column * rows + row]) << (8 * plane));
            last = last.wrapping_add(step) & most;
            values[row * columns + column] = last;
        }
    }
    values
}

fn shrink(glb: &[u8]) -> Vec<u8> {
    let (mut ranges, mut body, mut end) = (Vec::new(), Vec::new(), 0);
    for (kind, at, count) in numbers(glb).unwrap_or_default() {
        let data = &glb[at..at + count * kind.width()];
        let (mut low, mut high) = (Value::Null, Value::Null);
        let packed = match kind {
            Kind::Index => planes(&data.as_chunks().0.iter().map(|b| u32::from_le_bytes(*b)).collect::<Vec<_>>(), 1, 4),
            Kind::ShortIndex => planes(&data.as_chunks().0.iter().map(|b| u16::from_le_bytes(*b).into()).collect::<Vec<_>>(), 1, 2),
            _ => {
                let points: Vec<f64> = data.as_chunks().0.iter().map(|b| f32::from_le_bytes(*b).into()).collect();
                if points.iter().any(|v| !v.is_finite()) {
                    continue;
                }
                let (mut least, mut most) = ([-1.0; 3], [1.0; 3]);
                if kind == Kind::Position {
                    (least, most) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
                    for (n, v) in points.iter().enumerate() {
                        least[n % 3] = v.min(least[n % 3]);
                        most[n % 3] = v.max(most[n % 3]);
                    }
                }
                let rounded: Vec<u32> = points.iter().enumerate().map(|(n, v)| {
                    let size = most[n % 3] - least[n % 3];
                    ((v - least[n % 3]) / if size > 0.0 { size } else { 1.0 } * 65535.0).round_ties_even().clamp(0.0, 65535.0) as u32
                }).collect();
                (low, high) = (json!(least), json!(most));
                planes(&rounded, 3, 2)
            }
        };
        body.extend(&glb[end..at]);
        body.extend(packed);
        end = at + data.len();
        ranges.push(json!([kind.name(), at, count, low, high]));
    }
    let head = json!([glb.len(), ranges]).to_string();
    let mut packer = flate2::write::ZlibEncoder::new(MAGIC.to_vec(), LEVEL);
    [&(head.len() as u32).to_le_bytes(), head.as_bytes(), &body, &glb[end..]].iter()
        .try_for_each(|part| packer.write_all(part))
        .and_then(|()| packer.finish())
        .expect("writing to memory")
}

fn restore(packed: &[u8]) -> io::Result<Vec<u8>> {
    let damaged = || io::Error::new(ErrorKind::InvalidData, "the 3D copy is damaged");
    let mut data = Vec::new();
    flate2::read::ZlibDecoder::new(packed.strip_prefix(MAGIC).ok_or_else(damaged)?).read_to_end(&mut data)?;
    unpack(&data).ok_or_else(damaged)
}

fn unpack(data: &[u8]) -> Option<Vec<u8>> {
    let size = u32::from_le_bytes(*data.first_chunk()?) as usize;
    type Range = (String, usize, usize, Value, Value);
    let (length, ranges): (usize, Vec<Range>) =
        serde_json::from_slice(data.get(4..4 + size)?).ok()?;
    let mut rest = &data[4 + size..];
    let mut take = |n: usize| rest.split_at_checked(n).map(|(taken, left)| {
        rest = left;
        taken
    });
    let mut out = Vec::with_capacity(length);
    for (kind, at, count, low, high) in ranges {
        let kind = Kind::named(&kind)?;
        out.extend(take(at.checked_sub(out.len())?)?);
        if matches!(kind, Kind::Index | Kind::ShortIndex) {
            let width = kind.width();
            for value in from_planes(take(count * width)?, 1, width) {
                out.extend(&value.to_le_bytes()[..width]);
            }
            continue;
        }
        let (low, high): ([f64; 3], [f64; 3]) = (serde_json::from_value(low).ok()?, serde_json::from_value(high).ok()?);
        for point in from_planes(take(6 * count)?, 3, 2).as_chunks::<3>().0 {
            let mut p: [f64; 3] = std::array::from_fn(|n| low[n] + f64::from(point[n]) * ((high[n] - low[n]) / 65535.0));
            if kind == Kind::Normal {
                let length = p.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-9);
                p = p.map(|v| v / length);
            }
            out.extend(p.iter().flat_map(|v| (*v as f32).to_le_bytes()));
        }
    }
    out.extend(take(length.checked_sub(out.len())?)?);
    Some(out)
}

/// The folder with the copies
pub struct Copies {
    folder: PathBuf,
    guard: Arc<Guard>,
}

impl Copies {
    pub fn new(folder: PathBuf, guard: Arc<Guard>) -> Self {
        Self { folder, guard }
    }

    fn path(&self, id: i64, form: Form) -> PathBuf {
        self.folder.join(format!("{id}{}", form.suffix().unwrap_or_default()))
    }

    pub fn has(&self, id: i64, form: Form) -> bool {
        form != Form::None && self.path(id, form).is_file()
    }

    /// The form of the stored copy, and when it was last used
    pub fn find(&self, id: i64) -> Option<(Form, SystemTime)> {
        STORED.into_iter().find_map(|form| {
            Some((form, std::fs::metadata(self.path(id, form)).ok()?.modified().ok()?))
        })
    }

    /// The GLB file. `opened`: its owner looks at it now, so it counts as used
    pub fn read(&self, id: i64, opened: bool) -> io::Result<Option<Vec<u8>>> {
        for form in STORED {
            let path = self.path(id, form);
            let data = match std::fs::read(&path) {
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                data => data?,
            };
            if opened {
                // It may be replaced right now
                let _ = self.guard.writable(&path).and_then(|p| std::fs::File::options().write(true).open(p))
                    .and_then(|f| f.set_modified(SystemTime::now()));
            }
            return if form == Form::Plain { decompress(&data) } else { restore(&data) }.map(Some);
        }
        Ok(None)
    }

    /// Keep a model in this form, or not at all. Returns the size that each form would have
    pub fn store(&self, id: i64, form: Form, glb: &[u8], used: SystemTime) -> io::Result<Sizes> {
        let (plain, compact) = std::thread::scope(|s| {
            let plain = s.spawn(|| compress(glb));
            let compact = shrink(glb);
            (plain.join().expect("compressing"), compact)
        });
        let sizes = Sizes { plain: plain.len() as u64, compact: compact.len() as u64 };
        if form != Form::None {
            // Windows knows no time before 1970 here
            let used = self.find(id).map_or(used, |(_, last)| last.max(used)).max(UNIX_EPOCH);
            self.guard.keep(&self.path(id, form), if form == Form::Plain { &plain } else { &compact }, Some(used))?;
        }
        self.drop_except(id, form);
        Ok(sizes)
    }

    /// Remove the copies of a file in all other forms. One that is being read right now goes the next time
    pub fn drop_except(&self, id: i64, form: Form) {
        for other in STORED {
            if other != form {
                let _ = self.guard.remove(&self.path(id, other));
            }
        }
    }

    pub fn bytes(&self) -> u64 {
        self.stored().iter().map(|(_, size, _)| size).sum()
    }

    /// The most recently used first. What is being written now does not count
    fn stored(&self) -> Vec<(i64, u64, PathBuf)> {
        let mut found: Vec<_> = std::fs::read_dir(&self.folder).into_iter().flatten().flatten().filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let about = entry.metadata().ok()?;
            STORED.iter().any(|f| name.ends_with(f.suffix().unwrap_or_default()))
                .then(|| (about.modified().map_or(0, nanoseconds), about.len(), entry.path()))
        }).collect();
        found.sort_by(|a, b| b.cmp(a));
        found
    }

    /// Drop what no longer fits below the limit, starting with the copies that were not used for longest
    pub fn trim(&self, form: Form, limit: Option<u64>) {
        let mut total = 0;
        for (_, size, path) in self.stored() {
            total += size;
            if form == Form::None || limit.is_some_and(|limit| total > limit) {
                let _ = self.guard.remove(&path);
                total -= size;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// A GLB file with one mesh: points, directions and a list of corners
    fn glb(points: &[[f32; 3]], short: bool) -> Vec<u8> {
        let count = points.len();
        let mut data: Vec<u8> = points.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        data.extend(points.iter().flat_map(|_| [0.6f32, 0.0, -0.8]).flat_map(f32::to_le_bytes));
        let at = data.len();
        for n in 0..count as u32 {
            data.extend(&n.to_le_bytes()[..if short { 2 } else { 4 }]);
        }
        data.resize(data.len().next_multiple_of(4), 0);
        let accessor = |view, number, kind| json!({"bufferView": view, "componentType": number, "type": kind, "count": count});
        let doc = json!({
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1}, "indices": 2}]}],
            "accessors": [accessor(0, FLOAT, "VEC3"), accessor(1, FLOAT, "VEC3"), accessor(2, if short { SHORT } else { LONG }, "SCALAR")],
            "bufferViews": [{"byteOffset": 0}, {"byteOffset": 12 * count}, {"byteOffset": at}],
        });
        let mut doc = doc.to_string().into_bytes();
        doc.resize(doc.len().next_multiple_of(4), b' ');
        let mut out = b"glTF\x02\0\0\0\0\0\0\0".to_vec();
        for (kind, part) in [(b"JSON", &doc), (b"BIN\0", &data)] {
            out.extend((part.len() as u32).to_le_bytes());
            out.extend(kind);
            out.extend(part);
        }
        out
    }

    fn points() -> Vec<[f32; 3]> {
        (0..500).map(|n| n as f32).map(|n| [n * 0.25 - 40.0, (n * 0.1).sin() * 7.0, 3.0]).collect()
    }

    #[test]
    fn the_compact_form_is_smaller_and_nearly_the_same() {
        for short in [true, false] {
            let model = glb(&points(), short);
            let small = shrink(&model);
            assert!(small.len() < compress(&model).len());
            let back = restore(&small).unwrap();
            assert_eq!(back.len(), model.len());
            let found = numbers(&model).unwrap();
            assert_eq!(found.len(), 3);
            for (kind, at, count) in found {
                let (old, new) = (&model[at..at + count * kind.width()], &back[at..at + count * kind.width()]);
                if matches!(kind, Kind::Index | Kind::ShortIndex) {
                    assert_eq!(old, new);
                    continue;
                }
                for (a, b) in old.as_chunks().0.iter().zip(new.as_chunks().0) {
                    let value = |x: &[u8; 4]| f32::from_le_bytes(*x);
                    assert!((value(a) - value(b)).abs() < 0.002, "{} {}", value(a), value(b));
                }
            }
        }
    }

    #[test]
    fn what_cannot_be_rounded_stays_exact() {
        let mut strange = points();
        strange[3][1] = f32::NAN;
        let model = glb(&strange, false);
        assert_eq!(numbers(&restore(&shrink(&model)).unwrap()).unwrap().len(), 3);
        for data in [&b"no model at all, but longer than a header"[..], b"", b"glTF"] {
            assert_eq!(restore(&shrink(data)).unwrap(), data);
        }
        assert!(restore(&shrink(&model)[..40]).is_err() && restore(b"other").is_err());
    }

    fn folder() -> (tempfile::TempDir, Copies) {
        let dir = tempfile::tempdir().unwrap();
        let copies = Copies::new(dir.path().to_path_buf(), Arc::new(Guard::new(&[])));
        (dir, copies)
    }

    #[test]
    fn a_copy_changes_its_form_and_keeps_its_time() {
        let (_dir, copies) = folder();
        let (model, day) = (glb(&points(), false), UNIX_EPOCH + Duration::from_secs(86_400));
        let sizes = copies.store(1, Form::Plain, &model, day).unwrap();
        assert_eq!(copies.find(1), Some((Form::Plain, day)));
        assert_eq!(copies.read(1, false).unwrap().unwrap(), model);
        assert_eq!(copies.bytes(), sizes.plain);
        copies.store(1, Form::Compact, &model, UNIX_EPOCH).unwrap();
        assert_eq!(copies.find(1), Some((Form::Compact, day)));
        copies.read(1, true).unwrap().unwrap();
        assert!(copies.find(1).unwrap().1 > day);
        copies.store(1, Form::None, &model, day).unwrap();
        assert!(copies.find(1).is_none() && copies.read(1, true).unwrap().is_none());
    }

    #[test]
    fn the_copies_not_used_for_longest_go_first() {
        let (dir, copies) = folder();
        let model = glb(&points(), false);
        for id in 1..=4 {
            copies.store(id, Form::Plain, &model, UNIX_EPOCH + Duration::from_secs(id as u64)).unwrap();
        }
        std::fs::write(dir.path().join("9.glb.gz.12.tmp"), b"being written").unwrap();
        let one = copies.bytes() / 4;
        copies.trim(Form::Plain, Some(2 * one));
        assert_eq!((1..=4).map(|id| copies.has(id, Form::Plain)).collect::<Vec<_>>(), [false, false, true, true]);
        copies.trim(Form::None, None);
        assert_eq!(copies.bytes(), 0);
        assert!(dir.path().join("9.glb.gz.12.tmp").exists());
    }
}
