use std::{borrow::Borrow, collections::BTreeMap, fmt, marker::PhantomData, ops::Deref};

use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{Error as _, MapAccess, SeqAccess, Visitor, value::MapAccessDeserializer},
};
use serde_json::Value;

/// Writes `N` bytes as lowercase hex.
fn hex(bytes: &[u8]) -> String {
    use fmt::Write;
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let digits = text.as_bytes();
    let lower = |b: &u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    if digits.len() != 2 * N || !digits.iter().all(lower) {
        return None;
    }
    let mut out = [0; N];
    for (byte, pair) in out.iter_mut().zip(text.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

macro_rules! hex_type {
    ($($(#[$doc:meta])* $name:ident($inner:ty, $to:expr, $from:expr);)*) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub $inner);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&hex(&$to(self.0)))
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({self})", stringify!($name))
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                if s.is_human_readable() { s.collect_str(self) } else { self.0.serialize(s) }
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                if !d.is_human_readable() {
                    return <$inner>::deserialize(d).map(Self);
                }
                let text = String::deserialize(d)?;
                unhex(&text).map(|bytes| Self($from(bytes))).ok_or_else(|| {
                    D::Error::custom(format!(
                        "expected {} lowercase hex digits, got {text:?}",
                        2 * size_of::<$inner>()
                    ))
                })
            }
        }
    )*};
}

hex_type! {
    /// The hash of the whole state after a tick, from `World::hash`.
    StateHash(u64, u64::to_be_bytes, u64::from_be_bytes);
    /// Starts every random stream of a run.
    Seed(u64, u64::to_be_bytes, u64::from_be_bytes);
    /// Names a build, content or scripts by their bytes.
    ContentHash([u8; 32], std::convert::identity, std::convert::identity);
}

/// A number that is never NaN or infinite.
///
/// JSON has no such numbers, and `serde_json` writes them as `null` without an error. Use this for
/// every float in a message or a file.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct Finite(f64);

impl Finite {
    /// `None` for NaN and infinity.
    #[must_use]
    pub fn new(value: f64) -> Option<Self> {
        value.is_finite().then_some(Self(value))
    }

    #[must_use]
    pub fn get(self) -> f64 {
        self.0
    }
}

impl TryFrom<f64> for Finite {
    type Error = &'static str;

    fn try_from(value: f64) -> Result<Self, Self::Error> {
        Self::new(value).ok_or("expected a finite number")
    }
}

impl From<Finite> for f64 {
    fn from(value: Finite) -> Self {
        value.0
    }
}

/// A length of time in a playtest. It is never negative.
///
/// It has at most 2^53 ticks at 60 ticks a second, so that a tick count is exact. That is still far
/// too long to run: whoever runs the script has to set its own limit.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct Seconds(f64);

impl Seconds {
    /// `None` for a negative number, NaN, or more than 2^53 ticks.
    #[must_use]
    pub fn new(value: f64) -> Option<Self> {
        const MAX_TICKS: f64 = 9_007_199_254_740_992.0;
        // `abs` turns -0 into 0, so that no time at all has one spelling.
        (value >= 0.0 && value * 60.0 <= MAX_TICKS).then_some(Self(value.abs()))
    }

    #[must_use]
    pub fn get(self) -> f64 {
        self.0
    }
}

impl TryFrom<f64> for Seconds {
    type Error = &'static str;

    fn try_from(value: f64) -> Result<Self, Self::Error> {
        Self::new(value).ok_or("expected a number of seconds from 0 to 2^53 / 60")
    }
}

impl From<Seconds> for f64 {
    fn from(value: Seconds) -> Self {
        value.0
    }
}

/// Text or a name from a caller. It is never blank.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Text(String);

impl Text {
    /// `None` if there is nothing but white space.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Option<Self> {
        let text = text.into();
        (!text.trim().is_empty()).then_some(Self(text))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Text {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::new(text).ok_or("expected text that isn't blank")
    }
}

impl From<Text> for String {
    fn from(text: Text) -> Self {
        text.0
    }
}

/// Lets a map with `Text` keys be read with a `&str`.
impl Borrow<str> for Text {
    fn borrow(&self) -> &str {
        &self.0
    }
}

/// A list with at least one item.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<T>")]
pub struct NonEmpty<T>(Vec<T>);

impl<T> NonEmpty<T> {
    /// `None` for an empty list.
    #[must_use]
    pub fn new(items: Vec<T>) -> Option<Self> {
        (!items.is_empty()).then_some(Self(items))
    }
}

impl<T> TryFrom<Vec<T>> for NonEmpty<T> {
    type Error = &'static str;

    fn try_from(items: Vec<T>) -> Result<Self, Self::Error> {
        Self::new(items).ok_or("expected at least one item")
    }
}

impl<T> Deref for NonEmpty<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.0
    }
}

/// A value that an edit writes. It has no `null` at any depth: to have no value, remove it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Json")]
pub struct Data(Value);

impl Data {
    /// `None` if there is a `null` in it.
    #[must_use]
    pub fn new(value: Value) -> Option<Self> {
        fn has_null(value: &Value) -> bool {
            match value {
                Value::Null => true,
                Value::Array(items) => items.iter().any(has_null),
                Value::Object(map) => map.values().any(has_null),
                _ => false,
            }
        }
        (!has_null(&value)).then_some(Self(value))
    }

    #[must_use]
    pub fn get(&self) -> &Value {
        &self.0
    }
}

impl TryFrom<Json> for Data {
    type Error = &'static str;

    fn try_from(value: Json) -> Result<Self, Self::Error> {
        Self::new(value.0).ok_or("project data has no `null`: remove the value instead")
    }
}

/// Reads a map and refuses a key that comes twice. Otherwise the last one wins without an error.
pub(crate) fn unique_keys<'de, D, K, V>(d: D) -> Result<BTreeMap<K, V>, D::Error>
where
    D: Deserializer<'de>,
    K: Deserialize<'de> + Ord,
    V: Deserialize<'de>,
{
    struct Unique<K, V>(PhantomData<(K, V)>);

    impl<'de, K: Deserialize<'de> + Ord, V: Deserialize<'de>> Visitor<'de> for Unique<K, V> {
        type Value = BTreeMap<K, V>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a map")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut items: A) -> Result<Self::Value, A::Error> {
            let mut map = BTreeMap::new();
            while let Some((key, value)) = items.next_entry()? {
                if map.insert(key, value).is_some() {
                    return Err(A::Error::custom("a key comes twice"));
                }
            }
            Ok(map)
        }
    }

    d.deserialize_map(Unique(PhantomData))
}

/// Any JSON, read without losing anything. `Value` alone keeps the last of two equal keys.
struct Json(Value);

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct AnyJson;

        impl<'de> Visitor<'de> for AnyJson {
            type Value = Json;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON value")
            }

            fn visit_unit<E>(self) -> Result<Json, E> {
                Ok(Json(Value::Null))
            }

            fn visit_bool<E>(self, value: bool) -> Result<Json, E> {
                Ok(Json(value.into()))
            }

            fn visit_i64<E>(self, value: i64) -> Result<Json, E> {
                Ok(Json(value.into()))
            }

            fn visit_u64<E>(self, value: u64) -> Result<Json, E> {
                Ok(Json(value.into()))
            }

            fn visit_f64<E>(self, value: f64) -> Result<Json, E> {
                Ok(Json(value.into()))
            }

            fn visit_str<E>(self, value: &str) -> Result<Json, E> {
                Ok(Json(value.into()))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Json, A::Error> {
                let mut list = Vec::new();
                while let Some(Json(item)) = items.next_element()? {
                    list.push(item);
                }
                Ok(Json(Value::Array(list)))
            }

            fn visit_map<A: MapAccess<'de>>(self, items: A) -> Result<Json, A::Error> {
                let map = json_map(MapAccessDeserializer::new(items))?;
                Ok(Json(Value::Object(map.into_iter().collect())))
            }
        }

        d.deserialize_any(AnyJson)
    }
}

/// For a field that holds any JSON.
pub(crate) fn json<'de, D: Deserializer<'de>>(d: D) -> Result<Value, D::Error> {
    Json::deserialize(d).map(|json| json.0)
}

/// For a field that is left out if there is no value. If it is there, `null` is a value.
pub(crate) fn json_if_present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    json(d).map(Some)
}

/// For a map of any JSON.
pub(crate) fn json_map<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<String, Value>, D::Error> {
    let map: BTreeMap<String, Json> = unique_keys(d)?;
    Ok(map.into_iter().map(|(key, json)| (key, json.0)).collect())
}

/// What an input device sends: a key or trigger, or a stick with 2 or 3 axes.
///
/// In JSON it is a number or an array, as in UGAS playtests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InputValue {
    One(f64),
    Two([f64; 2]),
    Three([f64; 3]),
}

impl InputValue {
    #[must_use]
    pub fn axes(&self) -> &[f64] {
        match self {
            Self::One(x) => std::slice::from_ref(x),
            Self::Two(v) => v,
            Self::Three(v) => v,
        }
    }

    /// Takes 1 to 3 finite numbers.
    #[must_use]
    pub fn from_axes(axes: &[f64]) -> Option<Self> {
        if !axes.iter().all(|x| x.is_finite()) {
            return None;
        }
        match *axes {
            [x] => Some(Self::One(x)),
            [x, y] => Some(Self::Two([x, y])),
            [x, y, z] => Some(Self::Three([x, y, z])),
            _ => None,
        }
    }
}

impl Serialize for InputValue {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.axes().iter().any(|x| !x.is_finite()) {
            return Err(serde::ser::Error::custom("an input must be finite"));
        }
        match self {
            Self::One(x) if s.is_human_readable() => x.serialize(s),
            _ => self.axes().serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for InputValue {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Json {
            One(f64),
            // An array of one is refused, so each value has one spelling.
            Many(Vec<f64>),
        }
        let axes = if d.is_human_readable() {
            match Json::deserialize(d)? {
                Json::One(x) => vec![x],
                Json::Many(axes) if axes.len() > 1 => axes,
                Json::Many(_) => vec![],
            }
        } else {
            Vec::deserialize(d)?
        };
        Self::from_axes(&axes)
            .ok_or_else(|| D::Error::custom("expected a finite number, or an array of 2 or 3"))
    }
}
