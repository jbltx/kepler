use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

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
