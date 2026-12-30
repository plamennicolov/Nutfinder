//! The exact solids that Autodesk Fusion stores in its files (ASM, a relative of the ACIS format).
//!
//! The layout of these files was worked out by the ezf3d project (https://github.com/AlexSabaka/ezf3d, MIT licence, see
//! NOTICE.md). This is a smaller reader that is based on its documentation and code.

use std::cell::OnceCell;

pub const INT: u8 = 0x04;
pub const DOUBLE: u8 = 0x06;
pub const TRUE: u8 = 0x0A;
pub const FALSE: u8 = 0x0B;
pub const POINTER: u8 = 0x0C;
pub const OPEN: u8 = 0x0F;
pub const CLOSE: u8 = 0x10;
pub const POSITION: u8 = 0x13;
pub const DIRECTION: u8 = 0x14;
const END: u8 = 0x11;
const HISTORY_BEGINS: [&[u8]; 5] = [b"Begin", b"of", b"ASM", b"History", b"Data"];
const HISTORY_ENDS: [&[u8]; 5] = [b"End", b"of", b"ASM", b"History", b"Section"];
const THE_END: [&[u8]; 4] = [b"End", b"of", b"ASM", b"data"];
/// Something is not where it should be
pub const MISPLACED: &str = "unexpected contents";

pub type Vector = [f64; 3];

#[derive(Clone, Copy)]
pub enum Value<'a> {
    None,
    Int(i64),
    Real(f64),
    Text(&'a [u8]),
    Vector(Vector),
}

#[derive(Clone, Copy)]
pub struct Token<'a> {
    pub tag: u8,
    pub value: Value<'a>,
}

impl<'a> Token<'a> {
    pub fn is_name(&self) -> bool {
        matches!(self.tag, 0x0D | 0x0E)
    }

    pub fn text(&self) -> &'a [u8] {
        if let Value::Text(t) = self.value { t } else { b"" }
    }

    pub fn int(&self) -> Result<i64, String> {
        if let Value::Int(v) = self.value { Ok(v) } else { Err(MISPLACED.into()) }
    }

    pub fn real(&self) -> Result<f64, String> {
        if let Value::Real(v) = self.value { Ok(v) } else { Err(MISPLACED.into()) }
    }
}

pub struct Record<'a> {
    kinds: Vec<&'a [u8]>,
    pub tokens: Vec<Token<'a>>,
}

impl<'a> Record<'a> {
    pub fn kind(&self) -> &'a [u8] {
        self.kinds.first().copied().unwrap_or_default()
    }

    /// The first `N` pointers
    pub fn pointers<const N: usize>(&self) -> Result<[i64; N], String> {
        let mut out = [0; N];
        let mut found = self.tokens.iter().filter(|t| t.tag == POINTER);
        for v in &mut out {
            *v = found.next().ok_or(MISPLACED)?.int()?;
        }
        Ok(out)
    }

    pub fn pointer(&self, n: usize) -> Result<i64, String> {
        self.tokens.iter().filter(|t| t.tag == POINTER).nth(n).ok_or(MISPLACED)?.int()
    }

    pub fn reals<const N: usize>(&self) -> Result<[f64; N], String> {
        let mut out = [0.0; N];
        let mut found = self.tokens.iter().filter(|t| t.tag == DOUBLE);
        for v in &mut out {
            *v = found.next().ok_or(MISPLACED)?.real()?;
        }
        Ok(out)
    }

    /// The first `N` places (POSITION) or directions (DIRECTION)
    pub fn vectors<const N: usize>(&self, tag: u8) -> Result<[Vector; N], String> {
        let mut out = [[0.0; 3]; N];
        let mut found = self.tokens.iter().filter(|t| t.tag == tag);
        for v in &mut out {
            let Value::Vector(found) = found.next().ok_or(MISPLACED)?.value else { return Err(MISPLACED.into()) };
            *v = found;
        }
        Ok(out)
    }

    /// The first yes or no
    pub fn first_choice(&self) -> Result<bool, String> {
        Ok(self.tokens.iter().find(|t| matches!(t.tag, TRUE | FALSE)).ok_or(MISPLACED)?.tag == TRUE)
    }
}

pub fn part(data: &[u8], at: usize, size: usize) -> Result<&[u8], String> {
    at.checked_add(size).and_then(|end| data.get(at..end)).ok_or_else(|| "the data ends too early".into())
}

pub fn array<const N: usize>(data: &[u8], at: usize) -> Result<[u8; N], String> {
    Ok(part(data, at, N)?.try_into().unwrap())
}

/// The records of a file, each as a list of marks with their values
fn records(data: &[u8]) -> Result<Vec<Vec<Token<'_>>>, String> {
    if !data.starts_with(b"ASM BinaryFile") && !data.starts_with(b"ACIS BinaryFile") {
        return Err("unknown start of file".into());
    }
    let mut at = if data[0] == b'A' && data[1] == b'S' { 14 } else { 15 };
    let mut width = 4;
    if data[1] == b'S' {
        width = usize::from(data.get(at).copied().unwrap_or(0).wrapping_sub(b'0'));
        at += 1;
    }
    if width != 4 && width != 8 {
        return Err("unknown width".into());
    }
    at += 4 * width;
    let (mut out, mut record) = (Vec::new(), Vec::new());
    while at < data.len() {
        let tag = data[at];
        at += 1;
        let (value, size) = match tag {
            END => {
                out.push(std::mem::take(&mut record));
                continue;
            }
            INT | POINTER | 0x15 if width == 8 => (Value::Int(i64::from_le_bytes(array(data, at)?)), 8),
            INT | POINTER | 0x15 => (Value::Int(i32::from_le_bytes(array(data, at)?).into()), 4),
            DOUBLE => (Value::Real(f64::from_le_bytes(array(data, at)?)), 8),
            0x00 | TRUE | FALSE | OPEN | CLOSE => (Value::None, 0),
            0x07 | 0x0D | 0x0E => {
                let n = usize::from(array::<1>(data, at)?[0]);
                (Value::Text(part(data, at + 1, n)?), 1 + n)
            }
            POSITION | DIRECTION => {
                let mut v = [0.0; 3];
                for (i, v) in v.iter_mut().enumerate() {
                    *v = f64::from_le_bytes(array(data, at + 8 * i)?);
                }
                (Value::Vector(v), 24)
            }
            0x01 | 0x02 => (Value::Int(array::<1>(data, at)?[0].into()), 1),
            0x03 => (Value::Int(i16::from_le_bytes(array(data, at)?).into()), 2),
            0x05 => (Value::Real(f32::from_le_bytes(array(data, at)?).into()), 4),
            0x08 => {
                let n = usize::from(u16::from_le_bytes(array(data, at)?));
                (Value::Text(part(data, at + 2, n)?), 2 + n)
            }
            0x09 | 0x12 => {
                let n = u32::from_le_bytes(array(data, at)?) as usize;
                (Value::Text(part(data, at + 4, n)?), 4 + n)
            }
            _ => return Err(format!("unknown mark {tag} at {}", at - 1)),
        };
        record.push(Token { tag, value });
        at += size;
    }
    if !record.is_empty() {
        out.push(record);
    }
    let first = out.first_mut().ok_or(MISPLACED)?;
    first.drain(..first.len().min(6)); // three texts and three numbers about the file
    Ok(out)
}

/// The records that pointers can address, in their order
pub struct Model<'a> {
    pub records: Vec<Record<'a>>,
    /// (record, first and last token) of definitions that can be used again
    blocks: OnceCell<Vec<(usize, usize, usize)>>,
}

impl<'a> Model<'a> {
    pub fn new(data: &'a [u8]) -> Result<Self, String> {
        let (mut kept, mut history) = (Vec::new(), false);
        for mut tokens in records(data)? {
            let n = tokens.iter().take_while(|t| t.is_name()).count();
            let mut kinds: Vec<_> = tokens.drain(..n).map(|t| t.text()).collect();
            if kinds.starts_with(&HISTORY_BEGINS) {
                history = true;
                kinds.drain(..5);
            } else if kinds.starts_with(&HISTORY_ENDS) {
                history = false;
                kinds.drain(..5);
            }
            if kinds != THE_END && !history {
                kept.push(Record { kinds, tokens });
            }
        }
        Ok(Self { records: kept, blocks: OnceCell::new() })
    }

    pub fn get(&self, pointer: i64) -> Option<&Record<'a>> {
        self.records.get(usize::try_from(pointer).ok()?)
    }

    pub fn need(&self, pointer: i64) -> Result<&Record<'a>, String> {
        self.get(pointer).ok_or_else(|| MISPLACED.into())
    }

    /// A definition that was written once and is used again by its number: its tokens without the brackets
    pub fn block(&self, number: i64) -> Option<&[Token<'a>]> {
        let blocks = self.blocks.get_or_init(|| {
            let mut blocks = Vec::new();
            for (r, record) in self.records.iter().enumerate() {
                let mut opened = Vec::new();
                for (i, token) in record.tokens.iter().enumerate() {
                    if token.tag == OPEN {
                        let named = record.tokens.get(i + 1).is_some_and(|t| t.is_name() && t.text() != b"ref");
                        opened.push(named.then_some(blocks.len()));
                        if named {
                            blocks.push((r, i + 1, record.tokens.len()));
                        }
                    } else if token.tag == CLOSE {
                        if let Some(Some(known)) = opened.pop() {
                            blocks[known].2 = i;
                        }
                    }
                }
            }
            blocks
        });
        let &(record, start, end) = blocks.get(usize::try_from(number).ok()?)?;
        Some(&self.records[record].tokens[start..end])
    }
}
