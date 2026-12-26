use std::{
    cell::RefCell,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
};

use kepler_sdk::abi::{Action, Declare, Host, Operation, Reason};

use crate::{
    Error,
    call::{Call, Effect, failure},
};

/// Runs a part of a script that is compiled into this program.
///
/// Nothing limits its time or its memory.
pub fn run(call: Call, script: impl FnOnce(&dyn Host)) -> Result<Call, Error> {
    let host = Native(RefCell::new((call, None)));
    // A failed call is dropped as a whole, so nobody sees it half done.
    let result = catch_unwind(AssertUnwindSafe(|| script(&host)));
    let (call, error) = host.0.into_inner();
    // This comes first, in case that the script caught the unwinding and went on.
    if let Some(error) = error {
        return Err(error);
    }
    match result {
        Ok(()) => Ok(call),
        Err(panic) => {
            let text = panic.downcast_ref::<&str>().map(ToString::to_string);
            let text = text.or_else(|| panic.downcast_ref::<String>().cloned());
            Err(Error::Panicked(text.unwrap_or_default()))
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

    /// Leaves the script, like a panic but without the message on the console.
    fn stop(&self, error: Error) -> ! {
        self.0.borrow_mut().1.get_or_insert(error);
        resume_unwind(Box::new(()))
    }
}

impl Host for Native {
    fn declare(&self, what: Declare, name: &str) {
        self.with(|call| {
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
        self.with(|call| call.number(name))
    }
    fn text(&self, name: &str) -> String {
        self.with(|call| call.text(name).map(Into::into))
    }
    fn state(&self) -> Vec<u8> {
        self.with(|call| Ok(call.state.clone()))
    }
    fn random(&self) -> f64 {
        self.with(Call::random)
    }
    fn random_int(&self, min: i64, max: i64) -> i32 {
        self.with(|call| call.random_int(min, max))
    }
    fn change(&self, operation: Operation, attribute: &str, magnitude: f64) {
        self.with(|call| call.change(operation, attribute.into(), magnitude));
    }
    fn mark(&self, tag: &str) {
        self.with(|call| {
            call.marks.push(tag.into());
            Ok(())
        });
    }
    fn act(&self, action: Action, effect: &str) {
        self.with(|call| {
            let name = effect.into();
            call.effects.push(Effect { action, name });
            Ok(())
        });
    }
    fn wake_after(&self, seconds: f64) {
        self.with(|call| call.wake_after(seconds));
    }
    fn save(&self, state: &[u8]) {
        self.with(|call| {
            call.saved = Some(state.into());
            Ok(())
        });
    }
    fn fail(&self, reason: Reason, text: &str) -> ! {
        self.stop(failure(reason, text.into()))
    }
}
