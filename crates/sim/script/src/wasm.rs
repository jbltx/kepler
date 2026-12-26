use std::{fmt, ops::Range};

use wasmtime::{Caller, Config, Linker, ResourceLimiter, Store, Trap, Val, ValType};
use xxhash_rust::xxh3::xxh3_64;

use crate::{Error, Host, state};

/// The most memory a script can have, in pages of 64 KiB: 16 MiB. A snapshot copies all of it. Like
/// the fuel, this decides what a script does, so it's the same on every platform.
pub const MAX_PAGES: usize = 256;
const PAGE: usize = 1 << 16;
/// The most entries in a table. They hold the functions that a script calls through pointers.
const MAX_TABLE: usize = 1 << 16;

/// Compiles modules. Every module of a game shares one.
pub struct Engine(wasmtime::Engine);

impl Engine {
    /// # Panics
    /// If wasmtime doesn't support this machine.
    #[must_use]
    pub fn new() -> Self {
        let mut config = Config::new();
        // A runaway script stops at the same instruction everywhere. A timer would not.
        config.consume_fuel(true);
        // Wasm leaves the bits of a NaN open.
        config.cranelift_nan_canonicalization(true);
        config.wasm_relaxed_simd(false);
        Self(wasmtime::Engine::new(&config).expect("wasmtime supports this machine"))
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

/// A compiled script.
#[derive(Clone)]
pub struct Module {
    code: wasmtime::Module,
    /// The hash of the bytes it came from.
    id: u64,
    /// The export names of all globals that can change.
    globals: Vec<String>,
}

impl Module {
    /// The names of what it exports.
    pub(crate) fn exports(&self) -> impl Iterator<Item = &str> {
        self.code.exports().map(|export| export.name())
    }

    /// # Errors
    /// If `bytes` isn't a valid module, has a start function, or keeps state where a snapshot
    /// would miss it.
    pub fn new(engine: &Engine, bytes: &[u8]) -> Result<Self, Error> {
        let id = xxh3_64(bytes);
        let (bytes, globals) = state::expose(bytes).map_err(Error::Invalid)?;
        let code = wasmtime::Module::new(&engine.0, bytes)
            .map_err(|e| Error::Invalid(format!("{e:#}")))?;
        Ok(Self { code, id, globals })
    }
}

/// An argument or a result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    I32(i32),
    I64(i64),
    F32(f32),
    F64(f64),
}

impl From<Value> for Val {
    fn from(value: Value) -> Self {
        match value {
            Value::I32(x) => Self::I32(x),
            Value::I64(x) => Self::I64(x),
            Value::F32(x) => Self::F32(x.to_bits()),
            Value::F64(x) => Self::F64(x.to_bits()),
        }
    }
}

impl Value {
    fn new(value: &Val) -> Option<Self> {
        Some(match *value {
            Val::I32(x) => Self::I32(x),
            Val::I64(x) => Self::I64(x),
            Val::F32(bits) => Self::F32(f32::from_bits(bits)),
            Val::F64(bits) => Self::F64(f64::from_bits(bits)),
            _ => return None,
        })
    }

    fn bits(self) -> u64 {
        match self {
            Self::I32(x) => x.cast_unsigned().into(),
            Self::I64(x) => x.cast_unsigned(),
            Self::F32(x) => x.to_bits().into(),
            Self::F64(x) => x.to_bits(),
        }
    }

    fn is_nan(self) -> bool {
        match self {
            Self::F32(x) => x.is_nan(),
            Self::F64(x) => x.is_nan(),
            Self::I32(_) | Self::I64(_) => false,
        }
    }
}

/// Why the host stopped a script.
#[derive(Debug)]
struct Stop(Error);

impl fmt::Display for Stop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for Stop {}

pub(crate) fn stop(error: Error) -> wasmtime::Error {
    wasmtime::Error::new(Stop(error))
}

/// The state of a script between two calls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    /// The hash of the module's bytes. Only the same module can load this.
    pub module: u64,
    /// This can hold a NaN: here its bits look like any others, so nothing refuses it. They are
    /// still the same on every platform, because each calculation gives the same NaN.
    pub memory: Vec<u8>,
    /// The bits of each global that can change.
    pub globals: Vec<u64>,
}

pub(crate) struct Data<H> {
    /// It is missing only while [`Instance::load`] prepares a new store, where no script runs.
    host: Option<H>,
    limits: Limits,
}

/// wasmtime asks this before it makes or grows a memory or a table.
struct Limits;

impl ResourceLimiter for Limits {
    /// With `false`, `memory.grow` gives the script -1.
    fn memory_growing(
        &mut self,
        _: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        Ok(desired <= MAX_PAGES * PAGE && maximum.is_none_or(|max| desired <= max))
    }

    /// This machine has no memory left. A -1 would let the script go on in another way than on
    /// other machines, so it stops.
    fn memory_grow_failed(&mut self, error: wasmtime::Error) -> wasmtime::Result<()> {
        Err(error)
    }

    /// Only for new tables. The ones of a script can't grow.
    fn table_growing(
        &mut self,
        _: usize,
        desired: usize,
        _: Option<usize>,
    ) -> wasmtime::Result<bool> {
        Ok(desired <= MAX_TABLE)
    }
}

impl<H: 'static> Data<H> {
    fn store(engine: &wasmtime::Engine, host: Option<H>) -> Store<Self> {
        let limits = Limits;
        let mut store = Store::new(engine, Self { host, limits });
        store.limiter(|data| &mut data.limits);
        store
    }

    pub(crate) fn host(&self) -> &H {
        self.host.as_ref().expect("a store in use has its host")
    }

    pub(crate) fn host_mut(&mut self) -> &mut H {
        self.host.as_mut().expect("a store in use has its host")
    }
}

/// A running script with its own memory.
pub struct Instance<H: 'static> {
    module: Module,
    linker: Linker<Data<H>>,
    store: Store<Data<H>>,
    instance: wasmtime::Instance,
    broken: bool,
}

impl<H: Host + 'static> Instance<H> {
    /// # Errors
    /// If the module needs something that [`Host`] doesn't offer, wants more than [`MAX_PAGES`], or
    /// starts with a NaN in a global that can change.
    pub fn new(engine: &Engine, module: &Module, host: H) -> Result<Self, Error> {
        Self::linked(engine, module, host, link)
    }
}

impl<H: 'static> Instance<H> {
    /// Like [`Instance::new`], for a host with other functions.
    pub(crate) fn linked(
        engine: &Engine,
        module: &Module,
        host: H,
        link: fn(&mut Linker<Data<H>>) -> wasmtime::Result<()>,
    ) -> Result<Self, Error> {
        let mut linker = Linker::new(&engine.0);
        link(&mut linker).map_err(|e| Error::Invalid(format!("{e:#}")))?;
        let mut store = Data::store(&engine.0, Some(host));
        let instance = start(&linker, &mut store, module)?;
        Ok(Self {
            module: module.clone(),
            linker,
            store,
            instance,
            broken: false,
        })
    }

    #[must_use]
    pub fn host(&self) -> &H {
        self.store.data().host()
    }

    pub fn host_mut(&mut self) -> &mut H {
        self.store.data_mut().host_mut()
    }

    /// Calls a function of the script. `fuel` is about the number of instructions it may run.
    ///
    /// # Errors
    /// If it fails. The host then keeps what the script changed: the caller restores the world.
    pub fn call(&mut self, name: &str, args: &[Value], fuel: u64) -> Result<Option<Value>, Error> {
        if self.broken {
            return Err(Error::Broken);
        }
        let missing = || Error::NoFunction(name.into());
        let function = self
            .instance
            .get_func(&mut self.store, name)
            .ok_or_else(missing)?;
        let ty = function.ty(&self.store);
        let fits = ty.params().len() == args.len()
            && ty.params().zip(args).all(|(want, arg)| match arg {
                Value::I32(_) => want.is_i32(),
                Value::I64(_) => want.is_i64(),
                Value::F32(_) => want.is_f32(),
                Value::F64(_) => want.is_f64(),
            });
        let is_number = |ty: ValType| ty.is_i32() || ty.is_i64() || ty.is_f32() || ty.is_f64();
        if !fits || ty.results().len() > 1 || !ty.results().all(is_number) {
            return Err(missing());
        }
        if args.iter().any(|arg| arg.is_nan()) {
            return Err(Error::NotANumber);
        }
        let args: Vec<Val> = args.iter().map(|&arg| arg.into()).collect();
        let mut results = vec![Val::I32(0); ty.results().len()];
        self.store.set_fuel(fuel).expect("fuel is on");
        // Until all is well, so that a panic in the host counts as a failure too.
        self.broken = true;
        function
            .call(&mut self.store, &args, &mut results)
            .map_err(|e| explain(&e))?;
        let result = results.first().and_then(Value::new);
        let globals = self.globals();
        if result.into_iter().chain(globals).any(Value::is_nan) {
            return Err(Error::NotANumber);
        }
        self.broken = false;
        Ok(result)
    }

    /// # Errors
    /// If the last call failed.
    pub fn save(&mut self) -> Result<Saved, Error> {
        if self.broken {
            return Err(Error::Broken);
        }
        let memory = memory(&self.instance, &mut self.store);
        let memory = memory.map_or_else(Vec::new, |m| m.data(&self.store).to_vec());
        let globals = self.globals();
        Ok(Saved {
            module: self.module.id,
            memory,
            globals: globals.into_iter().map(Value::bits).collect(),
        })
    }

    /// The value of each global that can change.
    pub(crate) fn globals(&mut self) -> Vec<Value> {
        values(&self.module, &self.instance, &mut self.store)
    }

    /// Whether these bytes of the memory are as they were. `false` if the memory has no such bytes.
    pub(crate) fn is_same(&mut self, saved: &Saved, range: Range<usize>) -> bool {
        let now = memory(&self.instance, &mut self.store).map(|m| m.data(&self.store));
        let now = now.and_then(|bytes| bytes.get(range.clone()));
        now.is_some() && now == saved.memory.get(range)
    }

    /// Does what [`Instance::load`] does, but faster if the memory didn't grow.
    pub(crate) fn rewind(&mut self, saved: &Saved) -> Result<(), Error> {
        let memory = memory(&self.instance, &mut self.store);
        let bytes = memory.map(|m| m.data_mut(&mut self.store));
        match bytes {
            Some(bytes) if bytes.len() == saved.memory.len() => {
                bytes.copy_from_slice(&saved.memory);
            }
            _ => return self.load(saved),
        }
        set_globals(&self.module, &self.instance, &mut self.store, saved)?;
        self.broken = false;
        Ok(())
    }

    /// Goes back to a saved state. This also repairs a script that failed. The host stays as it is.
    ///
    /// # Errors
    /// If the state isn't from this module, has more than [`MAX_PAGES`], or a global in it is a NaN.
    /// Then nothing changes.
    pub fn load(&mut self, saved: &Saved) -> Result<(), Error> {
        if saved.module != self.module.id {
            return Err(wrong());
        }
        if saved.memory.len() > MAX_PAGES * PAGE {
            return Err(Error::Invalid("the snapshot has too much memory".into()));
        }
        // A new instance, because a memory can't shrink. And a new store, because a store keeps
        // all its instances until it goes.
        let mut store = Data::store(self.store.engine(), None);
        let instance = start(&self.linker, &mut store, &self.module)?;
        match memory(&instance, &mut store) {
            Some(memory) => {
                let size = memory.data_size(&store);
                let more = saved.memory.len().checked_sub(size).ok_or_else(wrong)?;
                if more % PAGE != 0 {
                    return Err(wrong());
                }
                memory
                    .grow(&mut store, (more / PAGE) as u64)
                    .map_err(|_| wrong())?;
                memory.data_mut(&mut store).copy_from_slice(&saved.memory);
            }
            None if saved.memory.is_empty() => {}
            None => return Err(wrong()),
        }
        set_globals(&self.module, &instance, &mut store, saved)?;
        store.data_mut().host = self.store.data_mut().host.take();
        self.store = store;
        self.instance = instance;
        self.broken = false;
        Ok(())
    }
}

/// The saved state is from another module or another version of it.
fn wrong() -> Error {
    Error::Invalid("the snapshot is from another script".into())
}

fn set_globals<T>(
    module: &Module,
    instance: &wasmtime::Instance,
    store: &mut Store<T>,
    saved: &Saved,
) -> Result<(), Error> {
    let globals = globals(module, instance, store);
    if globals.len() != saved.globals.len() {
        return Err(wrong());
    }
    for (global, &bits) in globals.iter().zip(&saved.globals) {
        let half = || u32::try_from(bits).map_err(|_| wrong());
        let value = match global.ty(&*store).content() {
            ValType::I32 => Val::I32(half()?.cast_signed()),
            ValType::I64 => Val::I64(bits.cast_signed()),
            ValType::F32 => Val::F32(half()?),
            _ => Val::F64(bits),
        };
        if Value::new(&value).is_some_and(Value::is_nan) {
            return Err(Error::NotANumber);
        }
        global.set(&mut *store, value).map_err(|_| wrong())?;
    }
    Ok(())
}

fn globals<T>(
    module: &Module,
    instance: &wasmtime::Instance,
    store: &mut Store<T>,
) -> Vec<wasmtime::Global> {
    let names = module.globals.iter();
    names
        .map(|name| {
            instance
                .get_global(&mut *store, name)
                .expect("the module exports it")
        })
        .collect()
}

fn values<T>(module: &Module, instance: &wasmtime::Instance, store: &mut Store<T>) -> Vec<Value> {
    let globals = globals(module, instance, store).into_iter();
    globals
        .map(|global| Value::new(&global.get(&mut *store)).expect("others are refused"))
        .collect()
}

fn memory<H>(instance: &wasmtime::Instance, store: &mut Store<H>) -> Option<wasmtime::Memory> {
    instance.get_memory(store, "memory")
}

fn start<H: 'static>(
    linker: &Linker<H>,
    store: &mut Store<H>,
    module: &Module,
) -> Result<wasmtime::Instance, Error> {
    store.set_fuel(1_000_000).expect("fuel is on");
    let instance = linker
        .instantiate(&mut *store, &module.code)
        .map_err(|e| Error::Invalid(format!("{e:#}")))?;
    if values(module, &instance, store)
        .into_iter()
        .any(Value::is_nan)
    {
        return Err(Error::NotANumber);
    }
    Ok(instance)
}

fn link<H: Host + 'static>(linker: &mut Linker<Data<H>>) -> wasmtime::Result<()> {
    fn missing(entity: i32, index: i32) -> wasmtime::Error {
        stop(Error::Crashed(format!(
            "there is no attribute {index} on entity {entity}"
        )))
    }
    // Its bits could differ between platforms, and the script could keep them in its memory.
    fn number(value: f64) -> wasmtime::Result<f64> {
        if value.is_nan() {
            Err(stop(Error::NotANumber))
        } else {
            Ok(value)
        }
    }
    linker.func_wrap("env", "count", |c: Caller<'_, Data<H>>| {
        c.data().host().count()
    })?;
    linker.func_wrap(
        "env",
        "attr",
        |c: Caller<'_, Data<H>>, entity: i32, index: i32| {
            c.data()
                .host()
                .attr(entity, index)
                .ok_or_else(|| missing(entity, index))
                .and_then(number)
        },
    )?;
    linker.func_wrap(
        "env",
        "set_attr",
        |mut c: Caller<'_, Data<H>>, entity: i32, index: i32, value: f64| {
            if value.is_nan() {
                Err(stop(Error::NotANumber))
            } else if c.data_mut().host_mut().set_attr(entity, index, value) {
                Ok(())
            } else {
                Err(missing(entity, index))
            }
        },
    )?;
    linker.func_wrap("env", "roll", |mut c: Caller<'_, Data<H>>| {
        number(c.data_mut().host_mut().roll())
    })?;
    Ok(())
}

fn explain(error: &wasmtime::Error) -> Error {
    if let Some(Stop(error)) = error.downcast_ref::<Stop>() {
        return error.clone();
    }
    match error.downcast_ref::<Trap>() {
        Some(Trap::OutOfFuel) => Error::TooLong,
        Some(trap) => Error::Crashed(trap.to_string()),
        None => Error::Crashed(format!("{error:#}")),
    }
}
