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
    /// Too many calls of the script were inside each other. Only wasm counts them.
    TooDeep,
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
    /// The machine has too little memory, or something else that isn't the script's fault. On another
    /// machine the script would go on, so the game can't: a player who took this for a failed
    /// script would leave the state that the others have. Only wasm notices.
    Machine(String),
    /// The last call failed, so the script's memory can be half changed. Load a snapshot first.
    Broken,
    /// A system uses a part of the world that it doesn't declare.
    Undeclared(String),
    /// A system writes a part that it declares only to read.
    ReadOnly(String),
    /// The world has no part of this name that scripts can use.
    NoPart(String),
    /// A system reads a component, by its name, of an entity that has none.
    NoComponent(String, String),
    /// A system gives a component to an entity that isn't alive.
    NoEntity(String),
    /// A system asks about the body of an entity that has none.
    NoBody(String),
    /// A system asks a question about space that has no answer, such as one with a negative
    /// radius. It says why.
    Query(String),
    /// A system names an effect that the game lacks.
    NoEffect(String),
    /// A system names a tag that no effect of the game grants, so the engine can't grant it.
    NoTag(String),
    /// A system reads a tag that no controller can ever have.
    NoSuchTag(String),
    /// A system removes an effect by a handle that the entity doesn't have, or no longer: its
    /// instance ended or went. The handle, then the entity.
    NoHandle(String, String),
    /// A system tries an ability that the game lacks.
    NoAbility(String),
    /// A system reads an attribute, by its name, of an entity that lacks it.
    NoAttribute(String, String),
    /// A system reads or changes the attributes, tags, effects or abilities of an entity without a UGAS
    /// controller.
    NoController(String),
    /// UGAS refused what a system did, such as an effect that would write a Base Value beyond `f64`.
    Gameplay(String),
    /// The world can't be saved, so a failed system couldn't be undone. It's not the script's
    /// fault: the world was wrong before.
    World(String),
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
            Self::TooDeep => f.write_str("the script's calls went too deep into each other"),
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
                "the script changed a `static`, which a snapshot misses: keep state in the task",
            ),
            Self::Machine(why) => {
                write!(
                    f,
                    "this machine can't run the script, so the game must stop: {why}"
                )
            }
            Self::Broken => f.write_str("the script failed before and needs a snapshot"),
            Self::Undeclared(name) => write!(
                f,
                "the system uses `{name}`, which it doesn't declare in `READS` or `WRITES`"
            ),
            Self::ReadOnly(name) => write!(
                f,
                "the system writes `{name}`, which it declares only in `READS`"
            ),
            Self::NoPart(name) => write!(
                f,
                "the world has no part `{name}` of the kind that the system declares"
            ),
            Self::NoComponent(name, entity) => {
                write!(f, "entity {entity} has no `{name}`")
            }
            Self::NoEntity(entity) => write!(f, "entity {entity} isn't alive"),
            Self::NoBody(entity) => write!(f, "entity {entity} has no body"),
            Self::Query(why) => write!(f, "the question has no answer: {why}"),
            Self::NoEffect(name) => write!(f, "the game has no effect `{name}`"),
            Self::NoTag(name) => write!(f, "no effect of the game grants the tag `{name}`"),
            Self::NoSuchTag(name) => write!(f, "the game has no tag `{name}`"),
            Self::NoHandle(handle, entity) => write!(
                f,
                "entity {entity} has no effect with the handle `{handle}`: it ended or went"
            ),
            Self::NoAbility(name) => write!(f, "the game has no ability `{name}`"),
            Self::NoAttribute(name, entity) => {
                write!(f, "entity {entity} has no attribute `{name}`")
            }
            Self::NoController(entity) => write!(f, "entity {entity} has no UGAS controller"),
            Self::Gameplay(why) => write!(f, "UGAS refused it: {why}"),
            Self::World(why) => write!(f, "the world can't be saved before the system: {why}"),
        }
    }
}

impl std::error::Error for Error {}

/// For a part of the module that is outside its memory or table from the start.
#[cfg(feature = "wasm")]
pub const NO_ROOM: &str = "its data doesn't fit in its memory";

#[cfg(feature = "wasm")]
pub fn machine(why: &str) -> Error {
    Error::Machine(why.into())
}

/// Why wasm stopped, from what the engine's globals say. Each engine words its own errors
/// differently, so their text isn't here.
#[cfg(feature = "wasm")]
pub fn trapped(fuel: i32, depth: i32, no_memory: i32) -> Error {
    if no_memory != 0 {
        machine("it has no memory left")
    } else if fuel < 0 {
        Error::TooLong
    } else if depth < 0 {
        Error::TooDeep
    } else {
        let why = "it had no memory left, or it used memory that isn't its own";
        Error::Crashed(why.into())
    }
}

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

#[cfg(all(test, feature = "wasm"))]
mod tests {
    use super::*;

    #[test]
    fn a_machine_without_memory_is_not_the_script_s_fault() {
        let error = trapped(-1, -1, 1);
        assert!(matches!(error, Error::Machine(_)));
        assert!(error.to_string().contains("the game must stop"));
        assert_eq!(trapped(-1, 5, 0), Error::TooLong);
        assert_eq!(trapped(0, -5, 0), Error::TooDeep);
        assert!(matches!(trapped(0, 0, 0), Error::Crashed(_)));
    }
}
