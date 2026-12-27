//! Where two runs differ: the first tick, and what their states hold there.

use crate::file::Replay;
use crate::run::Game;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Names a value of the state. Two places never look the same as text.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    /// Belongs to no entity.
    Global(String),
    Of {
        entity: String,
        what: Reading,
    },
}

/// What a value of an entity is.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reading {
    /// The Base Value of an attribute, or else its Current Value.
    Attribute { name: String, base: bool },
    /// All active effects.
    Effects,
    /// Something that this game has, such as where the entity is.
    Other(&'static str),
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Global(name) => Name(name).fmt(f),
            Self::Of { entity, what } => match what {
                Reading::Attribute { name, base } => {
                    let end = if *base { ".base" } else { "" };
                    write!(f, "{}.{}{end}", Name(entity), Name(name))
                }
                Reading::Effects => write!(f, "{} (active effects)", Name(entity)),
                Reading::Other(what) => write!(f, "{} ({what})", Name(entity)),
            },
        }
    }
}

/// Shows a name. Any with a dot, a space or the like gets quotes, so that it can't pass for
/// the text around it.
pub(crate) struct Name<'a>(pub &'a str);

impl fmt::Display for Name<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let plain = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-');
        if !self.0.is_empty() && self.0.chars().all(plain) {
            f.write_str(self.0)
        } else {
            write!(f, "{:?}", self.0)
        }
    }
}

/// A value to show.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Number(f64),
    Text(String),
}

impl From<f64> for Value {
    /// An infinity becomes text: many formats, such as JSON, have no number for it.
    fn from(number: f64) -> Self {
        if number.is_finite() {
            Self::Number(number)
        } else {
            Self::Text(number.to_string())
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(number) => number.fmt(f),
            Self::Text(text) => f.write_str(text),
        }
    }
}

/// The ticks that two runs share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shared {
    pub first: u64,
    pub last: u64,
    /// The first of these ticks whose state hashes differ.
    pub differs: Option<u64>,
}

/// Compares the state hashes of two runs. Nothing is played. `None` if they have no tick in common.
#[must_use]
pub fn compare<I>(a: &Replay<I>, b: &Replay<I>) -> Option<Shared> {
    let first = a.first().max(b.first());
    let last = a.last().min(b.last());
    (first <= last).then(|| Shared {
        first,
        last,
        differs: (first..=last).find(|tick| a.hash_at(*tick) != b.hash_at(*tick)),
    })
}

/// A value that differs. `None` on the side that doesn't have it.
#[derive(Clone, Debug, PartialEq)]
pub struct Difference {
    pub place: Place,
    pub a: Option<Value>,
    pub b: Option<Value>,
}

/// How two states differ.
#[derive(Clone, Debug, PartialEq)]
pub struct Differences {
    /// All components and resources that differ. `world` stands for the tick and the entity table.
    pub parts: Vec<&'static str>,
    /// The [`values`](Game::values) that differ. A part can differ in something that isn't among them.
    pub values: Vec<Difference>,
}

/// Compares the states of two games.
///
/// # Errors
/// If a state can't be saved.
pub fn differences<G: Game>(a: &G, b: &G) -> Result<Differences, kepler_ecs::Error> {
    let parts = differing(&a.world().part_hashes()?, &b.world().part_hashes()?);
    let (a, b) = (a.values(), b.values());
    let value = |place: Place| Difference {
        a: a.get(&place).cloned(),
        b: b.get(&place).cloned(),
        place,
    };
    Ok(Differences {
        parts,
        values: differing(&a, &b).into_iter().map(value).collect(),
    })
}

/// The keys that one of the maps lacks, or that have two values.
fn differing<K: Ord + Clone, V: PartialEq>(a: &BTreeMap<K, V>, b: &BTreeMap<K, V>) -> Vec<K> {
    let keys: BTreeSet<&K> = a.keys().chain(b.keys()).collect();
    let differ = keys.into_iter().filter(|key| a.get(key) != b.get(key));
    differ.cloned().collect()
}
