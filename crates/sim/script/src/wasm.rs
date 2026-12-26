use std::fmt;

use wasmtime::{Caller, Config, Linker, Store, Trap, Val, ValType};

use crate::{Host, state};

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
    /// The export names of all globals that can change.
    globals: Vec<String>,
}

impl Module {
    /// # Errors
    /// If `bytes` isn't a valid module, has a start function, or keeps state where a snapshot
    /// would miss it.
    pub fn new(engine: &Engine, bytes: &[u8]) -> Result<Self, Error> {
        let (bytes, globals) = state::expose(bytes).map_err(Error::Invalid)?;
        let code = wasmtime::Module::new(&engine.0, bytes)
            .map_err(|e| Error::Invalid(format!("{e:#}")))?;
        Ok(Self { code, globals })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The module can't be loaded.
    Invalid(String),
    /// The script has no function with this name and these arguments.
    NoFunction(String),
    /// The script used up its fuel.
    TooLong,
    /// The script crashed, or asked the host for something that isn't there.
    Crashed(String),
    /// The script wrote or returned a NaN.
    NotANumber,
    /// The last call failed, so the script's memory can be half changed. Load a snapshot first.
    Broken,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(why) => write!(f, "the script can't be loaded: {why}"),
            Self::NoFunction(name) => write!(f, "the script has no function `{name}` like this"),
            Self::TooLong => f.write_str("the script ran too long"),
            Self::Crashed(why) => write!(f, "the script crashed: {why}"),
            Self::NotANumber => f.write_str("the script gave a NaN"),
            Self::Broken => f.write_str("the script failed before and needs a snapshot"),
        }
    }
}

impl std::error::Error for Error {}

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

fn stop(error: Error) -> wasmtime::Error {
    wasmtime::Error::new(Stop(error))
}

/// The state of a script between two calls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub memory: Vec<u8>,
    /// The bits of each global that can change.
    pub globals: Vec<u64>,
}

/// The host. It is missing only while [`Instance::load`] prepares a new store, where no script runs.
struct Data<H>(Option<H>);

impl<H> Data<H> {
    fn host(&self) -> &H {
        self.0.as_ref().expect("a store in use has its host")
    }

    fn host_mut(&mut self) -> &mut H {
        self.0.as_mut().expect("a store in use has its host")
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
    /// If the module needs something that [`Host`] doesn't offer.
    pub fn new(engine: &Engine, module: &Module, host: H) -> Result<Self, Error> {
        let mut linker = Linker::new(&engine.0);
        link(&mut linker).map_err(|e| Error::Invalid(format!("{e:#}")))?;
        let mut store = Store::new(&engine.0, Data(Some(host)));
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
        if !fits || ty.results().len() > 1 {
            return Err(missing());
        }
        let args: Vec<Val> = args.iter().map(|&arg| arg.into()).collect();
        let mut results = vec![Val::I32(0); ty.results().len()];
        self.store.set_fuel(fuel).expect("fuel is on");
        if let Err(error) = function.call(&mut self.store, &args, &mut results) {
            self.broken = true;
            return Err(explain(&error));
        }
        let result = results.first().and_then(Value::new);
        if result.is_some_and(Value::is_nan) {
            self.broken = true;
            return Err(Error::NotANumber);
        }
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
        let globals = globals(&self.module, &self.instance, &mut self.store);
        let globals = globals
            .iter()
            .map(|global| match global.get(&mut self.store) {
                Val::I32(x) => x.cast_unsigned().into(),
                Val::I64(x) => x.cast_unsigned(),
                Val::F32(bits) => bits.into(),
                Val::F64(bits) => bits,
                _ => unreachable!("a module with such a global is refused"),
            })
            .collect();
        Ok(Saved { memory, globals })
    }

    /// Goes back to a saved state. This also repairs a script that failed. The host stays as it is.
    ///
    /// # Errors
    /// If the state isn't from this module. Then nothing changes.
    pub fn load(&mut self, saved: &Saved) -> Result<(), Error> {
        // A new instance, because a memory can't shrink. And a new store, because a store keeps
        // all its instances until it goes.
        let mut store = Store::new(self.store.engine(), Data(None));
        let instance = start(&self.linker, &mut store, &self.module)?;
        let wrong = || Error::Invalid("the snapshot is from another script".into());
        match memory(&instance, &mut store) {
            Some(memory) => {
                let size = memory.data_size(&store);
                let page = 1 << 16;
                let more = saved.memory.len().checked_sub(size).ok_or_else(wrong)?;
                if more % page != 0 {
                    return Err(wrong());
                }
                memory
                    .grow(&mut store, (more / page) as u64)
                    .map_err(|_| wrong())?;
                memory.data_mut(&mut store).copy_from_slice(&saved.memory);
            }
            None if saved.memory.is_empty() => {}
            None => return Err(wrong()),
        }
        let globals = globals(&self.module, &instance, &mut store);
        if globals.len() != saved.globals.len() {
            return Err(wrong());
        }
        for (global, &bits) in globals.iter().zip(&saved.globals) {
            let half = || u32::try_from(bits).map_err(|_| wrong());
            let value = match global.ty(&store).content() {
                ValType::I32 => Val::I32(half()?.cast_signed()),
                ValType::I64 => Val::I64(bits.cast_signed()),
                ValType::F32 => Val::F32(half()?),
                _ => Val::F64(bits),
            };
            global.set(&mut store, value).map_err(|_| wrong())?;
        }
        store.data_mut().0 = self.store.data_mut().0.take();
        self.store = store;
        self.instance = instance;
        self.broken = false;
        Ok(())
    }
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

fn memory<H>(instance: &wasmtime::Instance, store: &mut Store<H>) -> Option<wasmtime::Memory> {
    instance.get_memory(store, "memory")
}

fn start<H: 'static>(
    linker: &Linker<H>,
    store: &mut Store<H>,
    module: &Module,
) -> Result<wasmtime::Instance, Error> {
    store.set_fuel(1_000_000).expect("fuel is on");
    linker
        .instantiate(store, &module.code)
        .map_err(|e| Error::Invalid(format!("{e:#}")))
}

fn link<H: Host + 'static>(linker: &mut Linker<Data<H>>) -> wasmtime::Result<()> {
    fn missing(entity: i32, index: i32) -> wasmtime::Error {
        stop(Error::Crashed(format!(
            "there is no attribute {index} on entity {entity}"
        )))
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
        c.data_mut().host_mut().roll()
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
