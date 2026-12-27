use crate::abi::{Declare, Host, Operation, Reason};

/// When the engine reads a captured attribute (UGAS 9.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureTime {
    OnApplication,
    OnExecution,
}

/// An attribute that a calculation reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capture {
    pub attribute: &'static str,
    pub time: CaptureTime,
}

/// Reads the attribute once, when the effect is applied.
#[must_use]
pub const fn on_application(attribute: &'static str) -> Capture {
    Capture {
        attribute,
        time: CaptureTime::OnApplication,
    }
}

/// Reads the attribute each time the effect executes.
#[must_use]
pub const fn on_execution(attribute: &'static str) -> Capture {
    Capture {
        attribute,
        time: CaptureTime::OnExecution,
    }
}

/// A calculation over several attributes, such as a damage formula: an `ExecCalc_*` of UGAS 9.5.
pub trait ExecCalc {
    /// What it reads from the one who applied the effect.
    const SOURCE: &'static [Capture] = &[];
    /// What it reads from the one who has the effect.
    const TARGET: &'static [Capture] = &[];
    /// `false` if only the server may run it.
    const PREDICTABLE: bool = true;

    fn execute(calc: &mut Execution);
}

/// One execution of an effect.
pub struct Execution<'a> {
    host: &'a dyn Host,
    source: &'static [Capture],
    target: &'static [Capture],
}

impl Execution<'_> {
    /// An attribute from `SOURCE`. Another one is an error.
    #[must_use]
    pub fn source(&self, attribute: &str) -> f64 {
        self.read(self.source, 0, attribute)
    }

    /// An attribute from `TARGET`. Another one is an error.
    #[must_use]
    pub fn target(&self, attribute: &str) -> f64 {
        self.read(self.target, self.source.len(), attribute)
    }

    fn read(&self, side: &[Capture], before: usize, attribute: &str) -> f64 {
        match side.iter().position(|c| c.attribute == attribute) {
            Some(at) => self.host.value(index(before + at)),
            None => self.host.fail(Reason::UnknownAttribute, attribute),
        }
    }

    /// The next random number in `[0, 1)`, from the stream of this effect.
    pub fn random(&mut self) -> f64 {
        self.host.random()
    }

    /// The next random integer in `[min, max)`. The bounds must fit in 32 bits, but `max` can also
    /// be 2^31.
    pub fn random_int(&mut self, min: i64, max: i64) -> i32 {
        self.host.random_int(min, max)
    }

    /// Adds to an attribute of the target. As with the other operations, the engine writes it after
    /// all calculations of this execution ran.
    pub fn add(&mut self, attribute: &str, magnitude: f64) {
        self.host.change(Operation::Add, attribute, magnitude);
    }

    pub fn multiply(&mut self, attribute: &str, magnitude: f64) {
        self.host.change(Operation::Multiply, attribute, magnitude);
    }

    pub fn add_post(&mut self, attribute: &str, magnitude: f64) {
        self.host.change(Operation::AddPost, attribute, magnitude);
    }

    /// Named after the operation `Override`, a word that Rust reserves.
    pub fn set(&mut self, attribute: &str, magnitude: f64) {
        self.host.change(Operation::Override, attribute, magnitude);
    }

    /// Marks this execution, for example with `Hit.Critical`: `SetTag` of UGAS 15.4.
    pub fn set_tag(&mut self, tag: &str) {
        self.host.mark(tag);
    }
}

pub(crate) fn index(at: usize) -> u32 {
    u32::try_from(at).expect("a short list")
}

pub(crate) fn describe<T: ExecCalc>(name: &'static str, host: &dyn Host) {
    host.declare(Declare::Calculation, name);
    let sides = [
        (
            T::SOURCE,
            Declare::SourceOnApplication,
            Declare::SourceOnExecution,
        ),
        (
            T::TARGET,
            Declare::TargetOnApplication,
            Declare::TargetOnExecution,
        ),
    ];
    for (captures, on_application, on_execution) in sides {
        for capture in captures {
            let what = match capture.time {
                CaptureTime::OnApplication => on_application,
                CaptureTime::OnExecution => on_execution,
            };
            host.declare(what, capture.attribute);
        }
    }
    if !T::PREDICTABLE {
        host.declare(Declare::NotPredictable, "");
    }
}

pub(crate) fn run<T: ExecCalc>(_cause: u32, host: &dyn Host) {
    T::execute(&mut Execution {
        host,
        source: T::SOURCE,
        target: T::TARGET,
    });
}
