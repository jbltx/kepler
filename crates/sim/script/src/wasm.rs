use std::{fmt, ops::Range};

use wasmtime::{Caller, Global, Linker, Store, Trap, Val, ValType};
use xxhash_rust::xxh3::xxh3_64;

use crate::{
    Error, Host, MAX_PAGES, Saved, Value,
    call::Call,
    count::MAX_DEPTH,
    error::{self, machine, trapped},
    imports::{self, Guest},
    prepare::{self, Prepared},
};

const PAGE: usize = 1 << 16;

/// Compiles modules. Every module of a game shares one.
pub struct Engine(wasmtime::Engine);

impl Engine {
    /// # Panics
    /// If wasmtime doesn't support this machine.
    #[must_use]
    pub fn new() -> Self {
        // Nothing here may decide what a script does. What does is in the wasm, for browsers too.
        let engine = wasmtime::Engine::new(&wasmtime::Config::new());
        Self(engine.expect("wasmtime supports this machine"))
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
    /// # Errors
    /// If `bytes` isn't a valid module, has a start function, or keeps state where a snapshot
    /// would miss it.
    pub fn new(engine: &Engine, bytes: &[u8]) -> Result<Self, Error> {
        let prepared = prepare::prepare(bytes).map_err(Error::Invalid)?;
        Self::compile(engine, bytes, &prepared)
    }

    /// `prepared` is what [`prepare::prepare`] made of `bytes`.
    pub(crate) fn compile(
        engine: &Engine,
        bytes: &[u8],
        prepared: &Prepared,
    ) -> Result<Self, Error> {
        let code = wasmtime::Module::new(&engine.0, &prepared.bytes)
            .map_err(|e| Error::Invalid(format!("{e:#}")))?;
        let globals = prepared.globals.iter().map(|(name, _)| name.clone());
        Ok(Self {
            code,
            id: xxh3_64(bytes),
            globals: globals.collect(),
        })
    }

    /// In a browser, this takes a while.
    pub(crate) fn ready(&self) -> Option<Result<(), Error>> {
        Some(Ok(()))
    }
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

pub(crate) struct Data<H> {
    /// It is missing only while [`Instance::load`] prepares a new store, where no script runs.
    host: Option<H>,
}

impl<H: 'static> Data<H> {
    fn store(engine: &wasmtime::Engine, host: Option<H>) -> Store<Self> {
        Store::new(engine, Self { host })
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
    limits: Limits,
    broken: bool,
}

/// The globals that the engine added.
struct Limits {
    fuel: Global,
    depth: Global,
    no_memory: Global,
}

impl Limits {
    fn new<T>(instance: &wasmtime::Instance, store: &mut Store<T>) -> Self {
        let mut find = |name| {
            let global = instance.get_global(&mut *store, name);
            global.expect("the engine added it")
        };
        Self {
            fuel: find(prepare::FUEL),
            depth: find(prepare::DEPTH),
            no_memory: find(prepare::NO_MEMORY),
        }
    }

    fn set<T>(&self, store: &mut Store<T>, fuel: i32) {
        for (global, value) in [
            (self.fuel, fuel),
            (self.depth, MAX_DEPTH),
            (self.no_memory, 0),
        ] {
            let result = global.set(&mut *store, Val::I32(value));
            result.expect("it has this type and can change");
        }
    }

    fn explain<T>(&self, store: &mut Store<T>, error: &wasmtime::Error) -> Error {
        if let Some(Stop(error)) = error.downcast_ref::<Stop>() {
            return error.clone();
        }
        match error.downcast_ref::<Trap>() {
            None => machine(&error.root_cause().to_string()),
            // The script's own limit is far below this one.
            Some(Trap::StackOverflow) => machine("its stack is full"),
            Some(_) => {
                let mut read = |global: Global| global.get(&mut *store).unwrap_i32();
                trapped(read(self.fuel), read(self.depth), read(self.no_memory))
            }
        }
    }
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
            limits: Limits::new(&instance, &mut store),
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

    /// Calls a function of the script. `fuel` is about the number of instructions it may run, and
    /// at most 2^31 - 1 count.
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
        let fuel = i32::try_from(fuel).unwrap_or(i32::MAX);
        self.limits.set(&mut self.store, fuel);
        // Until all is well, so that a panic in the host counts as a failure too.
        self.broken = true;
        function
            .call(&mut self.store, &args, &mut results)
            .map_err(|e| self.limits.explain(&mut self.store, &e))?;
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
        self.limits = Limits::new(&instance, &mut store);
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
    let ready = linker.instantiate_pre(&module.code);
    let ready = ready.map_err(|e| Error::Invalid(format!("{e:#}")))?;
    let instance = ready
        .instantiate(&mut *store)
        .map_err(|e| match e.downcast_ref::<Trap>() {
            Some(_) => Error::Invalid(error::NO_ROOM.into()),
            None => machine(&format!("{e:#}")),
        })?;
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

/// Runs a script of the SDK.
pub(crate) type ScriptInstance = Instance<Call>;

impl ScriptInstance {
    pub(crate) fn script(module: &Module, call: Call) -> Result<Self, Error> {
        Self::linked(
            &Engine(module.code.engine().clone()),
            module,
            call,
            link_script,
        )
    }
}

impl Guest for Caller<'_, Data<Call>> {
    fn call(&mut self) -> &mut Call {
        self.data_mut().host_mut()
    }

    fn read(&mut self, at: u32, length: u32) -> Option<Vec<u8>> {
        let memory = self.get_export("memory")?.into_memory()?;
        let end = (at as usize).checked_add(length as usize)?;
        memory.data(self).get(at as usize..end).map(<[u8]>::to_vec)
    }

    fn write(&mut self, at: u32, bytes: &[u8]) -> bool {
        let memory = self.get_export("memory").and_then(|e| e.into_memory());
        // It only fails if they don't fit, and writes nothing then.
        memory.is_some_and(|memory| memory.write(self, at as usize, bytes).is_ok())
    }
}

fn link_script(linker: &mut Linker<Data<Call>>) -> wasmtime::Result<()> {
    macro_rules! link {
        ($($name:ident($($argument:ident: $type:ty),*) -> $result:ty;)*) => {
            $(linker.func_wrap(
                imports::MODULE,
                stringify!($name),
                |mut caller: Caller<'_, Data<Call>>, $($argument: $type),*| {
                    imports::$name(&mut caller, $($argument),*).map_err(stop)
                },
            )?;)*
        };
    }
    imports::functions!(link);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasm_encoder::{ExportKind, ExportSection, MemorySection, MemoryType};

    /// A module with nothing but one page of memory.
    fn memory_only(engine: &Engine) -> Module {
        let mut memories = MemorySection::new();
        memories.memory(MemoryType {
            minimum: 1,
            maximum: None,
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        let mut exports = ExportSection::new();
        exports.export("memory", ExportKind::Memory, 0);
        let mut bytes = wasm_encoder::Module::new();
        bytes.section(&memories).section(&exports);
        Module::new(engine, &bytes.finish()).unwrap()
    }

    /// Each call of a script ends with a rewind. A new instance there would cost more than most
    /// calls.
    #[test]
    fn a_rewind_keeps_a_memory_that_did_not_grow() {
        let engine = Engine::new();
        let module = memory_only(&engine);
        let mut script = Instance::linked(&engine, &module, (), |_| Ok(())).unwrap();
        let saved = script.save().unwrap();
        let place = |script: &mut Instance<()>| {
            let memory = memory(&script.instance, &mut script.store).unwrap();
            memory.data_ptr(&script.store)
        };
        let before = place(&mut script);
        let memory = memory(&script.instance, &mut script.store).unwrap();
        memory.data_mut(&mut script.store)[7] = 1;

        script.rewind(&saved).unwrap();
        assert_eq!(place(&mut script), before);
        assert!(script.is_same(&saved, 0..PAGE));
    }

    /// wasmtime may print the error that stopped a script, so it reads like the engine's own.
    #[test]
    fn a_stop_says_why() {
        let error = Error::NoParameter("delay".into());
        assert_eq!(stop(error.clone()).to_string(), error.to_string());
    }
}
