//! Where two runs differ: the first tick, and what their states hold there.

use crate::file::Replay;
use crate::run::Game;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Names a value of the state.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Place {
    /// `None` if it belongs to no entity.
    pub entity: Option<String>,
    /// Such as `Health.base`.
    pub name: String,
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.entity {
            Some(entity) => write!(f, "{entity}.{}", self.name),
            None => f.write_str(&self.name),
        }
    }
}

/// A value to show.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Value {
    Number(f64),
    Text(String),
}

impl From<f64> for Value {
    /// An infinity becomes text: JSON has no number for it.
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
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
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Difference {
    #[serde(flatten)]
    pub place: Place,
    pub a: Option<Value>,
    pub b: Option<Value>,
}

/// How two states differ.
#[derive(Clone, Debug, PartialEq, Serialize)]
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
