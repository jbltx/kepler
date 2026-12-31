//! The wasm side of [`crate::Script`]: what wasmtime and the browser share.

use std::ops::Range;

use kepler_sdk::abi::VERSION;
use wasmparser::{FuncType, ValType};

#[cfg(not(target_arch = "wasm32"))]
use crate::wasm::{Engine, Module, ScriptInstance};
#[cfg(target_arch = "wasm32")]
use crate::web::{Engine, Module, ScriptInstance};
use crate::{
    Error, Saved, Value,
    call::Call,
    imports,
    prepare::{self, Prepared},
};

/// The fuel of one call, which is about the number of instructions. It decides what a script does,
/// so it's the same on every platform.
pub const FUEL: u64 = 10_000_000;

/// Checks and compiles a script. In a browser, the module may not be ready yet.
pub fn compile(engine: &Engine, bytes: &[u8]) -> Result<Module, Error> {
    let prepared = prepare::prepare(bytes).map_err(Error::Invalid)?;
    check(&prepared)?;
    Module::compile(engine, bytes, &prepared)
}

fn another_layout() -> Error {
    Error::Invalid("its memory has another layout".into())
}

/// All that can be wrong before the script runs. An engine would find some of it too, but each in
/// its own words, and JavaScript finds less.
fn check(script: &Prepared) -> Result<(), Error> {
    let version = script
        .exports
        .keys()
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
    for (module, name, ty) in &script.imports {
        if !imports::has(module, name, ty) {
            let why = format!("this engine has no function `{module}.{name}` like the one it uses");
            return Err(Error::Invalid(why));
        }
    }
    let find = |name: &str| {
        let ty = script.exports.get(name);
        ty.ok_or_else(|| Error::NoFunction(name.into()))
    };
    let (none, two) = ([], [ValType::I32; 2]);
    for (name, arguments) in [("kepler_describe", &none[..]), ("kepler_run", &two)] {
        if *find(name)? != FuncType::new(arguments.iter().copied(), []) {
            return Err(Error::NoFunction(name.into()));
        }
    }
    // The stack is in front of the statics, and its pointer is the only global.
    let heap = find("kepler_heap")?;
    let has_stack = matches!(script.globals[..], [(_, ValType::I32)]);
    if *heap != FuncType::new([], [ValType::I32]) || !has_stack || !script.has_memory {
        return Err(another_layout());
    }
    Ok(())
}

pub struct WasmScript {
    instance: ScriptInstance,
    /// The state before every call.
    start: Saved,
    /// Where the statics are.
    statics: Range<usize>,
}

impl WasmScript {
    /// Also returns the script's description of itself. The module must be ready.
    pub fn new(module: &Module) -> Result<(Self, Call), Error> {
        let mut instance = ScriptInstance::script(module, Call::default())?;
        instance.call("kepler_describe", &[], FUEL)?;
        let heap = instance.call("kepler_heap", &[], FUEL)?;
        let described = std::mem::take(instance.host_mut());
        let start = instance.save()?;
        let globals = instance.globals();
        let (Some(Value::I32(heap)), &[Value::I32(stack)]) = (heap, &globals[..]) else {
            return Err(another_layout());
        };
        let index = |at: i32| at.cast_unsigned() as usize;
        let statics = index(stack)..index(heap);
        // This also refuses addresses outside the memory, or in the wrong order.
        if !instance.is_same(&start, statics.clone()) {
            return Err(another_layout());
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
    pub fn run(&mut self, entry: u32, cause: u32, call: Call) -> (Call, Result<(), Error>) {
        *self.instance.host_mut() = call;
        let args = [entry, cause].map(|x| Value::I32(x.cast_signed()));
        let mut result = self.instance.call("kepler_run", &args, FUEL);
        // Native code can't undo it, so a script that needs it must not get that far.
        if result.is_ok() && !self.instance.is_same(&self.start, self.statics.clone()) {
            result = Err(Error::KeepsState);
        }
        let call = std::mem::take(self.instance.host_mut());
        let rewound = self.instance.rewind(&self.start);
        (call, rewound.and(result.map(|_| ())))
    }
}
