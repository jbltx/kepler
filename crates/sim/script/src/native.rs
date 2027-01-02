use std::{
    cell::RefCell,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
};

use kepler_sdk::abi::{Action, Ask, Declare, Gameplay, Host, Operation, Reason};

use crate::{
    Error,
    call::{Call, Effect, failure},
    system::{numbers, tick},
};

/// Runs a part of a script that is compiled into this program.
///
/// Nothing limits its time or its own memory. What it hands over has the same limit as in wasm.
pub fn run(call: Call, script: impl FnOnce(&dyn Host)) -> Result<Call, Error> {
    let (call, result) = run_keeping(call, script);
    result.map(|()| call)
}

/// Like [`run`], and gives the call back also when it fails, for the world that it holds.
pub fn run_keeping(call: Call, script: impl FnOnce(&dyn Host)) -> (Call, Result<(), Error>) {
    let host = Native(RefCell::new((call, None)));
    // A failed call is dropped as a whole, so nobody sees it half done.
    let result = catch_unwind(AssertUnwindSafe(|| script(&host)));
    let (mut call, error) = host.0.into_inner();
    // This comes first, in case that the script caught the unwinding and went on.
    if let Some(error) = error {
        return (call, Err(error));
    }
    match result {
        Ok(()) => (call, Ok(())),
        Err(panic) => {
            let text = panic.downcast_ref::<&str>().map(ToString::to_string);
            let text = text.or_else(|| panic.downcast_ref::<String>().cloned());
            let text = text.unwrap_or_default();
            // In wasm, the message has to cross the interface.
            let paid = call.budget.pay(text.len());
            let error = paid.err().unwrap_or(Error::Panicked(text));
            (call, Err(error))
        }
    }
}

/// With the first error.
struct Native(RefCell<(Call, Option<Error>)>);

impl Native {
    fn with<T>(&self, run: impl FnOnce(&mut Call) -> Result<T, Error>) -> T {
        let result = run(&mut self.0.borrow_mut().0);
        result.unwrap_or_else(|error| self.stop(error))
    }

    /// For a function that takes a name, a text or a state of this length.
    fn take<T>(&self, length: usize, run: impl FnOnce(&mut Call) -> Result<T, Error>) -> T {
        self.with(|call| {
            call.budget.pay(length)?;
            run(call)
        })
    }

    /// Leaves the script, like a panic but without the message on the console.
    fn stop(&self, error: Error) -> ! {
        self.0.borrow_mut().1.get_or_insert(error);
        resume_unwind(Box::new(()))
    }
}

impl Host for Native {
    fn declare(&self, what: Declare, name: &str) {
        self.take(name.len(), |call| {
            call.declared.push((what, name.into()));
            Ok(())
        });
    }
    fn value(&self, index: u32) -> f64 {
        self.with(|call| call.value(index))
    }
    fn has_tag(&self, index: u32) -> bool {
        self.with(|call| call.has_tag(index))
    }
    fn number(&self, name: &str) -> f64 {
        self.take(name.len(), |call| call.number(name))
    }
    fn text(&self, name: &str) -> String {
        self.take(name.len(), |call| call.text(name).map(Into::into))
    }
    fn state(&self) -> Vec<u8> {
        self.with(Call::state)
    }
    fn random(&self) -> f64 {
        self.with(Call::random)
    }
    fn random_int(&self, min: i64, max: i64) -> i32 {
        self.with(|call| call.random_int(min, max))
    }
    fn change(&self, operation: Operation, attribute: &str, magnitude: f64) {
        self.take(attribute.len(), |call| {
            call.change(operation, attribute.into(), magnitude)
        });
    }
    fn mark(&self, tag: &str) {
        self.take(tag.len(), |call| {
            call.marks.push(tag.into());
            Ok(())
        });
    }
    fn act(&self, action: Action, effect: &str) {
        self.take(effect.len(), |call| {
            let name = effect.into();
            call.effects.push(Effect { action, name });
            Ok(())
        });
    }
    fn wake_after(&self, seconds: f64) {
        self.with(|call| call.wake_after(seconds));
    }
    fn save(&self, state: &[u8]) {
        self.take(state.len(), |call| {
            call.saved = Some(state.into());
            Ok(())
        });
    }
    fn entities(&self, part: u32) -> Vec<u64> {
        let bytes = self.with(|call| tick(&mut call.tick)?.entities(part, &mut call.budget));
        let (each, _) = bytes.as_chunks::<8>();
        each.iter().map(|b| u64::from_le_bytes(*b)).collect()
    }
    fn has(&self, part: u32, entity: u64) -> bool {
        self.with(|call| tick(&mut call.tick)?.has(part, entity))
    }
    fn get(&self, part: u32, entity: u64) -> Vec<f64> {
        let bytes = self.with(|call| tick(&mut call.tick)?.get(part, entity, &mut call.budget));
        self.with(|_| numbers(&bytes))
    }
    fn put(&self, part: u32, entity: u64, value: &[f64]) {
        self.take(value.len() * 8, |call| {
            tick(&mut call.tick)?.put(part, entity, value.to_vec())
        });
    }
    fn remove(&self, part: u32, entity: u64) {
        self.with(|call| tick(&mut call.tick)?.remove(part, entity));
    }
    fn spawn(&self) -> u64 {
        self.with(|call| tick(&mut call.tick)?.spawn(&mut call.budget))
    }
    fn despawn(&self, entity: u64) -> bool {
        self.with(|call| tick(&mut call.tick)?.despawn(entity))
    }
    fn players(&self) -> u32 {
        self.with(|call| tick(&mut call.tick)?.players())
    }
    fn controlled(&self) -> Vec<(u64, u32)> {
        let bytes = self.with(|call| tick(&mut call.tick)?.controlled(&mut call.budget));
        let (each, _) = bytes.as_chunks::<12>();
        let pair = |b: &[u8; 12]| {
            let (entity, player) = b.split_at(8);
            let entity = u64::from_le_bytes(entity.try_into().expect("8 bytes"));
            let player = u32::from_le_bytes(player.try_into().expect("4 bytes"));
            (entity, player)
        };
        each.iter().map(pair).collect()
    }
    fn action(&self, player: u32, name: &str) -> f64 {
        self.take(name.len(), |call| {
            tick(&mut call.tick)?.action(player, name)
        })
    }
    fn ask(&self, ask: Ask, entity: u64, other: u64, numbers: &[f64]) -> Vec<u8> {
        self.take(numbers.len() * 8, |call| {
            tick(&mut call.tick)?.ask(ask, entity, other, numbers, &mut call.budget)
        })
    }
    fn gameplay(&self, what: Gameplay, entity: u64, name: &str) -> Vec<u8> {
        self.take(name.len(), |call| {
            tick(&mut call.tick)?.gameplay(what, entity, name, &mut call.budget)
        })
    }
    fn fail(&self, reason: Reason, text: &str) -> ! {
        self.take(text.len(), |_| Err(failure(reason, text.into())))
    }
}
