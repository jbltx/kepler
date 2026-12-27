use alloc::string::String;

use crate::{
    Reader, State, Writer,
    abi::{Action, CANCEL, Declare, Host, Reason, START, TIMER, WAKE},
    calc::index,
};

/// What wakes a task. All of it is about the owner of the ability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    /// The value of this attribute changed.
    Attribute(&'static str),
    /// The owner got or lost this tag.
    Tag(&'static str),
    /// The owner received an event with this tag.
    Event(&'static str),
}

/// A step of an ability that waits for something: a custom task of UGAS 10.4.
///
/// The value is the task's state. It lives in the world between two calls, so a snapshot holds it.
/// Declare it with [`crate::state!`].
pub trait Task: State {
    /// What wakes it. It can read only these attributes and tags.
    const WAKES: &'static [Wake] = &[];

    /// The ability reached this task.
    fn start(run: &mut Run) -> Self;

    /// Something in `WAKES` happened.
    fn wake(&mut self, wake: Wake, run: &mut Run) {
        let _ = (wake, run);
    }

    /// The time of [`Run::wake_after`] is over.
    fn timer(&mut self, run: &mut Run) {
        let _ = run;
    }

    /// The last call, after [`Run::complete`] or when the ability is cancelled. The engine forgets
    /// the timer and `WAKES` by itself.
    fn end(&mut self, cancelled: bool, run: &mut Run) {
        let _ = (cancelled, run);
    }
}

/// What a task can do during a call. It has no random numbers: UGAS 9.5 keeps the stream of an
/// ability for the seeds of its effects.
pub struct Run<'a> {
    host: &'a dyn Host,
    wakes: &'static [Wake],
    complete: bool,
}

impl Run<'_> {
    /// A parameter that the game's data gives this task. Only [`Task::start`] can read it. It's an
    /// error if there is none, or if it isn't a number.
    #[must_use]
    pub fn number(&self, name: &str) -> f64 {
        self.host.number(name)
    }

    /// Like [`Run::number`], for a text.
    #[must_use]
    pub fn text(&self, name: &str) -> String {
        self.host.text(name)
    }

    /// The current value of an attribute in `WAKES`. Another one is an error.
    #[must_use]
    pub fn attribute(&self, name: &str) -> f64 {
        let mut attributes = self.wakes.iter().filter_map(|wake| match wake {
            Wake::Attribute(name) => Some(*name),
            _ => None,
        });
        match attributes.position(|a| a == name) {
            Some(at) => self.host.value(index(at)),
            None => self.host.fail(Reason::UnknownAttribute, name),
        }
    }

    /// Whether the owner has a tag in `WAKES`. Another one is an error.
    #[must_use]
    pub fn has_tag(&self, name: &str) -> bool {
        let mut tags = self.wakes.iter().filter_map(|wake| match wake {
            Wake::Tag(name) => Some(*name),
            _ => None,
        });
        match tags.position(|t| t == name) {
            Some(at) => self.host.has_tag(index(at)),
            None => self.host.fail(Reason::UnknownTag, name),
        }
    }

    /// Calls [`Task::timer`] after this time. A task has one timer: a new time replaces it.
    pub fn wake_after(&mut self, seconds: f64) {
        self.host.wake_after(seconds);
    }

    /// Ends the task, and the ability goes on. [`Task::end`] runs right after this call.
    pub fn complete(&mut self) {
        self.complete = true;
    }

    /// Applies an effect to the owner. As with the other two, the engine does it after this call,
    /// in the order of the script.
    pub fn apply_effect_to_owner(&mut self, effect: &str) {
        self.host.act(Action::ApplyEffectToOwner, effect);
    }

    pub fn remove_effect_from_owner(&mut self, effect: &str) {
        self.host.act(Action::RemoveEffectFromOwner, effect);
    }

    pub fn apply_effect_to_target(&mut self, effect: &str) {
        self.host.act(Action::ApplyEffectToTarget, effect);
    }
}

pub(crate) fn describe<T: Task>(name: &'static str, host: &dyn Host) {
    host.declare(Declare::Task, name);
    for wake in T::WAKES {
        match wake {
            Wake::Attribute(name) => host.declare(Declare::WakeOnAttribute, name),
            Wake::Tag(name) => host.declare(Declare::WakeOnTag, name),
            Wake::Event(name) => host.declare(Declare::WakeOnEvent, name),
        }
    }
}

pub(crate) fn run<T: Task>(cause: u32, host: &dyn Host) {
    let mut run = Run {
        host,
        wakes: T::WAKES,
        complete: false,
    };
    let mut task = if cause == START {
        T::start(&mut run)
    } else {
        Reader::whole(&host.state(), host)
    };
    match cause {
        START => {}
        CANCEL => return task.end(true, &mut run),
        TIMER => task.timer(&mut run),
        _ => task.wake(T::WAKES[(cause - WAKE) as usize], &mut run),
    }
    if run.complete {
        task.end(false, &mut run);
    } else {
        let mut out = Writer::new(host);
        task.write(&mut out);
        host.save(out.bytes());
    }
}
