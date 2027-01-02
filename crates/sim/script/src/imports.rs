//! The functions of `kepler_sdk::abi::Host` for a script that runs as wasm. wasmtime and the browser
//! only differ in how they reach the script's memory, which a [`Guest`] hides.

use kepler_sdk::abi::{Action, Ask, Declare, Gameplay, Operation, Reason};
use wasmparser::{FuncType, ValType};

use crate::{
    Error,
    call::{Call, Effect, failure},
    system::{numbers, tick},
};

/// The module that a script imports them from.
pub const MODULE: &str = "kepler";

/// Hands the list of all functions to another macro. That one makes the imports of wasmtime, the
/// exports that JavaScript passes on, or the types that a script may ask for.
macro_rules! functions {
    ($to:ident) => {
        $to! {
            declare(what: u32, at: u32, length: u32) -> ();
            value(index: u32) -> f64;
            has_tag(index: u32) -> u32;
            number(at: u32, length: u32) -> f64;
            text(at: u32, length: u32) -> u32;
            state() -> u32;
            take(to: u32) -> ();
            random() -> f64;
            random_int(min: i64, max: i64) -> i32;
            change(operation: u32, at: u32, length: u32, magnitude: f64) -> ();
            mark(at: u32, length: u32) -> ();
            act(action: u32, at: u32, length: u32) -> ();
            wake_after(seconds: f64) -> ();
            save(at: u32, length: u32) -> ();
            entities(part: u32) -> u32;
            contains(part: u32, entity: u64) -> u32;
            get(part: u32, entity: u64) -> u32;
            put(part: u32, entity: u64, at: u32, length: u32) -> ();
            remove(part: u32, entity: u64) -> ();
            spawn() -> u64;
            despawn(entity: u64) -> u32;
            players() -> u32;
            action(player: u32, at: u32, length: u32) -> f64;
            // For each entity, by its number, the lowest first: 8 bytes of it and 4 of its player.
            controlled() -> u32;
            ask(what: u32, entity: u64, other: u64, at: u32, length: u32) -> u32;
            gameplay(what: u32, entity: u64, at: u32, length: u32) -> u32;
            fail(reason: u32, at: u32, length: u32) -> ();
        }
    };
}
pub(crate) use functions;

/// A script that is calling the engine.
pub trait Guest {
    fn call(&mut self) -> &mut Call;
    /// `None` if a part of it isn't in the script's memory.
    fn read(&mut self, at: u32, length: u32) -> Option<Vec<u8>>;
    /// Returns whether all of it fits in the script's memory. Otherwise it writes nothing.
    fn write(&mut self, at: u32, bytes: &[u8]) -> bool;
}

fn crashed(why: &str) -> Error {
    Error::Crashed(why.into())
}

/// Everything that a script hands over comes through here.
fn bytes(guest: &mut impl Guest, at: u32, length: u32) -> Result<Vec<u8>, Error> {
    guest.call().budget.pay(length as usize)?;
    let bytes = guest.read(at, length);
    bytes.ok_or_else(|| crashed("it points outside its memory"))
}

fn string(guest: &mut impl Guest, at: u32, length: u32) -> Result<String, Error> {
    let bytes = bytes(guest, at, length)?;
    String::from_utf8(bytes).map_err(|_| crashed("it gave a text that isn't UTF-8"))
}

fn known<T>(value: Option<T>) -> Result<T, Error> {
    value.ok_or_else(|| crashed("it gave a number without a meaning"))
}

/// Keeps bytes for [`take`] and returns their length.
fn offer(call: &mut Call, bytes: Vec<u8>) -> Result<u32, Error> {
    let length = u32::try_from(bytes.len());
    call.buffer = bytes;
    length.map_err(|_| crashed("the engine gave it too much"))
}

pub fn declare(g: &mut impl Guest, what: u32, at: u32, length: u32) -> Result<(), Error> {
    let name = string(g, at, length)?;
    let what = known(Declare::from_number(what))?;
    g.call().declared.push((what, name));
    Ok(())
}

pub fn value(g: &mut impl Guest, index: u32) -> Result<f64, Error> {
    g.call().value(index)
}

pub fn has_tag(g: &mut impl Guest, index: u32) -> Result<u32, Error> {
    g.call().has_tag(index).map(u32::from)
}

pub fn number(g: &mut impl Guest, at: u32, length: u32) -> Result<f64, Error> {
    let name = string(g, at, length)?;
    g.call().number(&name)
}

pub fn text(g: &mut impl Guest, at: u32, length: u32) -> Result<u32, Error> {
    let name = string(g, at, length)?;
    let call = g.call();
    let text = call.text(&name)?.into();
    offer(call, text)
}

pub fn state(g: &mut impl Guest) -> Result<u32, Error> {
    let call = g.call();
    let state = call.state()?;
    offer(call, state)
}

pub fn take(g: &mut impl Guest, to: u32) -> Result<(), Error> {
    let bytes = std::mem::take(&mut g.call().buffer);
    let fits = g.write(to, &bytes);
    fits.then_some(())
        .ok_or_else(|| crashed("it points outside its memory"))
}

pub fn random(g: &mut impl Guest) -> Result<f64, Error> {
    g.call().random()
}

pub fn random_int(g: &mut impl Guest, min: i64, max: i64) -> Result<i32, Error> {
    g.call().random_int(min, max)
}

pub fn change(
    g: &mut impl Guest,
    operation: u32,
    at: u32,
    length: u32,
    magnitude: f64,
) -> Result<(), Error> {
    let attribute = string(g, at, length)?;
    let operation = known(Operation::from_number(operation))?;
    g.call().change(operation, attribute, magnitude)
}

pub fn mark(g: &mut impl Guest, at: u32, length: u32) -> Result<(), Error> {
    let tag = string(g, at, length)?;
    g.call().marks.push(tag);
    Ok(())
}

pub fn act(g: &mut impl Guest, action: u32, at: u32, length: u32) -> Result<(), Error> {
    let name = string(g, at, length)?;
    let action = known(Action::from_number(action))?;
    g.call().effects.push(Effect { action, name });
    Ok(())
}

pub fn wake_after(g: &mut impl Guest, seconds: f64) -> Result<(), Error> {
    g.call().wake_after(seconds)
}

pub fn save(g: &mut impl Guest, at: u32, length: u32) -> Result<(), Error> {
    let state = bytes(g, at, length)?;
    g.call().saved = Some(state);
    Ok(())
}

pub fn entities(g: &mut impl Guest, part: u32) -> Result<u32, Error> {
    let call = g.call();
    let bytes = tick(&mut call.tick)?.entities(part, &mut call.budget)?;
    offer(call, bytes)
}

pub fn contains(g: &mut impl Guest, part: u32, entity: u64) -> Result<u32, Error> {
    tick(&mut g.call().tick)?.has(part, entity).map(u32::from)
}

pub fn get(g: &mut impl Guest, part: u32, entity: u64) -> Result<u32, Error> {
    let call = g.call();
    let bytes = tick(&mut call.tick)?.get(part, entity, &mut call.budget)?;
    offer(call, bytes)
}

pub fn put(g: &mut impl Guest, part: u32, entity: u64, at: u32, length: u32) -> Result<(), Error> {
    let value = numbers(&bytes(g, at, length)?)?;
    tick(&mut g.call().tick)?.put(part, entity, value)
}

pub fn remove(g: &mut impl Guest, part: u32, entity: u64) -> Result<(), Error> {
    tick(&mut g.call().tick)?.remove(part, entity)
}

pub fn spawn(g: &mut impl Guest) -> Result<u64, Error> {
    let call = g.call();
    tick(&mut call.tick)?.spawn(&mut call.budget)
}

pub fn despawn(g: &mut impl Guest, entity: u64) -> Result<u32, Error> {
    tick(&mut g.call().tick)?.despawn(entity).map(u32::from)
}

pub fn players(g: &mut impl Guest) -> Result<u32, Error> {
    tick(&mut g.call().tick)?.players()
}

pub fn action(g: &mut impl Guest, player: u32, at: u32, length: u32) -> Result<f64, Error> {
    let name = string(g, at, length)?;
    tick(&mut g.call().tick)?.action(player, &name)
}

pub fn controlled(g: &mut impl Guest) -> Result<u32, Error> {
    let call = g.call();
    let answer = tick(&mut call.tick)?.controlled(&mut call.budget)?;
    offer(call, answer)
}

pub fn ask(
    g: &mut impl Guest,
    what: u32,
    entity: u64,
    other: u64,
    at: u32,
    length: u32,
) -> Result<u32, Error> {
    let numbers = numbers(&bytes(g, at, length)?)?;
    let what = known(Ask::from_number(what))?;
    let call = g.call();
    let answer = tick(&mut call.tick)?.ask(what, entity, other, &numbers, &mut call.budget)?;
    offer(call, answer)
}

pub fn gameplay(
    g: &mut impl Guest,
    what: u32,
    entity: u64,
    at: u32,
    length: u32,
) -> Result<u32, Error> {
    let name = string(g, at, length)?;
    let what = known(Gameplay::from_number(what))?;
    let call = g.call();
    let answer = tick(&mut call.tick)?.gameplay(what, entity, &name, &mut call.budget)?;
    offer(call, answer)
}

pub fn fail(g: &mut impl Guest, reason: u32, at: u32, length: u32) -> Result<(), Error> {
    let text = string(g, at, length)?;
    let reason = known(Reason::from_number(reason))?;
    Err(failure(reason, text))
}

/// A Rust type as wasm has it.
trait Wasm {
    const TYPES: &'static [ValType];
}

impl Wasm for () {
    const TYPES: &'static [ValType] = &[];
}
impl Wasm for i32 {
    const TYPES: &'static [ValType] = &[ValType::I32];
}
impl Wasm for u32 {
    const TYPES: &'static [ValType] = &[ValType::I32];
}
impl Wasm for u64 {
    const TYPES: &'static [ValType] = &[ValType::I64];
}
impl Wasm for i64 {
    const TYPES: &'static [ValType] = &[ValType::I64];
}
impl Wasm for f64 {
    const TYPES: &'static [ValType] = &[ValType::F64];
}

/// Whether the engine has this function. A browser wouldn't check the type.
pub fn has(module: &str, name: &str, ty: &FuncType) -> bool {
    macro_rules! find {
        ($($name:ident($($argument:ident: $type:ty),*) -> $result:ty;)*) => {
            match name {
                $(stringify!($name) => {
                    let arguments: &[&[ValType]] = &[$(<$type as Wasm>::TYPES),*];
                    ty.params() == arguments.concat() && ty.results() == <$result as Wasm>::TYPES
                })*
                _ => false,
            }
        };
    }
    module == MODULE && functions!(find)
}
