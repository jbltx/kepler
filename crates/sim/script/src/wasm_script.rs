//! The wasm side of [`crate::Script`].

use std::ops::Range;

use kepler_sdk::abi::{Action, Declare, Operation, Reason, VERSION};
use wasmtime::{Caller, Linker};

use crate::{
    Engine, Error, Instance, Module, Saved, Value,
    call::{Call, Effect, failure},
    wasm::{Data, stop},
};

/// The fuel of one call, which is about the number of instructions. It decides what a script does,
/// so it's the same on every platform.
pub const FUEL: u64 = 10_000_000;

pub struct WasmScript {
    instance: Instance<Call>,
    /// The state before every call.
    start: Saved,
    /// Where the statics are.
    statics: Range<usize>,
}

impl WasmScript {
    /// Also returns the script's description of itself.
    pub fn new(engine: &Engine, bytes: &[u8]) -> Result<(Self, Call), Error> {
        let module = Module::new(engine, bytes)?;
        let version = module
            .exports()
            .find_map(|name| name.strip_prefix("kepler_abi_")?.parse().ok());
        match version {
            Some(VERSION) => {}
            Some(script) => {
                let engine = VERSION;
                return Err(Error::WrongVersion { script, engine });
            }
            None => {
                let why = "it has no version: it needs the macro `script!` of the SDK";
                return Err(Error::Invalid(why.into()));
            }
        }
        let mut instance = Instance::linked(engine, &module, Call::default(), link)?;
        instance.call("kepler_describe", &[], FUEL)?;
        let heap = instance.call("kepler_heap", &[], FUEL)?;
        let described = std::mem::take(instance.host_mut());
        let start = instance.save()?;
        // The stack is in front of the statics, and its pointer is the only global.
        let globals = instance.globals();
        let (Some(Value::I32(heap)), &[Value::I32(stack)]) = (heap, &globals[..]) else {
            return Err(Error::Invalid("its memory has another layout".into()));
        };
        let index = |at: i32| at.cast_unsigned() as usize;
        let statics = index(stack)..index(heap);
        // This also refuses addresses outside the memory, or in the wrong order.
        if !instance.is_same(&start, statics.clone()) {
            return Err(Error::Invalid("its memory has another layout".into()));
        }
        let script = Self {
            instance,
            start,
            statics,
        };
        Ok((script, described))
    }

    /// Every call starts from the same memory, whatever ran before. So nothing that a script leaves
    /// there reaches the next call, and a call also uses the same fuel after a rollback.
    pub fn run(&mut self, entry: u32, cause: u32, call: Call) -> Result<Call, Error> {
        *self.instance.host_mut() = call;
        let args = [entry, cause].map(|x| Value::I32(x.cast_signed()));
        let mut result = self.instance.call("kepler_run", &args, FUEL);
        // Native code can't undo it, so a script that needs it must not get that far.
        if result.is_ok() && !self.instance.is_same(&self.start, self.statics.clone()) {
            result = Err(Error::KeepsState);
        }
        let call = std::mem::take(self.instance.host_mut());
        self.instance.rewind(&self.start)?;
        result.map(|_| call)
    }
}

type Context<'a> = Caller<'a, Data<Call>>;

fn crashed(why: &str) -> wasmtime::Error {
    stop(Error::Crashed(why.into()))
}

fn memory<'a>(caller: &'a mut Context) -> wasmtime::Result<(&'a mut [u8], &'a mut Call)> {
    let memory = caller.get_export("memory").and_then(|e| e.into_memory());
    let memory = memory.ok_or_else(|| crashed("it has no memory"))?;
    let (bytes, data) = memory.data_and_store_mut(caller);
    Ok((bytes, data.host_mut()))
}

fn part(at: u32, length: usize) -> Range<usize> {
    let at = at as usize;
    at..at.saturating_add(length)
}

/// Everything that a script hands over comes through here.
fn bytes(caller: &mut Context, at: u32, length: u32) -> wasmtime::Result<Vec<u8>> {
    let (memory, call) = memory(caller)?;
    let length = length as usize;
    call.budget.pay(length).map_err(stop)?;
    let bytes = memory.get(part(at, length));
    let bytes = bytes.ok_or_else(|| crashed("it points outside its memory"))?;
    Ok(bytes.to_vec())
}

fn text(caller: &mut Context, at: u32, length: u32) -> wasmtime::Result<String> {
    let bytes = bytes(caller, at, length)?;
    String::from_utf8(bytes).map_err(|_| crashed("it gave a text that isn't UTF-8"))
}

fn known<T>(value: Option<T>) -> wasmtime::Result<T> {
    value.ok_or_else(|| crashed("it gave a number without a meaning"))
}

/// The functions of `kepler_sdk::abi::Host`.
fn link(linker: &mut Linker<Data<Call>>) -> wasmtime::Result<()> {
    const M: &str = "kepler";
    linker.func_wrap(
        M,
        "declare",
        |mut c: Context, what: u32, at: u32, n: u32| {
            let name = text(&mut c, at, n)?;
            let what = known(Declare::from_number(what))?;
            c.data_mut().host_mut().declared.push((what, name));
            wasmtime::Result::Ok(())
        },
    )?;
    linker.func_wrap(M, "value", |c: Context, index: u32| {
        c.data().host().value(index).map_err(stop)
    })?;
    linker.func_wrap(M, "has_tag", |c: Context, index: u32| {
        c.data().host().has_tag(index).map(u32::from).map_err(stop)
    })?;
    linker.func_wrap(M, "number", |mut c: Context, at: u32, n: u32| {
        let name = text(&mut c, at, n)?;
        c.data().host().number(&name).map_err(stop)
    })?;
    linker.func_wrap(M, "text", |mut c: Context, at: u32, n: u32| {
        let name = text(&mut c, at, n)?;
        let call = c.data_mut().host_mut();
        call.buffer = call.text(&name).map_err(stop)?.into();
        length(&call.buffer)
    })?;
    linker.func_wrap(M, "state", |mut c: Context| {
        let call = c.data_mut().host_mut();
        call.buffer = call.state().map_err(stop)?;
        length(&call.buffer)
    })?;
    linker.func_wrap(M, "take", |mut c: Context, to: u32| {
        let (memory, call) = memory(&mut c)?;
        let bytes = std::mem::take(&mut call.buffer);
        let space = memory.get_mut(part(to, bytes.len()));
        let space = space.ok_or_else(|| crashed("it points outside its memory"))?;
        space.copy_from_slice(&bytes);
        wasmtime::Result::Ok(())
    })?;
    linker.func_wrap(M, "random", |mut c: Context| {
        c.data_mut().host_mut().random().map_err(stop)
    })?;
    linker.func_wrap(M, "random_int", |mut c: Context, min: i64, max: i64| {
        let call = c.data_mut().host_mut();
        call.random_int(min, max).map_err(stop)
    })?;
    linker.func_wrap(
        M,
        "change",
        |mut c: Context, operation: u32, at: u32, n: u32, magnitude: f64| {
            let attribute = text(&mut c, at, n)?;
            let operation = known(Operation::from_number(operation))?;
            let call = c.data_mut().host_mut();
            call.change(operation, attribute, magnitude).map_err(stop)
        },
    )?;
    linker.func_wrap(M, "mark", |mut c: Context, at: u32, n: u32| {
        let tag = text(&mut c, at, n)?;
        c.data_mut().host_mut().marks.push(tag);
        wasmtime::Result::Ok(())
    })?;
    linker.func_wrap(M, "act", |mut c: Context, action: u32, at: u32, n: u32| {
        let name = text(&mut c, at, n)?;
        let action = known(Action::from_number(action))?;
        let call = c.data_mut().host_mut();
        call.effects.push(Effect { action, name });
        wasmtime::Result::Ok(())
    })?;
    linker.func_wrap(M, "wake_after", |mut c: Context, seconds: f64| {
        c.data_mut().host_mut().wake_after(seconds).map_err(stop)
    })?;
    linker.func_wrap(M, "save", |mut c: Context, at: u32, n: u32| {
        let state = bytes(&mut c, at, n)?;
        c.data_mut().host_mut().saved = Some(state);
        wasmtime::Result::Ok(())
    })?;
    linker.func_wrap(M, "fail", |mut c: Context, reason: u32, at: u32, n: u32| {
        let text = text(&mut c, at, n)?;
        let reason = known(Reason::from_number(reason))?;
        wasmtime::Result::<()>::Err(stop(failure(reason, text)))
    })?;
    Ok(())
}

fn length(bytes: &[u8]) -> wasmtime::Result<u32> {
    u32::try_from(bytes.len()).map_err(|_| crashed("the engine gave it too much"))
}
