use std::fmt;

use crate::MAX_BYTES;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The script can't be loaded.
    Invalid(String),
    /// The script was built for another version of the interface.
    WrongVersion { script: u32, engine: u32 },
    /// The script has no function with this name and these arguments.
    NoFunction(String),
    /// The script used up its fuel. Only wasm has any.
    TooLong,
    /// The script handed the engine more than [`crate::MAX_BYTES`] in one call.
    TooMuch,
    /// The script crashed, or asked the host for something that isn't there.
    Crashed(String),
    /// The script panicked, with this message.
    Panicked(String),
    /// The script wrote, returned or kept a NaN, or the host gave it one.
    NotANumber,
    /// The script reads an attribute that it didn't declare or that nobody registered.
    UnknownAttribute(String),
    /// A task reads a tag that it didn't declare.
    UnknownTag(String),
    /// The game's data doesn't give a task this parameter, or gives another kind of value.
    NoParameter(String),
    /// The state of a task doesn't fit the script.
    BadState,
    /// The script changed a `static`. Only wasm notices.
    KeepsState,
    /// The last call failed, so the script's memory can be half changed. Load a snapshot first.
    Broken,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(why) => write!(f, "the script can't be loaded: {why}"),
            Self::WrongVersion { script, engine } => write!(
                f,
                "the script was built for version {script} of the script interface, and this \
                 engine has version {engine}: build it again with the SDK of this engine"
            ),
            Self::NoFunction(name) => write!(f, "the script has no function `{name}` like this"),
            Self::TooLong => f.write_str("the script ran too long"),
            Self::TooMuch => write!(
                f,
                "the script gave the engine too many or too long names, texts or states in one \
                 call: the limit is {MAX_BYTES} bytes"
            ),
            Self::Crashed(why) => write!(f, "the script crashed: {why}"),
            Self::Panicked(message) => write!(f, "the script panicked: {message}"),
            Self::NotANumber => f.write_str("the script or its host gave a NaN"),
            Self::UnknownAttribute(name) => write!(
                f,
                "there is no attribute `{name}`, or the script doesn't declare that it reads it"
            ),
            Self::UnknownTag(name) => {
                write!(
                    f,
                    "the script doesn't declare that it reads the tag `{name}`"
                )
            }
            Self::NoParameter(name) => {
                write!(f, "the task has no parameter `{name}` of this kind")
            }
            Self::BadState => f.write_str("the task's state is from another version of the script"),
            Self::KeepsState => f.write_str(
                "the script changed a `static`, which a snapshot misses: keep state in the task. \
                 A `HashMap` does this too: use a `BTreeMap`",
            ),
            Self::Broken => f.write_str("the script failed before and needs a snapshot"),
        }
    }
}

impl std::error::Error for Error {}

/// An error in a calculation or a task, with its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub name: String,
    pub error: Error,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.name, self.error)
    }
}

impl std::error::Error for Failure {}
