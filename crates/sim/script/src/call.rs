//! One call of a script: what goes in, what comes out, and every check in between. The wasm and the
//! native build share it, so they fail in the same way.

use std::collections::BTreeMap;

use kepler_math::Pcg32;
use kepler_sdk::abi::{Action, Declare, Operation, Reason};

use crate::{Error, system::Tick};

/// How much a script can hand the engine in one call, in bytes. Each name, text and saved state
/// costs its length and [`ITEM_COST`]. A text parameter that the script reads costs the same again,
/// and so does the state of a task from the second read on.
///
/// Fuel doesn't count what the engine does with them. This decides what a script does, so it's the
/// same on every platform, for wasm and for native code.
pub const MAX_BYTES: usize = 1 << 20;

/// What each item costs on top of its length, so that many empty ones hit the limit too. It covers
/// what the engine needs to keep one.
pub const ITEM_COST: usize = 64;

/// How much of [`MAX_BYTES`] a call has used.
#[derive(Default)]
pub struct Budget(usize);

impl Budget {
    /// Call it before the engine reads, copies or looks up something of this length.
    pub fn pay(&mut self, length: usize) -> Result<(), Error> {
        let used = self.0.saturating_add(ITEM_COST).saturating_add(length);
        if used > MAX_BYTES {
            return Err(Error::TooMuch);
        }
        self.0 = used;
        Ok(())
    }
}

/// A value that the game's data gives a task.
#[derive(Clone, Debug, PartialEq)]
pub enum Parameter {
    Number(f64),
    Text(String),
}

/// A result of a calculation: a change of an attribute of the target.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub attribute: String,
    pub operation: Operation,
    pub magnitude: f64,
}

/// Something that a task does with an effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Effect {
    pub action: Action,
    pub name: String,
}

/// It holds copies, not the game itself. So a call that fails changes nothing.
#[derive(Default)]
pub struct Call {
    pub values: Vec<f64>,
    pub tags: Vec<bool>,
    pub parameters: BTreeMap<String, Parameter>,
    pub state: Vec<u8>,
    pub state_was_read: bool,
    /// A task has none.
    pub random: Option<Pcg32>,

    pub declared: Vec<(Declare, String)>,
    pub changes: Vec<Change>,
    pub marks: Vec<String>,
    pub effects: Vec<Effect>,
    pub timer: Option<f64>,
    pub saved: Option<Vec<u8>>,

    pub budget: Budget,

    /// What a system may touch. Only a system has one. Boxed, so each other call moves fewer bytes.
    pub tick: Option<Box<Tick>>,

    /// What wasm copies next into its own memory.
    #[cfg(feature = "wasm")]
    pub buffer: Vec<u8>,
}

fn number(value: f64) -> Result<f64, Error> {
    if value.is_nan() {
        Err(Error::NotANumber)
    } else {
        Ok(value)
    }
}

impl Call {
    /// # Errors
    /// If a value is a NaN.
    pub fn checked(self) -> Result<Self, Error> {
        let parameters = self.parameters.values().filter_map(|p| match p {
            Parameter::Number(value) => Some(value),
            Parameter::Text(_) => None,
        });
        for &value in self.values.iter().chain(parameters) {
            number(value)?;
        }
        Ok(self)
    }

    pub fn value(&self, index: u32) -> Result<f64, Error> {
        at(&self.values, index)
    }

    pub fn has_tag(&self, index: u32) -> Result<bool, Error> {
        at(&self.tags, index)
    }

    pub fn number(&self, name: &str) -> Result<f64, Error> {
        match self.parameters.get(name) {
            Some(Parameter::Number(value)) => Ok(*value),
            _ => Err(Error::NoParameter(name.into())),
        }
    }

    /// This also pays for the copy that the script gets.
    pub fn text(&mut self, name: &str) -> Result<&str, Error> {
        match self.parameters.get(name) {
            Some(Parameter::Text(value)) => {
                self.budget.pay(value.len())?;
                Ok(value)
            }
            _ => Err(Error::NoParameter(name.into())),
        }
    }

    /// Each read gives the same bytes, whatever the script saved since. The first one is free: a task
    /// must be able to read and save any state that it could save before.
    pub fn state(&mut self) -> Result<Vec<u8>, Error> {
        if self.state_was_read {
            self.budget.pay(self.state.len())?;
        }
        self.state_was_read = true;
        Ok(self.state.clone())
    }

    fn stream(&mut self) -> Result<&mut Pcg32, Error> {
        let none = || Error::Crashed("a task has no random numbers".into());
        self.random.as_mut().ok_or_else(none)
    }

    pub fn random(&mut self) -> Result<f64, Error> {
        Ok(self.stream()?.next_f32().into())
    }

    pub fn random_int(&mut self, min: i64, max: i64) -> Result<i32, Error> {
        let result = self.stream()?.next_int(min, max);
        result.map_err(|e| Error::Crashed(e.to_string()))
    }

    pub fn change(
        &mut self,
        operation: Operation,
        attribute: String,
        magnitude: f64,
    ) -> Result<(), Error> {
        let magnitude = number(magnitude)?;
        self.changes.push(Change {
            attribute,
            operation,
            magnitude,
        });
        Ok(())
    }

    pub fn wake_after(&mut self, seconds: f64) -> Result<(), Error> {
        if number(seconds)? < 0.0 {
            return Err(Error::Crashed(format!(
                "a task can't wake after {seconds} seconds"
            )));
        }
        self.timer = Some(seconds);
        Ok(())
    }
}

fn at<T: Copy>(list: &[T], index: u32) -> Result<T, Error> {
    let value = usize::try_from(index).ok().and_then(|i| list.get(i));
    let missing = || Error::Crashed(format!("the script didn't declare value {index}"));
    value.copied().ok_or_else(missing)
}

pub fn failure(reason: Reason, text: String) -> Error {
    match reason {
        Reason::NotANumber => Error::NotANumber,
        Reason::UnknownAttribute => Error::UnknownAttribute(text),
        Reason::UnknownTag => Error::UnknownTag(text),
        Reason::BadState => Error::BadState,
        Reason::Panic => Error::Panicked(text),
        Reason::Undeclared => Error::Undeclared(text),
        Reason::ReadOnly => Error::ReadOnly(text),
    }
}
