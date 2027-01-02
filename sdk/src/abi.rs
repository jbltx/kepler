//! The interface between a script and the engine. Script authors don't need it.
//!
//! A script only calls [`Host`]. As wasm, each function there is an import of the module `kepler`.
//! As native code, it's a call. Any change here, or in the bytes of [`crate::State`], needs a new
//! [`VERSION`].

use alloc::{string::String, vec::Vec};

use crate::{ExecCalc, System, Task, calc, system, task};

/// Raise it here and in the export name in [`crate::script!`].
pub const VERSION: u32 = 1;

/// Why an entry runs. For a task, `WAKE + n` means that number `n` of its `WAKES` happened. A
/// calculation has only `START`.
pub const START: u32 = 0;
pub const CANCEL: u32 = 1;
pub const TIMER: u32 = 2;
pub const WAKE: u32 = 3;

/// What a script crate offers. [`crate::script!`] makes it.
#[derive(Clone, Copy)]
pub struct Script {
    pub entries: &'static [Entry],
}

#[derive(Clone, Copy)]
pub struct Entry {
    pub name: &'static str,
    pub describe: fn(&'static str, &dyn Host),
    pub run: fn(u32, &dyn Host),
}

impl Entry {
    #[must_use]
    pub const fn calculation<T: ExecCalc>(name: &'static str) -> Self {
        Self {
            name,
            describe: calc::describe::<T>,
            run: calc::run::<T>,
        }
    }

    #[must_use]
    pub const fn task<T: Task>(name: &'static str) -> Self {
        Self {
            name,
            describe: task::describe::<T>,
            run: task::run::<T>,
        }
    }

    #[must_use]
    pub const fn system<T: System>(name: &'static str) -> Self {
        Self {
            name,
            describe: system::describe::<T>,
            run: system::run::<T>,
        }
    }
}

/// An enum that crosses the interface as a number.
macro_rules! numbered {
    ($(#[$meta:meta])* $name:ident { $($(#[$about:meta])* $case:ident),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($(#[$about])* $case),+ }

        impl $name {
            #[must_use]
            pub fn from_number(number: u32) -> Option<Self> {
                let index = usize::try_from(number).ok()?;
                [$(Self::$case),+].get(index).copied()
            }

            #[must_use]
            pub const fn number(self) -> u32 {
                self as u32
            }
        }
    };
}

numbered! {
    /// A part of what a script offers. The first two start an entry, the others add to it.
    Declare {
        Calculation,
        Task,
        SourceOnApplication,
        SourceOnExecution,
        TargetOnApplication,
        TargetOnExecution,
        /// Its name is empty.
        NotPredictable,
        WakeOnAttribute,
        WakeOnTag,
        WakeOnEvent,
        /// The rest start or add to a system. Its parts are numbered in this order, those that it
        /// reads first.
        System,
        ReadsComponent,
        ReadsResource,
        WritesComponent,
        WritesResource,
    }
}

numbered! {
    /// What a system asks about the bodies that physics moves, and about what is where, and how it
    /// moves them. The engine answers from the body of an entity, not from a part that the system
    /// declares.
    Ask {
        /// Of `entity`: `[x, y, z, qx, qy, qz, qw]`.
        Transform,
        /// Of `entity`: `[x, y, z]`, per second.
        Velocity,
        /// `[x, y, z, radius]`: the entities whose bodies touch it, as numbers of 8 bytes.
        OverlapSphere,
        /// `[x, y, z, half x, half y, half z, qx, qy, qz, qw]`, as `OverlapSphere`.
        OverlapBox,
        /// `[x, y, z, direction x, y, z, length, half angle]`: the entities whose bodies' centres
        /// are in the cone, as `OverlapSphere`.
        OverlapCone,
        /// `[x, y, z, motion x, y, z]`: what the ray meets, nearest first. Each hit is the entity,
        /// then the distance, the point and the normal as numbers.
        Ray,
        /// Whether a ray from the centre of `entity` meets `other` first: 1 or 0, as one byte.
        Sight,
        /// Moves the body of `entity` to `[x, y, z, qx, qy, qz, qw]` and keeps its velocity. No
        /// answer.
        SetTransform,
        /// Sets how fast the dynamic body of `entity` moves: `[x, y, z]`, per second. No answer.
        SetVelocity,
        /// Sets how fast the dynamic body of `entity` spins: `[x, y, z]`, radians per second about
        /// each axis. No answer.
        SetAngularVelocity,
    }
}

numbered! {
    /// What a system reads or does through UGAS, by the name of an attribute, a tag, an effect or an
    /// ability.
    /// The engine goes through the UGAS runtime, so prediction, cues and replays see it as any other
    /// effect. An attribute, effect, tag or ability that the game lacks is an error.
    Gameplay {
        /// The Current Value of an attribute of `entity`: one number.
        Attribute,
        /// The Base Value of an attribute of `entity`: one number.
        BaseAttribute,
        /// How often `entity` has a tag or one below it: one number of 8 bytes.
        Tag,
        /// Applies an effect to `entity` at level 1, with nobody as the instigator: the handle of
        /// the instance, as a number of 8 bytes, or 0 if a rule of the effect refused it. An
        /// effect that stacks, merges or refreshes gives the handle of the instance that it joined.
        Apply,
        /// Removes every instance of an effect from `entity`: how many went, as a number of 8
        /// bytes.
        Remove,
        /// Grants a tag to `entity`, with an effect that the engine makes for each tag that the
        /// game's effects grant: 1 or 0 as `Apply`.
        Grant,
        /// Takes back the earliest grant of a tag by `Grant`: 1 if there was one, else 0.
        Revoke,
        /// Removes the one instance of an effect whose handle `Apply` gave, written in `name` as
        /// decimal digits, such as `12`. No bytes. A handle that names no instance of `entity`,
        /// such as one that ended or went, is an error.
        RemoveHandle,
        /// Takes `entity` out of every region it is in, now: each region takes back what it
        /// applied, as when the entity walks out. The name is empty. How many regions it left, as
        /// a number of 8 bytes. If it takes part in regions, it enters again at the next update
        /// where its anchor is inside.
        LeaveRegions,
        /// From the next update of the regions on, `entity` is in none: it leaves those it is in,
        /// and enters none until `LetIn`. The name is empty. 1 if it took part before, else 0.
        KeepOut,
        /// Undoes `KeepOut`: `entity` enters regions again where its anchor is inside. The name is
        /// empty. 1 if it was kept out before, else 0.
        LetIn,
        /// Tries the ability of `entity` with this name on a target, through the UGAS runtime, so
        /// costs, cooldowns, tags and range apply. The name is the target as decimal digits, a
        /// space, then the ability, such as `12 Strike`. 1 if it started, else 0. An ability that
        /// the game lacks is an error.
        Activate,
        /// Whether `entity` has an attribute: 1 or 0, as one byte. An attribute that it lacks is
        /// no error here.
        HasAttribute,
    }
}

numbered! {
    /// How the result of a calculation changes the base value (UGAS 9.5).
    Operation { Add, Multiply, AddPost, Override }
}

numbered! {
    /// What a task asks for. These are the core tasks of UGAS 10.8 with the same names.
    Action { ApplyEffectToOwner, RemoveEffectFromOwner, ApplyEffectToTarget }
}

numbered! {
    /// Why a script gives up.
    Reason { NotANumber, UnknownAttribute, UnknownTag, BadState, Panic, Undeclared, ReadOnly }
}

/// What the engine does for a script. If one of these can't be done, it doesn't return: the script
/// ends there, and the engine drops everything that the call did.
pub trait Host {
    fn declare(&self, what: Declare, name: &str);

    /// The value of a declared attribute. For a calculation, those of the source come first.
    fn value(&self, index: u32) -> f64;
    /// Whether the owner has a declared tag.
    fn has_tag(&self, index: u32) -> bool;
    /// A parameter of a task, from the game's data.
    fn number(&self, name: &str) -> f64;
    fn text(&self, name: &str) -> String;
    /// What the task saved in an earlier call. Reading it again gives the same bytes, also after
    /// [`Host::save`]. Only the first read in a call is free.
    fn state(&self) -> Vec<u8>;

    fn random(&self) -> f64;
    fn random_int(&self, min: i64, max: i64) -> i32;

    fn change(&self, operation: Operation, attribute: &str, magnitude: f64);
    fn mark(&self, tag: &str);
    fn act(&self, action: Action, effect: &str);
    fn wake_after(&self, seconds: f64);
    /// Keeps a task alive. One that doesn't save has ended.
    fn save(&self, state: &[u8]);

    /// For a system. `part` is a number of a declared part, and `entity` is 0 for a resource.
    fn entities(&self, part: u32) -> Vec<u64>;
    fn has(&self, part: u32, entity: u64) -> bool;
    /// It's an error if there is no value.
    fn get(&self, part: u32, entity: u64) -> Vec<f64>;
    fn put(&self, part: u32, entity: u64, value: &[f64]);
    fn remove(&self, part: u32, entity: u64);
    fn spawn(&self) -> u64;
    fn despawn(&self, entity: u64) -> bool;
    fn players(&self) -> u32;
    fn action(&self, player: u32, name: &str) -> f64;
    /// Each entity that a player controls, with that player, the lowest number first: by `u64`,
    /// so that [`crate::Tick::player_of`] can search it.
    fn controlled(&self) -> Vec<(u64, u32)>;
    /// `entity` and `other` are 0 where the question has none. The answer's bytes are as [`Ask`]
    /// says.
    fn ask(&self, ask: Ask, entity: u64, other: u64, numbers: &[f64]) -> Vec<u8>;
    /// `name` is of an attribute, a tag or an effect. The answer's bytes are as [`Gameplay`] says.
    fn gameplay(&self, what: Gameplay, entity: u64, name: &str) -> Vec<u8>;

    fn fail(&self, reason: Reason, text: &str) -> !;
}
