//! Runs scripts with the browser's own WebAssembly engine, if this engine is wasm itself.
//!
//! `web.mjs` does what only JavaScript can: compile, start and call another module, and reach its
//! memory. It decides nothing. It's written by hand, because a script calls the engine often: this
//! way each call is one small function, and a game needs no other tool to build. `wasm-bindgen`
//! would bring its own runtime for the few functions below.

use std::{ops::Range, rc::Rc};

use xxhash_rust::xxh3::xxh3_64;

use crate::{
    Error, Saved, Value,
    call::Call,
    count::MAX_DEPTH,
    error::{NO_ROOM, machine, trapped},
    imports::{self, Guest},
    prepare::Prepared,
};

const PAGE: usize = 1 << 16;

/// Modules and instances are numbers here. `web.mjs` keeps what they mean.
mod js {
    #[link(wasm_import_module = "kepler_script")]
    unsafe extern "C" {
        /// Starts to compile a copy of these bytes and returns the module.
        pub fn compile(bytes: *const u8, length: usize) -> u32;
        /// 0 while it compiles, 1 if it's ready and 2 if it failed.
        pub safe fn compiled(module: u32) -> u32;
        pub safe fn drop_module(module: u32);

        /// Returns the instance, 0 if a part of its data doesn't fit in it, and -1 if the machine
        /// can't start it.
        pub safe fn start(module: u32) -> i32;
        pub safe fn drop_instance(instance: u32);
        /// Returns one of the numbers in `end`. `context` comes back in each call of the script.
        pub fn call(
            instance: u32,
            function: u32,
            entry: u32,
            cause: u32,
            fuel: i32,
            depth: i32,
            context: *mut std::ffi::c_void,
        ) -> u32;
        /// What the last call returned.
        pub safe fn result(instance: u32) -> i32;
        /// One of the numbers in `global`.
        pub safe fn global(instance: u32, global: u32) -> i32;
        pub safe fn set_global(instance: u32, global: u32, value: i32);

        /// In bytes.
        pub safe fn size(instance: u32) -> usize;
        /// These return 0 if they can't, and change nothing then.
        pub safe fn grow(instance: u32, pages: usize) -> u32;
        pub fn read(instance: u32, from: usize, length: usize, to: *mut u8) -> u32;
        pub fn write(instance: u32, to: usize, length: usize, from: *const u8) -> u32;
    }
}

mod end {
    pub const DONE: u32 = 0;
    pub const TRAPPED: u32 = 1;
    pub const STOPPED: u32 = 2;
}

mod global {
    pub const FUEL: u32 = 0;
    pub const DEPTH: u32 = 1;
    pub const NO_MEMORY: u32 = 2;
    /// The only one of the script's own that can change.
    pub const STACK: u32 = 3;
}

/// The functions of a script that the engine calls, in the order that `web.mjs` has.
const FUNCTIONS: [&str; 3] = ["kepler_describe", "kepler_heap", "kepler_run"];

/// Compiles modules.
pub struct Engine(());

impl Engine {
    #[must_use]
    pub fn new() -> Self {
        Self(())
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

struct Compiled(u32);

impl Drop for Compiled {
    fn drop(&mut self) {
        js::drop_module(self.0);
    }
}

/// A script that the browser compiles or has compiled.
#[derive(Clone)]
pub struct Module {
    code: Rc<Compiled>,
    /// The hash of the bytes it came from.
    id: u64,
}

impl Module {
    /// wasmtime compiles at once and can fail here. This can't.
    pub fn compile(_: &Engine, bytes: &[u8], prepared: &Prepared) -> Result<Self, Error> {
        let code = &prepared.bytes;
        // SAFETY: JavaScript copies the bytes before this returns.
        let code = unsafe { js::compile(code.as_ptr(), code.len()) };
        Ok(Self {
            code: Rc::new(Compiled(code)),
            id: xxh3_64(bytes),
        })
    }

    pub fn ready(&self) -> Option<Result<(), Error>> {
        match js::compiled(self.code.0) {
            0 => None,
            1 => Some(Ok(())),
            // The module was checked before, so this isn't the script's fault.
            _ => Some(Err(machine(
                "the browser can't compile it, see its console",
            ))),
        }
    }
}

struct Started(u32);

impl Started {
    fn new(module: &Module) -> Result<Self, Error> {
        match js::start(module.code.0) {
            0 => Err(Error::Invalid(NO_ROOM.into())),
            instance => match u32::try_from(instance) {
                Ok(instance) => Ok(Self(instance)),
                Err(_) => Err(machine("the browser can't start it, see its console")),
            },
        }
    }

    fn read(&self, from: usize, length: usize) -> Option<Vec<u8>> {
        // The length comes from the script. So don't make room before it's clear that it fits.
        let end = from.checked_add(length)?;
        if end > js::size(self.0) {
            return None;
        }
        let mut bytes = vec![0; length];
        // SAFETY: JavaScript writes `length` bytes, or none.
        let done = unsafe { js::read(self.0, from, length, bytes.as_mut_ptr()) };
        (done != 0).then_some(bytes)
    }

    fn write(&self, to: usize, bytes: &[u8]) -> bool {
        // SAFETY: JavaScript only reads the bytes, before this returns.
        unsafe { js::write(self.0, to, bytes.len(), bytes.as_ptr()) != 0 }
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        js::drop_instance(self.0);
    }
}

/// What the functions below need while a script runs.
pub struct Context {
    instance: Started,
    call: Call,
    /// Why the engine stopped the script.
    error: Option<Error>,
}

impl Guest for Context {
    fn call(&mut self) -> &mut Call {
        &mut self.call
    }

    fn read(&mut self, at: u32, length: u32) -> Option<Vec<u8>> {
        self.instance.read(at as usize, length as usize)
    }

    fn write(&mut self, at: u32, bytes: &[u8]) -> bool {
        self.instance.write(at as usize, bytes)
    }
}

/// A running script with its own memory.
pub struct ScriptInstance {
    module: Module,
    context: Context,
    broken: bool,
}

impl ScriptInstance {
    pub fn script(module: &Module, call: Call) -> Result<Self, Error> {
        Ok(Self {
            module: module.clone(),
            context: Context {
                instance: Started::new(module)?,
                call,
                error: None,
            },
            broken: false,
        })
    }

    fn id(&self) -> u32 {
        self.context.instance.0
    }

    pub fn host_mut(&mut self) -> &mut Call {
        &mut self.context.call
    }

    /// The types of these functions were checked before.
    pub fn call(&mut self, name: &str, args: &[Value], fuel: u64) -> Result<Option<Value>, Error> {
        if self.broken {
            return Err(Error::Broken);
        }
        let function = (0..).zip(FUNCTIONS).find(|(_, known)| *known == name);
        let missing = || Error::NoFunction(name.into());
        let (function, _) = function.ok_or_else(missing)?;
        let argument = |at: usize| match args.get(at) {
            Some(Value::I32(value)) => value.cast_unsigned(),
            _ => 0,
        };
        let (entry, cause) = (argument(0), argument(1));
        let fuel = i32::try_from(fuel).unwrap_or(i32::MAX);
        let id = self.id();
        self.broken = true;
        self.context.error = None;
        // SAFETY: the script's calls use the context through this pointer until this returns, and
        // nothing else does.
        let end = unsafe {
            js::call(
                id,
                function,
                entry,
                cause,
                fuel,
                MAX_DEPTH,
                (&raw mut self.context).cast(),
            )
        };
        let global = |global| js::global(id, global);
        match end {
            end::DONE => {}
            end::TRAPPED => {
                return Err(trapped(
                    global(global::FUEL),
                    global(global::DEPTH),
                    global(global::NO_MEMORY),
                ));
            }
            end::STOPPED => {
                let error = self.context.error.take();
                return Err(error.expect("the engine stopped it for a reason"));
            }
            _ => return Err(machine("the browser stopped it, see its console")),
        }
        self.broken = false;
        Ok(Some(Value::I32(js::result(id))))
    }

    /// The value of each global that can change.
    pub fn globals(&mut self) -> Vec<Value> {
        vec![Value::I32(js::global(self.id(), global::STACK))]
    }

    pub fn save(&mut self) -> Result<Saved, Error> {
        if self.broken {
            return Err(Error::Broken);
        }
        let instance = &self.context.instance;
        let memory = instance.read(0, js::size(instance.0));
        let stack = js::global(instance.0, global::STACK);
        Ok(Saved {
            module: self.module.id,
            memory: memory.ok_or_else(|| machine("the browser can't read its memory"))?,
            globals: vec![stack.cast_unsigned().into()],
        })
    }

    /// Whether these bytes of the memory are as they were. `false` if the memory has no such bytes.
    pub fn is_same(&mut self, saved: &Saved, range: Range<usize>) -> bool {
        let Some(before) = saved.memory.get(range.clone()) else {
            return false;
        };
        let now = self.context.instance.read(range.start, range.len());
        now.is_some_and(|now| now == before)
    }

    /// Goes back to a state that [`ScriptInstance::save`] gave.
    pub fn rewind(&mut self, saved: &Saved) -> Result<(), Error> {
        let size = js::size(self.id());
        if size != saved.memory.len() {
            // A memory can't shrink.
            let instance = Started::new(&self.module)?;
            let more = saved.memory.len() - js::size(instance.0);
            if js::grow(instance.0, more / PAGE) == 0 {
                return Err(machine("it has no memory left"));
            }
            self.context.instance = instance;
        }
        if !self.context.instance.write(0, &saved.memory) {
            return Err(machine("the browser can't write its memory"));
        }
        // It has 32 bits, as `save` wrote it.
        let stack = saved.globals.first().map_or(0, |&bits| bits as u32);
        js::set_global(self.id(), global::STACK, stack.cast_signed());
        self.broken = false;
        Ok(())
    }
}

/// Whether the engine stopped the script in the last call. JavaScript asks after each one, because
/// only JavaScript can leave the script.
///
/// # Safety
/// `context` is the one of the script that runs.
#[unsafe(no_mangle)]
unsafe extern "C" fn kepler_script_stopped(context: *const Context) -> u32 {
    // SAFETY: as the caller promises, it points to a context that nobody else uses now.
    let context = unsafe { &*context };
    context.error.is_some().into()
}

/// Each function of `kepler_sdk::abi::Host` as an export with this prefix. `web.mjs` finds them by
/// it and gives them to the script.
macro_rules! export {
    ($($name:ident($($argument:ident: $type:ty),*) -> $result:ty;)*) => {
        $(
            /// # Safety
            /// `context` is the one of the script that runs.
            #[unsafe(export_name = concat!("kepler_script_host_", stringify!($name)))]
            unsafe extern "C" fn $name(context: *mut Context, $($argument: $type),*) -> $result {
                // SAFETY: as the caller promises, it points to a context that nobody else uses now.
                let context = unsafe { &mut *context };
                imports::$name(context, $($argument),*).unwrap_or_else(|error| {
                    context.error = Some(error);
                    <$result>::default()
                })
            }
        )*
    };
}
imports::functions!(export);
