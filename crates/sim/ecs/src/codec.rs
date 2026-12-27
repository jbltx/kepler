//! The one byte encoding of state, for snapshots, hashes and replays.
//!
//! It is fixed-width little-endian, the same on every platform, and it refuses NaN and infinity.
//! Sequences, maps, strings and bytes start with a `u32` length, enums with a `u32` variant.
//! Field names are not stored: the reader must have the same type.
//!
//! State can't use the serde attributes `skip`, `skip_serializing`, `skip_deserializing`,
//! `skip_serializing_if`, `tag` and `untagged`. They drop or add values, and serde doesn't tell the
//! encoder: even the length of a tuple struct leaves out what is skipped. So they can't be refused
//! here. `cargo xtask rules` refuses them in the sources.
//!
//! A hand-written `Serialize`, `with` or `into` must write everything its counterpart reads.
//!
//! Two limits keep crafted bytes from costing more than their size. Saving and loading both apply
//! them, so what saves also loads:
//! - An element of a sequence or set, or an entry of a map, takes at least one byte. So a `Vec<()>`
//!   must be empty. Unit types are fine elsewhere, also as components.
//! - Values nest at most 128 deep, counting each struct, tuple, sequence, map, `Some` and enum
//!   variant around a value.

use serde::de::{self, DeserializeOwned, DeserializeSeed, IntoDeserializer, Visitor};
use serde::ser::{self, Serialize};
use std::fmt::{self, Display};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodecError {
    NonFinite,
    /// The bytes end before the value does.
    Short,
    Invalid(String),
}

impl Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFinite => f.write_str("a float is NaN or infinite"),
            Self::Short => f.write_str("the bytes end too early"),
            Self::Invalid(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for CodecError {}

impl ser::Error for CodecError {
    fn custom<T: Display>(msg: T) -> Self {
        Self::Invalid(msg.to_string())
    }
}

impl de::Error for CodecError {
    fn custom<T: Display>(msg: T) -> Self {
        Self::Invalid(msg.to_string())
    }
}

type Result<T> = std::result::Result<T, CodecError>;

/// Only a recursive type gets here. Without a limit, its bytes choose how much stack a load takes.
const MAX_DEPTH: u32 = 128;

#[cold]
fn too_deep() -> CodecError {
    CodecError::Invalid(format!("values nest more than {MAX_DEPTH} deep"))
}

/// Without this rule four bytes could announce 2^32 elements, and loading would count them all.
#[cold]
fn empty_element() -> CodecError {
    CodecError::Invalid("an element of a sequence or map takes no bytes".into())
}

/// Encodes values, one after the other.
#[derive(Default)]
pub struct Writer {
    bytes: Vec<u8>,
    /// Only look at the values, keep nothing.
    checking: bool,
    /// Bytes not kept, because of `checking`.
    dropped: u64,
    depth: u32,
}

impl Writer {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Finds errors without storing bytes.
    #[must_use]
    pub fn checking() -> Self {
        Self {
            checking: true,
            ..Self::default()
        }
    }

    /// # Errors
    /// If a float isn't finite or the type can't be encoded. Nothing is written then.
    pub fn value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        let start = self.bytes.len();
        value
            .serialize(&mut *self)
            .inspect_err(|_| self.bytes.truncate(start))
    }

    /// Raw bytes, with their length.
    ///
    /// # Errors
    /// If there are 2^32 bytes or more.
    pub fn bytes(&mut self, bytes: &[u8]) -> Result<()> {
        self.length(Some(bytes.len()))?;
        self.raw(bytes);
        Ok(())
    }

    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    #[inline]
    fn raw(&mut self, bytes: &[u8]) {
        if self.checking {
            self.dropped += bytes.len() as u64;
        } else {
            self.bytes.extend_from_slice(bytes);
        }
    }

    #[inline]
    fn position(&self) -> u64 {
        self.bytes.len() as u64 + self.dropped
    }

    /// Writes a value that is inside another one.
    #[inline]
    fn inner<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        if self.depth == MAX_DEPTH {
            return Err(too_deep());
        }
        self.depth += 1;
        let result = value.serialize(&mut *self);
        self.depth -= 1;
        result
    }

    fn length(&mut self, length: Option<usize>) -> Result<()> {
        let length =
            length.ok_or_else(|| CodecError::Invalid("a sequence needs a known length".into()))?;
        let length = u32::try_from(length).map_err(|_| CodecError::Invalid("too long".into()))?;
        self.raw(&length.to_le_bytes());
        Ok(())
    }
}

macro_rules! write_numbers {
    ($($f:ident: $t:ty),+) => { $(
        #[inline]
        fn $f(self, v: $t) -> Result<()> {
            self.raw(&v.to_le_bytes());
            Ok(())
        }
    )+ };
}

impl<'a> ser::Serializer for &'a mut Writer {
    type Ok = ();
    type Error = CodecError;
    type SerializeSeq = Items<'a>;
    type SerializeTuple = Items<'a>;
    type SerializeTupleStruct = Items<'a>;
    type SerializeTupleVariant = Items<'a>;
    type SerializeMap = Items<'a>;
    type SerializeStruct = Items<'a>;
    type SerializeStructVariant = Items<'a>;

    write_numbers!(serialize_i8: i8, serialize_i16: i16, serialize_i32: i32, serialize_i64: i64,
        serialize_i128: i128, serialize_u8: u8, serialize_u16: u16, serialize_u32: u32,
        serialize_u64: u64, serialize_u128: u128);

    fn serialize_bool(self, v: bool) -> Result<()> {
        self.serialize_u8(v.into())
    }
    #[inline]
    fn serialize_f32(self, v: f32) -> Result<()> {
        if !v.is_finite() {
            return Err(CodecError::NonFinite);
        }
        self.serialize_u32(v.to_bits())
    }
    #[inline]
    fn serialize_f64(self, v: f64) -> Result<()> {
        if !v.is_finite() {
            return Err(CodecError::NonFinite);
        }
        self.serialize_u64(v.to_bits())
    }
    fn serialize_char(self, v: char) -> Result<()> {
        self.serialize_u32(v.into())
    }
    fn serialize_str(self, v: &str) -> Result<()> {
        self.bytes(v.as_bytes())
    }
    fn serialize_bytes(self, v: &[u8]) -> Result<()> {
        self.bytes(v)
    }
    fn serialize_none(self) -> Result<()> {
        self.serialize_u8(0)
    }
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<()> {
        self.raw(&[1]);
        self.inner(value)
    }
    fn serialize_unit(self) -> Result<()> {
        Ok(())
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<()> {
        Ok(())
    }
    fn serialize_unit_variant(self, _: &'static str, index: u32, _: &'static str) -> Result<()> {
        self.serialize_u32(index)
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        value: &T,
    ) -> Result<()> {
        self.inner(value)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        index: u32,
        _: &'static str,
        value: &T,
    ) -> Result<()> {
        self.raw(&index.to_le_bytes());
        self.inner(value)
    }
    fn serialize_seq(self, len: Option<usize>) -> Result<Items<'a>> {
        self.length(len)?;
        Ok(Items::new(self, len.unwrap_or_default()))
    }
    fn serialize_tuple(self, len: usize) -> Result<Items<'a>> {
        Ok(Items::new(self, len))
    }
    fn serialize_tuple_struct(self, _: &'static str, len: usize) -> Result<Items<'a>> {
        Ok(Items::new(self, len))
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        index: u32,
        _: &'static str,
        len: usize,
    ) -> Result<Items<'a>> {
        self.raw(&index.to_le_bytes());
        Ok(Items::new(self, len))
    }
    fn serialize_map(self, len: Option<usize>) -> Result<Items<'a>> {
        self.length(len)?;
        let mut items = Items::new(self, len.unwrap_or_default());
        items.left *= 2;
        Ok(items)
    }
    fn serialize_struct(self, _: &'static str, len: usize) -> Result<Items<'a>> {
        Ok(Items::new(self, len))
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        index: u32,
        _: &'static str,
        len: usize,
    ) -> Result<Items<'a>> {
        self.raw(&index.to_le_bytes());
        Ok(Items::new(self, len))
    }
    fn is_human_readable(&self) -> bool {
        false
    }
}

#[doc(hidden)]
pub struct Items<'a> {
    writer: &'a mut Writer,
    /// Values still to come, by the announced length. A map counts keys and values.
    left: u64,
    /// Where the current map entry starts.
    entry: u64,
}

impl<'a> Items<'a> {
    #[inline]
    fn new(writer: &'a mut Writer, len: usize) -> Self {
        Self {
            writer,
            left: len as u64,
            entry: 0,
        }
    }

    #[inline]
    fn item<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        self.left = self.left.checked_sub(1).ok_or_else(wrong_length)?;
        self.writer.inner(value)
    }

    #[inline]
    fn wrote_since(&self, start: u64) -> Result<()> {
        if self.writer.position() == start {
            Err(empty_element())
        } else {
            Ok(())
        }
    }

    #[inline]
    fn finish(&self) -> Result<()> {
        if self.left == 0 {
            Ok(())
        } else {
            Err(wrong_length())
        }
    }
}

/// The reader trusts the length, so it would take the bytes for something else.
#[cold]
fn wrong_length() -> CodecError {
    CodecError::Invalid("a type wrote more or fewer values than it announced".into())
}

macro_rules! write_items {
    ($($trait:ident: $f:ident),+) => { $(
        impl ser::$trait for Items<'_> {
            type Ok = ();
            type Error = CodecError;
            #[inline]
            fn $f<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
                self.item(value)
            }
            fn end(self) -> Result<()> {
                self.finish()
            }
        }
    )+ };
}
write_items!(SerializeTuple: serialize_element, SerializeTupleStruct: serialize_field,
    SerializeTupleVariant: serialize_field);

impl ser::SerializeSeq for Items<'_> {
    type Ok = ();
    type Error = CodecError;
    #[inline]
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        let start = self.writer.position();
        self.item(value)?;
        self.wrote_since(start)
    }
    fn end(self) -> Result<()> {
        self.finish()
    }
}

macro_rules! write_fields {
    ($($trait:ident),+) => { $(
        impl ser::$trait for Items<'_> {
            type Ok = ();
            type Error = CodecError;
            #[inline]
            fn serialize_field<T: Serialize + ?Sized>(&mut self, _: &'static str, value: &T) -> Result<()> {
                self.item(value)
            }
            /// A skipped field would shift every byte after it.
            fn skip_field(&mut self, field: &'static str) -> Result<()> {
                Err(CodecError::Invalid(format!("field `{field}` is skipped, state must be complete")))
            }
            fn end(self) -> Result<()> {
                self.finish()
            }
        }
    )+ };
}
write_fields!(SerializeStruct, SerializeStructVariant);

impl ser::SerializeMap for Items<'_> {
    type Ok = ();
    type Error = CodecError;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<()> {
        if !self.left.is_multiple_of(2) {
            return Err(wrong_length());
        }
        self.entry = self.writer.position();
        self.item(key)
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        if self.left.is_multiple_of(2) {
            return Err(wrong_length());
        }
        self.item(value)?;
        self.wrote_since(self.entry)
    }
    fn end(self) -> Result<()> {
        self.finish()
    }
}

/// Decodes what a [`Writer`] encoded.
pub struct Reader<'a> {
    bytes: &'a [u8],
    /// Every entity index in the snapshot is below this.
    pub(crate) index_limit: usize,
    depth: u32,
}

impl<'a> Reader<'a> {
    #[must_use]
    pub fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            index_limit: u32::MAX as usize,
            depth: 0,
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// # Errors
    /// If the bytes don't hold a `T`. Nothing is read then.
    pub fn value<T: DeserializeOwned>(&mut self) -> Result<T> {
        let start = self.bytes;
        T::deserialize(&mut *self).inspect_err(|_| self.bytes = start)
    }

    /// What [`Writer::bytes`] wrote.
    ///
    /// # Errors
    /// If there are fewer bytes than announced. Nothing is read then.
    pub fn bytes(&mut self) -> Result<&'a [u8]> {
        let start = self.bytes;
        let length = self.length()?;
        self.take(length).inspect_err(|_| self.bytes = start)
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let (head, tail) = self
            .bytes
            .split_at_checked(count)
            .ok_or(CodecError::Short)?;
        self.bytes = tail;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let (head, tail) = self.bytes.split_first_chunk().ok_or(CodecError::Short)?;
        self.bytes = tail;
        Ok(*head)
    }

    fn length(&mut self) -> Result<usize> {
        Ok(u32::from_le_bytes(self.array()?) as usize)
    }

    /// The length of a sequence or a map. Each element takes a byte or more, so a length beyond the
    /// bytes left is refused before anything is allocated for it.
    fn count(&mut self) -> Result<usize> {
        let count = self.length()?;
        if count > self.bytes.len() {
            return Err(CodecError::Short);
        }
        Ok(count)
    }

    /// Reads a value that is inside another one.
    #[inline]
    fn inner<T>(&mut self, read: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        if self.depth == MAX_DEPTH {
            return Err(too_deep());
        }
        self.depth += 1;
        let result = read(self);
        self.depth -= 1;
        result
    }

    fn text(&mut self) -> Result<&'a str> {
        std::str::from_utf8(self.bytes()?).map_err(|e| CodecError::Invalid(e.to_string()))
    }
}

macro_rules! read_numbers {
    ($($f:ident $visit:ident $t:ty),+) => { $(
        #[inline]
        fn $f<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.$visit(<$t>::from_le_bytes(self.array()?))
        }
    )+ };
}

impl<'de> de::Deserializer<'de> for &mut Reader<'de> {
    type Error = CodecError;

    read_numbers!(deserialize_i8 visit_i8 i8, deserialize_i16 visit_i16 i16,
        deserialize_i32 visit_i32 i32, deserialize_i64 visit_i64 i64, deserialize_i128 visit_i128 i128,
        deserialize_u8 visit_u8 u8, deserialize_u16 visit_u16 u16, deserialize_u32 visit_u32 u32,
        deserialize_u64 visit_u64 u64, deserialize_u128 visit_u128 u128);

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value> {
        Err(CodecError::Invalid(
            "the encoding doesn't describe itself, so untagged types can't be state".into(),
        ))
    }
    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.deserialize_any(visitor)
    }
    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        match self.array()? {
            [0] => visitor.visit_bool(false),
            [1] => visitor.visit_bool(true),
            _ => Err(CodecError::Invalid("not a bool".into())),
        }
    }
    fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let v = f32::from_le_bytes(self.array()?);
        if v.is_finite() {
            visitor.visit_f32(v)
        } else {
            Err(CodecError::NonFinite)
        }
    }
    fn deserialize_f64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let v = f64::from_le_bytes(self.array()?);
        if v.is_finite() {
            visitor.visit_f64(v)
        } else {
            Err(CodecError::NonFinite)
        }
    }
    fn deserialize_char<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let c = char::from_u32(u32::from_le_bytes(self.array()?));
        visitor.visit_char(c.ok_or_else(|| CodecError::Invalid("not a character".into()))?)
    }
    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        visitor.visit_borrowed_str(self.text()?)
    }
    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.deserialize_str(visitor)
    }
    fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        visitor.visit_borrowed_bytes(self.bytes()?)
    }
    fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.deserialize_bytes(visitor)
    }
    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        match self.array()? {
            [0] => visitor.visit_none(),
            [1] => self.inner(|reader| visitor.visit_some(reader)),
            _ => Err(CodecError::Invalid("not an option".into())),
        }
    }
    fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        visitor.visit_unit()
    }
    fn deserialize_unit_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value> {
        visitor.visit_unit()
    }
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value> {
        self.inner(|reader| visitor.visit_newtype_struct(reader))
    }
    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let left = self.count()?;
        visitor.visit_seq(Elements(Counted { reader: self, left }))
    }
    fn deserialize_tuple<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value> {
        visitor.visit_seq(Counted {
            reader: self,
            left: len,
        })
    }
    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        len: usize,
        visitor: V,
    ) -> Result<V::Value> {
        self.deserialize_tuple(len, visitor)
    }
    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let left = self.count()?;
        visitor.visit_map(Entries {
            items: Counted { reader: self, left },
            start: 0,
        })
    }
    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value> {
        self.deserialize_tuple(fields.len(), visitor)
    }
    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value> {
        visitor.visit_enum(self)
    }
    fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.deserialize_u32(visitor)
    }
    fn is_human_readable(&self) -> bool {
        false
    }
}

/// The fields of a tuple or a struct. The type fixes their number, so they may take no bytes.
struct Counted<'r, 'de> {
    reader: &'r mut Reader<'de>,
    left: usize,
}

impl<'de> de::SeqAccess<'de> for Counted<'_, 'de> {
    type Error = CodecError;
    #[inline]
    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>> {
        if self.left == 0 {
            return Ok(None);
        }
        self.left -= 1;
        self.reader
            .inner(|reader| seed.deserialize(reader))
            .map(Some)
    }
    fn size_hint(&self) -> Option<usize> {
        Some(self.left)
    }
}

impl Counted<'_, '_> {
    /// `start` is how many bytes were left before the element.
    #[inline]
    fn read_since(&self, start: usize) -> Result<()> {
        if self.reader.bytes.len() == start {
            Err(empty_element())
        } else {
            Ok(())
        }
    }
}

/// The elements of a sequence, as many as the bytes say.
struct Elements<'r, 'de>(Counted<'r, 'de>);

impl<'de> de::SeqAccess<'de> for Elements<'_, 'de> {
    type Error = CodecError;
    #[inline]
    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>> {
        let start = self.0.reader.bytes.len();
        let element = self.0.next_element_seed(seed)?;
        if element.is_some() {
            self.0.read_since(start)?;
        }
        Ok(element)
    }
    /// At most the bytes left, see [`Reader::count`]. Serde also caps what it reserves at 1 MiB.
    fn size_hint(&self) -> Option<usize> {
        Some(self.0.left)
    }
}

struct Entries<'r, 'de> {
    items: Counted<'r, 'de>,
    /// How many bytes were left before the current entry.
    start: usize,
}

impl<'de> de::MapAccess<'de> for Entries<'_, 'de> {
    type Error = CodecError;
    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>> {
        self.start = self.items.reader.bytes.len();
        de::SeqAccess::next_element_seed(&mut self.items, seed)
    }
    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value> {
        let value = self.items.reader.inner(|reader| seed.deserialize(reader))?;
        self.items.read_since(self.start)?;
        Ok(value)
    }
}

impl<'de> de::EnumAccess<'de> for &mut Reader<'de> {
    type Error = CodecError;
    type Variant = Self;
    fn variant_seed<V: DeserializeSeed<'de>>(self, seed: V) -> Result<(V::Value, Self)> {
        let index = u32::from_le_bytes(self.array()?);
        Ok((
            seed.deserialize(IntoDeserializer::<CodecError>::into_deserializer(index))?,
            self,
        ))
    }
}

impl<'de> de::VariantAccess<'de> for &mut Reader<'de> {
    type Error = CodecError;
    fn unit_variant(self) -> Result<()> {
        Ok(())
    }
    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value> {
        self.inner(|reader| seed.deserialize(reader))
    }
    fn tuple_variant<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value> {
        de::Deserializer::deserialize_tuple(self, len, visitor)
    }
    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value> {
        de::Deserializer::deserialize_tuple(self, fields.len(), visitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};
    use std::collections::{BTreeMap, BTreeSet};
    use std::marker::PhantomData;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    enum Shape {
        Nothing,
        Ball(f32),
        Pair(u8, i64),
        Box {
            size: [f64; 3],
            name: Option<String>,
        },
    }

    fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>> {
        let mut w = Writer::new();
        w.value(value)?;
        Ok(w.into_bytes())
    }

    fn round_trip<T: Serialize + DeserializeOwned + PartialEq + fmt::Debug>(value: &T) {
        let bytes = encode(value).unwrap();
        let mut reader = Reader::new(&bytes);
        assert_eq!(&reader.value::<T>().unwrap(), value);
        assert!(reader.is_empty());
        // Every cut is an error, never a panic or a wrong value.
        for cut in 0..bytes.len() {
            assert!(Reader::new(&bytes[..cut]).value::<T>().is_err());
        }
    }

    #[test]
    fn values_survive() {
        round_trip(&vec![
            Shape::Nothing,
            Shape::Ball(-0.0),
            Shape::Pair(3, i64::MIN),
            Shape::Box {
                size: [1.0, f64::MIN_POSITIVE, -3.5],
                name: Some("été".into()),
            },
            Shape::Box {
                size: [0.0; 3],
                name: None,
            },
        ]);
        round_trip(&BTreeMap::from([(1u16, 'x'), (2, '🎲')]));
        round_trip(&(true, false, u128::MAX, i8::MIN, String::new()));
    }

    #[test]
    fn the_bytes_are_fixed() {
        let value = (1u16, 1.5f32, Some(true), Shape::Ball(2.0), "ab");
        let expected = [
            1, 0, // u16
            0, 0, 0xc0, 0x3f, // f32
            1, 1, // Some(true)
            1, 0, 0, 0, 0, 0, 0, 0x40, // variant 1, f32
            2, 0, 0, 0, b'a', b'b',
        ];
        assert_eq!(encode(&value).unwrap(), expected);
    }

    #[test]
    fn floats_must_be_finite() {
        assert_eq!(encode(&f64::NAN), Err(CodecError::NonFinite));
        assert_eq!(
            encode(&Shape::Ball(f32::INFINITY)),
            Err(CodecError::NonFinite)
        );
        assert_eq!(
            Writer::checking().value(&[0.0, f64::NEG_INFINITY]),
            Err(CodecError::NonFinite)
        );
        assert_eq!(
            Reader::new(&f32::NAN.to_le_bytes()).value::<f32>(),
            Err(CodecError::NonFinite)
        );
    }

    #[test]
    fn a_huge_length_is_an_error_not_an_allocation() {
        let bytes = u32::MAX.to_le_bytes();
        assert_eq!(
            Reader::new(&bytes).value::<Vec<u64>>(),
            Err(CodecError::Short)
        );
        assert_eq!(
            Reader::new(&bytes).value::<String>(),
            Err(CodecError::Short)
        );
    }

    #[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
    struct Unit;

    /// The short lengths come first: without the rule they fail here, before the test counts to 2^32.
    #[test]
    fn elements_without_bytes_are_refused() {
        fn check<T: Serialize + DeserializeOwned + PartialEq + fmt::Debug>(value: &T) {
            let refused = Err(empty_element());
            assert_eq!(encode(value), Err(empty_element()));
            assert_eq!(Writer::checking().value(value), refused);
            for length in [1u8, 2] {
                let bytes = [length, 0, 0, 0, 9, 9];
                assert_eq!(Reader::new(&bytes).value::<T>(), Err(empty_element()));
            }
            // A long length fails at once, also when there are bytes after it.
            for more in [0, 1, 1000] {
                let mut bytes = u32::MAX.to_le_bytes().to_vec();
                bytes.resize(4 + more, 0);
                assert_eq!(Reader::new(&bytes).value::<T>(), Err(CodecError::Short));
            }
        }
        check(&vec![()]);
        check(&vec![Unit, Unit]);
        check(&vec![[(); 4]]);
        check(&vec![(Unit, PhantomData::<u8>, ((), [0u8; 0]))]);
        check(&BTreeSet::from([Unit]));
        check(&BTreeMap::from([((), Unit)]));

        assert_eq!(encode(&vec![vec![()]]), Err(empty_element()));
        let nested = [1, 0, 0, 0, 1, 0, 0, 0, 9];
        assert_eq!(
            Reader::new(&nested).value::<Vec<Vec<()>>>(),
            Err(empty_element())
        );
    }

    #[test]
    fn unit_types_survive_elsewhere() {
        round_trip(&Vec::<()>::new());
        round_trip(&vec![Vec::<()>::new(); 3]);
        round_trip(&vec![Some(()), None]);
        round_trip(&vec![(Unit, 1u8), (Unit, 2)]);
        round_trip(&BTreeMap::from([((), 1u8)]));
        round_trip(&BTreeMap::from([(1u8, ()), (2, ())]));
        round_trip(&(Unit, [(); 3], PhantomData::<u8>));
    }

    /// One case for each way a type can contain itself.
    #[test]
    fn nesting_has_a_limit() {
        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct Chain {
            next: Option<Box<Chain>>,
        }
        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        enum Tree {
            Leaf,
            Newtype(Box<Tree>),
            Tuple(Box<Tree>, u8),
            Struct { inner: Box<Tree> },
            List(Vec<Tree>),
            Map(BTreeMap<u8, Tree>),
        }
        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct Endless(Box<Endless>);

        fn check<T: Serialize + DeserializeOwned + PartialEq + fmt::Debug>(
            name: &str,
            levels_each: u32,
            leaf: T,
            wrap: fn(T) -> T,
        ) {
            let mut value = leaf;
            for _ in 0..MAX_DEPTH / levels_each {
                value = wrap(value);
            }
            round_trip(&value);
            let value = wrap(value);
            assert_eq!(encode(&value), Err(too_deep()), "{name}");
            assert_eq!(Writer::checking().value(&value), Err(too_deep()), "{name}");
        }
        check("newtype", 1, Tree::Leaf, |t| Tree::Newtype(t.into()));
        check("tuple", 1, Tree::Leaf, |t| Tree::Tuple(t.into(), 1));
        check("struct", 1, Tree::Leaf, |t| Tree::Struct {
            inner: t.into(),
        });
        check("list", 2, Tree::Leaf, |t| Tree::List(vec![t]));
        check("map", 2, Tree::Leaf, |t| Tree::Map([(1, t)].into()));

        // Without the limit, each of these overflows the stack.
        let chain = vec![1; 1 << 20];
        assert_eq!(Reader::new(&chain).value::<Chain>(), Err(too_deep()));
        assert_eq!(Reader::new(&[]).value::<Endless>(), Err(too_deep()));
        for (variant, more) in [
            (1u32, &[][..]),
            (2, &[]),
            (3, &[]),
            (4, &[1, 0, 0, 0]),
            (5, &[1, 0, 0, 0, 1]),
        ] {
            let level = [&variant.to_le_bytes()[..], more].concat();
            let bytes = level.repeat(1 << 17);
            let result = Reader::new(&bytes).value::<Tree>();
            assert_eq!(result, Err(too_deep()), "variant {variant}");
        }

        // The depth is where it was after an error.
        let mut reader = Reader::new(&chain);
        let mut writer = Writer::new();
        for _ in 0..2 {
            assert!(reader.value::<Chain>().is_err());
            assert_eq!(reader.depth, 0);
            assert!(writer.value(&vec![Some(f32::NAN)]).is_err());
            assert_eq!(writer.depth, 0);
        }
    }

    /// What `#[serde(skip_serializing_if)]` does in a struct.
    #[test]
    fn a_skipped_field_is_refused() {
        use ser::{SerializeStruct, SerializeStructVariant, Serializer};
        let mut w = Writer::new();
        let mut fields = w.serialize_struct("S", 1).unwrap();
        assert!(SerializeStruct::skip_field(&mut fields, "a").is_err());
        let mut fields = w.serialize_struct_variant("E", 0, "V", 1).unwrap();
        assert!(SerializeStructVariant::skip_field(&mut fields, "a").is_err());
    }

    #[test]
    fn the_announced_length_must_be_true() {
        use ser::{SerializeMap, Serializer};
        macro_rules! check {
            ($($trait:ident $write:ident($($name:expr)?): $new:expr),+ $(,)?) => { $(
                for (announced, written) in [(0, 0), (2, 2), (2, 1), (1, 2), (0, 1), (1, 0)] {
                    let mut w = Writer::new();
                    let new: fn(&mut Writer, usize) -> Result<Items<'_>> = $new;
                    let mut items = new(&mut w, announced).unwrap();
                    let result = (0..written)
                        .try_for_each(|_| ser::$trait::$write(&mut items, $($name,)? &7u8))
                        .and_then(|()| ser::$trait::end(items));
                    assert_eq!(
                        result.is_ok(),
                        announced == written,
                        "{}: {written} of {announced}",
                        stringify!($trait)
                    );
                }
            )+ };
        }
        check!(
            SerializeSeq serialize_element(): |w, n| w.serialize_seq(Some(n)),
            SerializeTuple serialize_element(): |w, n| w.serialize_tuple(n),
            SerializeTupleStruct serialize_field(): |w, n| w.serialize_tuple_struct("T", n),
            SerializeTupleVariant serialize_field(): |w, n| w.serialize_tuple_variant("E", 0, "V", n),
            SerializeStruct serialize_field("a"): |w, n| w.serialize_struct("S", n),
            SerializeStructVariant serialize_field("a"): |w, n| w.serialize_struct_variant("E", 0, "V", n),
        );

        let map = |announced, calls: &str| {
            let mut w = Writer::new();
            let mut map = w.serialize_map(Some(announced))?;
            for call in calls.chars() {
                match call {
                    'k' => map.serialize_key(&1u8)?,
                    _ => map.serialize_value(&1u8)?,
                }
            }
            SerializeMap::end(map)
        };
        for (announced, calls) in [(0, ""), (1, "kv"), (2, "kvkv")] {
            assert_eq!(map(announced, calls), Ok(()), "{announced} {calls}");
        }
        for (announced, calls) in [
            (1, ""),
            (1, "k"),
            (1, "vk"),
            (1, "kvkv"),
            (2, "kkvv"),
            (0, "kv"),
        ] {
            assert!(map(announced, calls).is_err(), "{announced} {calls}");
        }
    }

    /// The serde attributes that change the encoding, but not what `complete_state` refuses.
    #[test]
    fn serde_attributes_survive_or_are_refused() {
        mod halves {
            use super::*;
            pub fn serialize<S: ser::Serializer>(
                v: &u32,
                s: S,
            ) -> std::result::Result<S::Ok, S::Error> {
                [v >> 16, v & 0xffff].serialize(s)
            }
            pub fn deserialize<'de, D: de::Deserializer<'de>>(
                d: D,
            ) -> std::result::Result<u32, D::Error> {
                let [high, low] = <[u32; 2]>::deserialize(d)?;
                Ok(high << 16 | low)
            }
        }
        #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
        #[serde(transparent)]
        struct Meters(f32);
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(from = "(u8, Meters)", into = "(u8, Meters)")]
        struct Converted {
            meters: Meters,
            id: u8,
        }
        impl From<(u8, Meters)> for Converted {
            fn from((id, meters): (u8, Meters)) -> Self {
                Self { meters, id }
            }
        }
        impl From<Converted> for (u8, Meters) {
            fn from(c: Converted) -> Self {
                (c.id, c.meters)
            }
        }
        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        enum Kind {
            #[serde(rename = "z", alias = "y")]
            Named(#[serde(with = "halves")] u32, #[serde(default)] Option<u8>),
            #[serde(other)]
            Rest,
        }
        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct Tuple(
            Kind,
            #[serde(with = "halves")] u32,
            #[serde(default)] Option<u8>,
        );
        round_trip(&Tuple(Kind::Named(0x1_0002, None), 0x3_0004, None));
        round_trip(&(
            Tuple(Kind::Rest, 5, Some(1)),
            Converted {
                meters: Meters(2.5),
                id: 9,
            },
        ));

        #[derive(Serialize)]
        struct Flat {
            #[serde(flatten)]
            inner: BTreeMap<String, u8>,
        }
        let flat = Flat {
            inner: BTreeMap::new(),
        };
        assert!(matches!(encode(&flat), Err(CodecError::Invalid(_))));
    }

    #[test]
    fn an_error_writes_and_reads_nothing() {
        let mut writer = Writer::new();
        writer.value(&7u32).unwrap();
        assert!(writer.value(&(1u32, f32::NAN)).is_err());
        assert_eq!(writer.as_bytes(), [7, 0, 0, 0]);

        let mut reader = Reader::new(writer.as_bytes());
        assert!(reader.value::<(u16, bool, u32)>().is_err());
        assert!(reader.bytes().is_err());
        assert_eq!(reader.value::<u32>(), Ok(7));
    }

    /// Some types write a string for humans and numbers for machines.
    #[test]
    fn types_take_their_compact_form() {
        let address = std::net::Ipv4Addr::new(127, 0, 0, 1);
        assert_eq!(encode(&address).unwrap(), [127, 0, 0, 1]);
        round_trip(&address);
    }

    #[test]
    fn a_type_may_write_itself_as_bytes() {
        #[derive(Debug, PartialEq)]
        struct Blob(Vec<u8>);
        impl Serialize for Blob {
            fn serialize<S: ser::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
                s.serialize_bytes(&self.0)
            }
        }
        impl<'de> Deserialize<'de> for Blob {
            fn deserialize<D: de::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
                <&[u8]>::deserialize(d).map(|bytes| Self(bytes.to_vec()))
            }
        }
        let blob = Blob(vec![7, 8, 9]);
        round_trip(&blob);
        let mut raw = Writer::new();
        raw.bytes(&blob.0).unwrap();
        assert_eq!(encode(&blob).unwrap(), raw.as_bytes());
    }

    #[test]
    fn a_checking_writer_keeps_nothing() {
        let mut writer = Writer::checking();
        writer.value(&(1u8, "text")).unwrap();
        writer.bytes(&[1, 2, 3]).unwrap();
        assert!(writer.as_bytes().is_empty());
    }

    /// A hand-written `Deserialize` may reserve its memory by this number.
    #[test]
    fn a_visitor_learns_how_many_elements_are_left() {
        struct Hints;
        impl<'de> Visitor<'de> for Hints {
            type Value = Vec<Option<usize>>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("numbers")
            }
            fn visit_seq<A: de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut hints = vec![seq.size_hint()];
                while seq.next_element::<u8>()?.is_some() {
                    hints.push(seq.size_hint());
                }
                Ok(hints)
            }
        }
        use de::Deserializer;
        let expected = Ok(vec![Some(2), Some(1), Some(0)]);
        let list = encode(&vec![8u8, 9]).unwrap();
        assert_eq!(Reader::new(&list).deserialize_seq(Hints), expected);
        let pair = encode(&(8u8, 9u8)).unwrap();
        assert_eq!(Reader::new(&pair).deserialize_tuple(2, Hints), expected);
    }
}
