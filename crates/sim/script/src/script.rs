use std::collections::{BTreeMap, BTreeSet};

use kepler_ecs::{Entity, World};
use kepler_math::Pcg32;
use kepler_sdk::{
    CaptureTime,
    abi::{self, Declare},
};

#[cfg(all(feature = "wasm", not(target_arch = "wasm32")))]
use crate::wasm::Module;
#[cfg(all(feature = "wasm", target_arch = "wasm32"))]
use crate::web::Module;
#[cfg(feature = "wasm")]
use crate::{
    Engine,
    wasm_script::{self, WasmScript},
};
use crate::{
    Error, Failure, Parameter,
    call::{Call, Change, Effect},
    native,
    system::{self, Access},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The one who applied the effect.
    Source,
    /// The one who has the effect.
    Target,
}

/// An attribute that a calculation reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capture {
    pub side: Side,
    pub attribute: String,
    pub time: CaptureTime,
}

/// What the engine must know about an `ExecCalc_*` before it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Calculation {
    /// Those of the source come first.
    pub captures: Vec<Capture>,
    /// `false` if only the server may run it.
    pub predictable: bool,
}

/// What wakes a task. All of it is about the owner of the ability.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wake {
    Attribute(String),
    Tag(String),
    Event(String),
}

/// What the engine must know about a custom task before it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub wakes: Vec<Wake>,
}

/// What the engine must know about a system before it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct System {
    pub reads: Vec<Access>,
    /// It may also read these, and add and remove the components among them.
    pub writes: Vec<Access>,
}

/// What a system needs from the game, besides the world.
pub trait SystemHost {
    /// The action values of this tick, one map for each player. An action that isn't there is 0.
    fn actions(&self) -> Vec<BTreeMap<String, f64>>;
    /// The world's stream for systems.
    fn random(&mut self) -> &mut Pcg32;
    /// The player who controls each entity, for [`kepler_sdk::Tick::controlled`]: an entity that
    /// isn't there has nobody. Empty, the default, if nobody controls anything. The engine gives
    /// them to a script by the entity's number, whatever the order here.
    fn controlled(&self) -> BTreeMap<Entity, u32> {
        BTreeMap::new()
    }
    /// How the game answers questions about bodies and space. `None`, the default, if it has no
    /// bodies: then each question fails.
    fn space(&self) -> Option<system::Space> {
        None
    }
    /// How the game reads and changes attributes, tags and effects for a system. `None`, the
    /// default, if it has no UGAS: then each call fails.
    fn play(&self) -> Option<system::Play> {
        None
    }
}

/// What a calculation needs from the game.
pub trait ExecutionHost {
    /// The value of an attribute, read when `capture.time` says. `None` if that side doesn't have
    /// the attribute.
    fn capture(&self, capture: &Capture) -> Option<f64>;
    /// The stream of the effect that executes.
    fn random(&mut self) -> &mut Pcg32;
}

/// What a task needs from the game: the owner of the ability.
pub trait TaskHost {
    /// The current value. `None` if the owner doesn't have the attribute.
    fn attribute(&self, name: &str) -> Option<f64>;
    fn has_tag(&self, tag: &str) -> bool;
}

/// What a calculation gives back. Nothing of it is in the game yet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    /// In the order of the script.
    pub changes: Vec<Change>,
    /// How the script marked this execution, such as `Hit.Critical`.
    pub tags: Vec<String>,
}

/// Why a waiting task runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// The one with this index in [`Task::wakes`] happened.
    Wake(usize),
    /// The time of [`Step::timer`] is over.
    Timer,
    /// The ability is cancelled. The task cleans up and ends.
    Cancel,
}

/// What a call of a task gives back.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// What the world keeps until the next call. `None` if the task has ended.
    pub state: Option<Vec<u8>>,
    /// Run it again after this many seconds, with [`Cause::Timer`]. This replaces an earlier timer,
    /// and `None` changes nothing.
    pub timer: Option<f64>,
    /// What to do now, in this order.
    pub effects: Vec<Effect>,
}

enum Kind {
    Calculation(Calculation),
    Task(Task),
    System(System),
}

struct Entry {
    index: u32,
    kind: Kind,
}

enum Code {
    Native(kepler_sdk::Script),
    #[cfg(feature = "wasm")]
    Wasm(Box<WasmScript>),
}

impl Code {
    fn run(&mut self, entry: u32, cause: u32, call: Call) -> Result<Call, Error> {
        let (call, result) = self.run_keeping(entry, cause, call);
        result.map(|()| call)
    }

    /// Gives the call back also when it fails.
    fn run_keeping(&mut self, entry: u32, cause: u32, call: Call) -> (Call, Result<(), Error>) {
        match self {
            Self::Native(script) => {
                let run = script.entries[entry as usize].run;
                native::run_keeping(call, |host| run(cause, host))
            }
            #[cfg(feature = "wasm")]
            Self::Wasm(script) => script.run(entry, cause, call),
        }
    }
}

/// A script crate, as native code or as wasm.
///
/// It holds no state of the game. A call that fails changes nothing, and the next one works.
pub struct Script {
    code: Code,
    entries: BTreeMap<String, Entry>,
}

impl Script {
    /// Takes the `SCRIPT` of a crate that is compiled into this program. The compiler makes sure
    /// that it has the right version.
    ///
    /// # Errors
    /// If it offers two things with the same name.
    pub fn native(script: kepler_sdk::Script) -> Result<Self, Error> {
        let described = native::run(Call::default(), |host| {
            for entry in script.entries {
                (entry.describe)(entry.name, host);
            }
        })?;
        let entries = read(described.declared)?;
        let code = Code::Native(script);
        Ok(Self { code, entries })
    }

    /// Loads a crate that was built for `wasm32-unknown-unknown`, at once. A browser can't, so
    /// there only [`Script::load`] exists.
    ///
    /// # Errors
    /// If it was built for another version of the interface, isn't a valid script, or offers two
    /// things with the same name.
    #[cfg(all(feature = "wasm", not(target_arch = "wasm32")))]
    pub fn wasm(engine: &Engine, bytes: &[u8]) -> Result<Self, Error> {
        Self::ready(&wasm_script::compile(engine, bytes)?)
    }

    /// Starts to load a crate that was built for `wasm32-unknown-unknown`. A browser compiles it in
    /// the background, so do this before the first tick: a tick can't wait. The other functions of
    /// a script don't wait for anything.
    #[cfg(feature = "wasm")]
    #[must_use]
    pub fn load(engine: &Engine, bytes: &[u8]) -> Loading {
        Loading(Some(wasm_script::compile(engine, bytes)))
    }

    #[cfg(feature = "wasm")]
    fn ready(module: &Module) -> Result<Self, Error> {
        let (script, described) = WasmScript::new(module)?;
        let entries = read(described.declared)?;
        let code = Code::Wasm(Box::new(script));
        Ok(Self { code, entries })
    }

    /// Every name that the script offers, sorted.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    #[must_use]
    pub fn calculation(&self, name: &str) -> Option<&Calculation> {
        match &self.entries.get(name)?.kind {
            Kind::Calculation(calculation) => Some(calculation),
            Kind::Task(_) | Kind::System(_) => None,
        }
    }

    #[must_use]
    pub fn task(&self, name: &str) -> Option<&Task> {
        match &self.entries.get(name)?.kind {
            Kind::Task(task) => Some(task),
            Kind::Calculation(_) | Kind::System(_) => None,
        }
    }

    #[must_use]
    pub fn system(&self, name: &str) -> Option<&System> {
        match &self.entries.get(name)?.kind {
            Kind::System(system) => Some(system),
            Kind::Calculation(_) | Kind::Task(_) => None,
        }
    }

    /// Runs a system once over the world. The game calls each of its systems once per tick, in the
    /// order of its project.
    ///
    /// # Errors
    /// If it isn't there, the world lacks a part that it declares, or it fails. Then the world and
    /// the random stream are as they were before, and the error names the system.
    pub fn run_system(
        &mut self,
        name: &str,
        world: &mut World,
        host: &mut impl SystemHost,
    ) -> Result<(), Failure> {
        let result = self.try_run_system(name, world, host);
        result.map_err(|error| failure(name, error))
    }

    fn try_run_system(
        &mut self,
        name: &str,
        world: &mut World,
        host: &mut impl SystemHost,
    ) -> Result<(), Error> {
        let Some(Entry {
            index,
            kind: Kind::System(system),
        }) = self.entries.get(name)
        else {
            return Err(Error::NoFunction(name.into()));
        };
        let reads = system.reads.iter().map(|a| (a.clone(), false));
        let parts: Vec<_> = reads
            .chain(system.writes.iter().map(|a| (a.clone(), true)))
            .collect();
        if let Some((missing, _)) = parts.iter().find(|(a, _)| !a.exists(world)) {
            return Err(Error::NoPart(missing.name().into()));
        }
        // Undoes all that a failed call did, spawned entities included.
        let before = world.save().map_err(|e| Error::World(e.to_string()))?;
        let call = Call {
            random: Some(host.random().clone()),
            tick: Some(Box::new(system::Tick {
                parts,
                actions: host.actions(),
                controlled: host.controlled(),
                world: std::mem::take(world),
                space: host.space(),
                play: host.play(),
            })),
            ..Call::default()
        };
        let (mut call, result) = self.code.run_keeping(*index, abi::START, call);
        *world = call.tick.take().expect("the call keeps the world").world;
        match result {
            Ok(()) => {
                if let Some(random) = call.random {
                    *host.random() = random;
                }
                Ok(())
            }
            Err(error) => {
                // A world that saved its state loads it again.
                world
                    .load(&before)
                    .map_err(|e| Error::World(e.to_string()))?;
                Err(error)
            }
        }
    }

    /// Runs a calculation once.
    ///
    /// # Errors
    /// If it isn't there or fails. Then the random stream is where it was.
    pub fn calculate(
        &mut self,
        name: &str,
        host: &mut impl ExecutionHost,
    ) -> Result<Outcome, Failure> {
        let result = self.try_calculate(name, host);
        result.map_err(|error| failure(name, error))
    }

    fn try_calculate(
        &mut self,
        name: &str,
        host: &mut impl ExecutionHost,
    ) -> Result<Outcome, Error> {
        let Some(Entry {
            index,
            kind: Kind::Calculation(calculation),
        }) = self.entries.get(name)
        else {
            return Err(Error::NoFunction(name.into()));
        };
        // A loop into a Vec of the right size, not `collect` into a `Result`: that one grows the
        // Vec step by step, and the compiler inlines it or not from one build to the next.
        let mut values = Vec::with_capacity(calculation.captures.len());
        for capture in &calculation.captures {
            let value = host.capture(capture);
            values.push(value.ok_or_else(|| Error::UnknownAttribute(capture.attribute.clone()))?);
        }
        let call = Call {
            values,
            random: Some(host.random().clone()),
            ..Call::default()
        };
        let call = self.code.run(*index, abi::START, call.checked()?)?;
        if let Some(random) = call.random {
            *host.random() = random;
        }
        Ok(Outcome {
            changes: call.changes,
            tags: call.marks,
        })
    }

    /// Starts a task with the parameters from the game's data.
    ///
    /// # Errors
    /// If it isn't there or fails.
    pub fn start_task(
        &mut self,
        name: &str,
        parameters: &BTreeMap<String, Parameter>,
        host: &impl TaskHost,
    ) -> Result<Step, Failure> {
        let call = Call {
            parameters: parameters.clone(),
            ..Call::default()
        };
        let result = self.run_task(name, abi::START, call, host);
        result.map_err(|error| failure(name, error))
    }

    /// Runs a waiting task. `state` is what the last [`Step`] gave.
    ///
    /// # Errors
    /// If it isn't there or fails. The caller still has the old state then.
    pub fn resume_task(
        &mut self,
        name: &str,
        state: &[u8],
        cause: Cause,
        host: &impl TaskHost,
    ) -> Result<Step, Failure> {
        let call = Call {
            state: state.into(),
            ..Call::default()
        };
        let cause = match cause {
            Cause::Wake(index) => match self.task(name) {
                Some(task) if index < task.wakes.len() => abi::WAKE + number(index),
                _ => {
                    let what = format!("{name}, wake {index}");
                    return Err(failure(name, Error::NoFunction(what)));
                }
            },
            Cause::Timer => abi::TIMER,
            Cause::Cancel => abi::CANCEL,
        };
        let result = self.run_task(name, cause, call, host);
        result.map_err(|error| failure(name, error))
    }

    fn run_task(
        &mut self,
        name: &str,
        cause: u32,
        mut call: Call,
        host: &impl TaskHost,
    ) -> Result<Step, Error> {
        let Some(Entry {
            index,
            kind: Kind::Task(task),
        }) = self.entries.get(name)
        else {
            return Err(Error::NoFunction(name.into()));
        };
        for wake in &task.wakes {
            match wake {
                Wake::Attribute(name) => {
                    let value = host.attribute(name);
                    let unknown = || Error::UnknownAttribute(name.clone());
                    call.values.push(value.ok_or_else(unknown)?);
                }
                Wake::Tag(name) => call.tags.push(host.has_tag(name)),
                Wake::Event(_) => {}
            }
        }
        let call = self.code.run(*index, cause, call.checked()?)?;
        Ok(Step {
            // A task that ended has no timer either.
            timer: call.timer.filter(|_| call.saved.is_some()),
            state: call.saved,
            effects: call.effects,
        })
    }
}

/// A script that the engine is compiling, from [`Script::load`].
///
/// Each clone gives a script of its own, from code that is compiled once. So a page that loaded a
/// script once starts it again at once, without waiting.
#[cfg(feature = "wasm")]
#[derive(Clone)]
pub struct Loading(Option<Result<Module, Error>>);

#[cfg(feature = "wasm")]
impl Loading {
    /// Gives the script or its error once, and `None` before and after. Ask again in the next frame
    /// of the loading screen: a browser goes on only when the engine isn't running.
    pub fn poll(&mut self) -> Option<Result<Script, Error>> {
        if let Some(Ok(module)) = &self.0 {
            // Not ready is `None`, which keeps the module.
            if let Err(error) = module.ready()? {
                self.0 = Some(Err(error));
            }
        }
        Some(self.0.take()?.and_then(|module| Script::ready(&module)))
    }
}

fn failure(name: &str, error: Error) -> Failure {
    let name = name.into();
    Failure { name, error }
}

fn number(index: usize) -> u32 {
    u32::try_from(index).expect("a short list")
}

/// Reads the script's description of itself.
fn read(declared: Vec<(Declare, String)>) -> Result<BTreeMap<String, Entry>, Error> {
    use CaptureTime::{OnApplication, OnExecution};

    let mut entries: Vec<(String, Kind)> = vec![];
    for (what, name) in declared {
        match what {
            Declare::Calculation => {
                let calculation = Calculation {
                    captures: vec![],
                    predictable: true,
                };
                entries.push((name, Kind::Calculation(calculation)));
            }
            Declare::Task => entries.push((name, Kind::Task(Task { wakes: vec![] }))),
            Declare::SourceOnApplication => {
                capture(&mut entries, Side::Source, name, OnApplication)?
            }
            Declare::SourceOnExecution => capture(&mut entries, Side::Source, name, OnExecution)?,
            Declare::TargetOnApplication => {
                capture(&mut entries, Side::Target, name, OnApplication)?
            }
            Declare::TargetOnExecution => capture(&mut entries, Side::Target, name, OnExecution)?,
            Declare::NotPredictable => last_calculation(&mut entries)?.predictable = false,
            Declare::WakeOnAttribute => wake(&mut entries, Wake::Attribute(name))?,
            Declare::WakeOnTag => wake(&mut entries, Wake::Tag(name))?,
            Declare::WakeOnEvent => wake(&mut entries, Wake::Event(name))?,
            Declare::System => {
                let system = System {
                    reads: vec![],
                    writes: vec![],
                };
                entries.push((name, Kind::System(system)));
            }
            Declare::ReadsComponent => access(&mut entries, Access::Component(name), false)?,
            Declare::ReadsResource => access(&mut entries, Access::Resource(name), false)?,
            Declare::WritesComponent => access(&mut entries, Access::Component(name), true)?,
            Declare::WritesResource => access(&mut entries, Access::Resource(name), true)?,
        }
    }
    let mut named = BTreeMap::new();
    for (index, (name, kind)) in entries.into_iter().enumerate() {
        match &kind {
            Kind::Calculation(calculation) => check_captures(calculation)?,
            Kind::System(system) => check_parts(system)?,
            Kind::Task(_) => {}
        }
        let index = number(index);
        if named.insert(name.clone(), Entry { index, kind }).is_some() {
            return Err(Error::Invalid(format!("it has two entries `{name}`")));
        }
    }
    Ok(named)
}

/// The script asks by name, so it could never read the second one of the same name.
fn check_captures(calculation: &Calculation) -> Result<(), Error> {
    let mut seen = BTreeSet::new();
    for Capture {
        side, attribute, ..
    } in &calculation.captures
    {
        if !seen.insert((*side == Side::Target, attribute)) {
            let why = format!("a calculation reads `{attribute}` twice from one side");
            return Err(Error::Invalid(why));
        }
    }
    Ok(())
}

/// The SDK never describes itself like this.
fn unordered() -> Error {
    Error::Invalid("its description has another order".into())
}

fn last_calculation(entries: &mut [(String, Kind)]) -> Result<&mut Calculation, Error> {
    match entries.last_mut() {
        Some((_, Kind::Calculation(calculation))) => Ok(calculation),
        _ => Err(unordered()),
    }
}

fn capture(
    entries: &mut [(String, Kind)],
    side: Side,
    attribute: String,
    time: CaptureTime,
) -> Result<(), Error> {
    last_calculation(entries)?.captures.push(Capture {
        side,
        attribute,
        time,
    });
    Ok(())
}

fn wake(entries: &mut [(String, Kind)], wake: Wake) -> Result<(), Error> {
    match entries.last_mut() {
        Some((_, Kind::Task(task))) => {
            task.wakes.push(wake);
            Ok(())
        }
        _ => Err(unordered()),
    }
}

fn access(entries: &mut [(String, Kind)], access: Access, write: bool) -> Result<(), Error> {
    match entries.last_mut() {
        Some((_, Kind::System(system))) => {
            let list = if write {
                &mut system.writes
            } else {
                &mut system.reads
            };
            list.push(access);
            Ok(())
        }
        _ => Err(unordered()),
    }
}

/// The script asks by name, so a second part of the same name would never be found.
fn check_parts(system: &System) -> Result<(), Error> {
    let mut seen = BTreeSet::new();
    for access in system.reads.iter().chain(&system.writes) {
        if !seen.insert(access.name()) {
            let why = format!("a system declares `{}` twice", access.name());
            return Err(Error::Invalid(why));
        }
    }
    Ok(())
}
