//! The values in a saved body: like JSON, but each one begins with a byte that says what it is.

use std::fmt;

use serde::de::{self, DeserializeOwned, DeserializeSeed, IntoDeserializer, MapAccess, SeqAccess, Visitor};
use serde::forward_to_deserialize_any;

/// Lists in lists
const DEEPEST: usize = 200;

#[derive(Debug)]
pub struct Error(String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl de::Error for Error {
    fn custom<T: fmt::Display>(text: T) -> Self {
        Self(text.to_string())
    }
}

pub fn read<T: DeserializeOwned>(data: &[u8]) -> Result<T, String> {
    let mut values = Values { data, depth: 0 };
    T::deserialize(&mut values).map_err(|e| e.0)
}

struct Values<'a> {
    data: &'a [u8],
    depth: usize,
}

impl<'a> Values<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], Error> {
        let (first, rest) = self.data.split_at_checked(count).ok_or_else(|| Error("a body that is cut off".into()))?;
        self.data = rest;
        Ok(first)
    }

    fn eight(&mut self) -> Result<[u8; 8], Error> {
        Ok(self.take(8)?.try_into().expect("eight bytes"))
    }

    fn count(&mut self) -> Result<usize, Error> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().expect("four bytes")) as usize)
    }

    fn text(&mut self) -> Result<&'a str, Error> {
        let count = self.count()?;
        std::str::from_utf8(self.take(count)?).map_err(de::Error::custom)
    }
}

impl<'a, 'de> de::Deserializer<'de> for &mut Values<'a> {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.take(1)?[0] {
            0 => visitor.visit_unit(),
            1 => visitor.visit_bool(false),
            2 => visitor.visit_bool(true),
            3 => visitor.visit_i64(i64::from_le_bytes(self.eight()?)),
            4 => visitor.visit_u64(u64::from_le_bytes(self.eight()?)),
            5 => visitor.visit_f64(f64::from_le_bytes(self.eight()?)),
            6 => visitor.visit_str(self.text()?),
            kind @ (7 | 8) => {
                let left = self.count()?;
                self.depth += 1;
                if self.depth > DEEPEST {
                    return Err(Error("too many lists in lists".into()));
                }
                let mut list = List { values: self, left };
                let made = if kind == 7 { visitor.visit_seq(&mut list)? } else { visitor.visit_map(&mut list)? };
                if list.left > 0 {
                    return Err(Error("a list that is too long".into()));
                }
                self.depth -= 1;
                Ok(made)
            }
            _ => Err(Error("an unknown kind of value".into())),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        if self.data.first() == Some(&0) {
            self.data = &self.data[1..];
            return visitor.visit_none();
        }
        visitor.visit_some(self)
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf unit unit_struct
        newtype_struct seq tuple tuple_struct map struct enum identifier ignored_any
    }
}

struct List<'v, 'a> {
    values: &'v mut Values<'a>,
    left: usize,
}

impl<'de> SeqAccess<'de> for List<'_, '_> {
    type Error = Error;

    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>, Error> {
        if self.left == 0 {
            return Ok(None);
        }
        self.left -= 1;
        seed.deserialize(&mut *self.values).map(Some)
    }
}

impl<'de> MapAccess<'de> for List<'_, '_> {
    type Error = Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>, Error> {
        if self.left == 0 {
            return Ok(None);
        }
        self.left -= 1;
        seed.deserialize(self.values.text()?.into_deserializer()).map(Some)
    }

    fn next_value_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<T::Value, Error> {
        seed.deserialize(&mut *self.values)
    }
}
