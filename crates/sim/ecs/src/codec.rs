//! The one byte encoding of state, for snapshots, hashes and replays.
//!
//! It is fixed-width little-endian, the same on every platform, and it refuses NaN and infinity.
//! Sequences, maps, strings and bytes start with a `u32` length, enums with a `u32` variant.
//! Field names are not stored: the reader must have the same type.
//!
//! State can't use `#[serde(skip)]`. Serde drops such a field without telling the encoder, so it
//! can't be refused here. The test `complete_state` refuses it in the sources of `crates/sim`.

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

/// Encodes values, one after the other.
#[derive(Default)]
pub struct Writer {
    bytes: Vec<u8>,
    /// Only look at the values, keep nothing.
    checking: bool,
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
            bytes: vec![],
            checking: true,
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
        if !self.checking {
            self.bytes.extend_from_slice(bytes);
        }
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
        value.serialize(self)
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
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        index: u32,
        _: &'static str,
        value: &T,
    ) -> Result<()> {
        self.raw(&index.to_le_bytes());
        value.serialize(self)
    }
    fn serialize_seq(self, len: Option<usize>) -> Result<Items<'a>> {
        self.length(len)?;
        Ok(Items(self))
    }
    fn serialize_tuple(self, _: usize) -> Result<Items<'a>> {
        Ok(Items(self))
    }
    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Items<'a>> {
        Ok(Items(self))
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        index: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Items<'a>> {
        self.raw(&index.to_le_bytes());
        Ok(Items(self))
    }
    fn serialize_map(self, len: Option<usize>) -> Result<Items<'a>> {
        self.length(len)?;
        Ok(Items(self))
    }
    fn serialize_struct(self, _: &'static str, _: usize) -> Result<Items<'a>> {
        Ok(Items(self))
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        index: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Items<'a>> {
        self.raw(&index.to_le_bytes());
        Ok(Items(self))
    }
    fn is_human_readable(&self) -> bool {
        false
    }
}

#[doc(hidden)]
pub struct Items<'a>(&'a mut Writer);

macro_rules! write_items {
    ($($trait:ident: $f:ident),+) => { $(
        impl ser::$trait for Items<'_> {
            type Ok = ();
            type Error = CodecError;
            #[inline]
            fn $f<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
                value.serialize(&mut *self.0)
            }
            fn end(self) -> Result<()> {
                Ok(())
            }
        }
    )+ };
}
write_items!(SerializeSeq: serialize_element, SerializeTuple: serialize_element,
    SerializeTupleStruct: serialize_field, SerializeTupleVariant: serialize_field);

macro_rules! write_fields {
    ($($trait:ident),+) => { $(
        impl ser::$trait for Items<'_> {
            type Ok = ();
            type Error = CodecError;
            #[inline]
            fn serialize_field<T: Serialize + ?Sized>(&mut self, _: &'static str, value: &T) -> Result<()> {
                value.serialize(&mut *self.0)
            }
            /// A skipped field would shift every byte after it.
            fn skip_field(&mut self, field: &'static str) -> Result<()> {
                Err(CodecError::Invalid(format!("field `{field}` is skipped, state must be complete")))
            }
            fn end(self) -> Result<()> {
                Ok(())
            }
        }
    )+ };
}
write_fields!(SerializeStruct, SerializeStructVariant);

impl ser::SerializeMap for Items<'_> {
    type Ok = ();
    type Error = CodecError;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<()> {
        key.serialize(&mut *self.0)
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        value.serialize(&mut *self.0)
    }
    fn end(self) -> Result<()> {
        Ok(())
    }
}

/// Decodes what a [`Writer`] encoded.
pub struct Reader<'a> {
    bytes: &'a [u8],
    /// Every entity index in the snapshot is below this.
    pub(crate) index_limit: usize,
}

impl<'a> Reader<'a> {
    #[must_use]
    pub fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            index_limit: u32::MAX as usize,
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
            [1] => visitor.visit_some(self),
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
        visitor.visit_newtype_struct(self)
    }
    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let left = self.length()?;
        visitor.visit_seq(Counted { reader: self, left })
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
        let left = self.length()?;
        visitor.visit_map(Counted { reader: self, left })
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
        seed.deserialize(&mut *self.reader).map(Some)
    }
    /// Serde caps what it reserves for this, so a damaged length can't exhaust memory.
    fn size_hint(&self) -> Option<usize> {
        Some(self.left)
    }
}

impl<'de> de::MapAccess<'de> for Counted<'_, 'de> {
    type Error = CodecError;
    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>> {
        de::SeqAccess::next_element_seed(self, seed)
    }
    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value> {
        seed.deserialize(&mut *self.reader)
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
        seed.deserialize(self)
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
    use std::collections::BTreeMap;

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
        round_trip(&(true, u128::MAX, i8::MIN, String::new()));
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

    #[test]
    fn a_skipped_field_is_refused() {
        #[derive(Serialize)]
        struct Partial {
            a: u8,
            #[serde(skip_serializing_if = "Option::is_none")]
            b: Option<u8>,
        }
        assert!(matches!(
            encode(&Partial { a: 1, b: None }),
            Err(CodecError::Invalid(_))
        ));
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
}
