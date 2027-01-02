//! Runs the same scripts as native code and as wasm, and compares all that they do bit for bit.

mod addresses;
mod build;

use std::{fmt::Debug, path::PathBuf, sync::OnceLock, time::Instant};

use kepler_math::{Pcg32, f64 as math};
use kepler_script::{
    Action, Calculation, Capture, CaptureTime, Cause, Change, Effect, Engine, Error, FUEL,
    ITEM_COST, Instance, MAX_BYTES, MAX_DEPTH, Module, Operation, Outcome, Parameter, Script, Side,
    Step, Value, Wake,
};
use kepler_test_engine::{DAMAGE, Game, THRESHOLD, fight, pushed};

use build::{build, cargo};

fn combat_wasm() -> &'static [u8] {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    BYTES.get_or_init(|| build("kepler-example-combat"))
}

fn mischief_wasm() -> &'static [u8] {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    BYTES.get_or_init(|| build("kepler-test-mischief"))
}

/// The native build and the wasm build of one script.
struct Both {
    native: Script,
    wasm: Script,
}

impl Both {
    fn new(native: kepler_sdk::Script, wasm: &[u8]) -> Self {
        Self {
            native: Script::native(native).unwrap(),
            wasm: Script::wasm(&Engine::new(), wasm).unwrap(),
        }
    }

    fn combat() -> Self {
        Self::new(kepler_example_combat::SCRIPT, combat_wasm())
    }

    fn mischief() -> Self {
        Self::new(kepler_test_mischief::SCRIPT, mischief_wasm())
    }

    /// Runs the native build twice, at other addresses. A script that reads an address, for
    /// example as the key of a `BTreeMap`, gives two results.
    fn native<T: PartialEq + Debug>(
        &mut self,
        name: &str,
        mut run: impl FnMut(&mut Script) -> T,
    ) -> T {
        let low = addresses::low(|| run(&mut self.native));
        let high = addresses::high(|| run(&mut self.native));
        assert_eq!(
            low, high,
            "{name}: two native runs differ at other addresses"
        );
        high
    }

    /// All three runs give the same result and leave the random stream at the same place.
    fn calculate(&mut self, name: &str, game: &mut Game) -> Result<Outcome, Error> {
        let (native_bits, native, random) = self.native(name, |script| {
            let mut other = game.clone();
            let result = script.calculate(name, &mut other);
            (bits(&result), result, other.random)
        });
        let wasm = self.wasm.calculate(name, game);
        assert_eq!(native_bits, bits(&wasm), "{name}");
        assert_eq!(native, wasm, "{name}");
        assert_eq!(random, game.random, "{name}");
        named(name, wasm)
    }

    fn start(
        &mut self,
        name: &str,
        parameters: &[(&str, Parameter)],
        game: &Game,
    ) -> Result<Step, Error> {
        let parameters = parameters.iter().map(|(n, p)| ((*n).into(), p.clone()));
        let parameters = parameters.collect();
        let native = self.native(name, |script| script.start_task(name, &parameters, game));
        let wasm = self.wasm.start_task(name, &parameters, game);
        assert_eq!(native, wasm, "{name}");
        named(name, wasm)
    }

    fn resume(
        &mut self,
        name: &str,
        state: &[u8],
        cause: Cause,
        game: &Game,
    ) -> Result<Step, Error> {
        let native = self.native(name, |script| script.resume_task(name, state, cause, game));
        let wasm = self.wasm.resume_task(name, state, cause, game);
        assert_eq!(native, wasm, "{name}");
        named(name, wasm)
    }
}

/// An error names the calculation or the task.
fn named<T>(name: &str, result: Result<T, kepler_script::Failure>) -> Result<T, Error> {
    result.map_err(|failure| {
        assert_eq!(failure.name, name);
        assert_eq!(failure.to_string(), format!("{name}: {}", failure.error));
        failure.error
    })
}

/// `==` takes 0.0 and -0.0 for the same.
fn bits(result: &Result<Outcome, kepler_script::Failure>) -> Vec<u64> {
    let changes = result.iter().flat_map(|outcome| &outcome.changes);
    changes.map(|c| c.magnitude.to_bits()).collect()
}

fn change(operation: Operation, attribute: &str, magnitude: f64) -> Change {
    Change {
        attribute: attribute.into(),
        operation,
        magnitude,
    }
}

fn effect(action: Action, name: &str) -> Effect {
    Effect {
        action,
        name: name.into(),
    }
}

fn number(value: f64) -> Parameter {
    Parameter::Number(value)
}

fn text(value: &str) -> Parameter {
    Parameter::Text(value.into())
}

/// The formula of UGAS 15.4, written again without the SDK.
fn reference(game: &mut Game) -> Outcome {
    let (s, t) = (|n: &str| game.source[n], |n: &str| game.target[n]);
    let after_flat = math::max(0.0, t("Armor") - s("ArmorPenetrationFlat"));
    let effective = after_flat * (1.0 - s("ArmorPenetrationPercent"));
    let reduction = effective / (effective + 100.0);
    let mut damage = s("AttackPower") * (1.0 - reduction);
    let is_critical = f64::from(game.random.next_f32()) < s("CriticalChance");
    if is_critical {
        damage *= s("CriticalDamage");
    }
    damage *= 1.0 - t("DamageReduction");
    Outcome {
        changes: vec![change(Operation::Add, "Health", -damage)],
        tags: if is_critical {
            vec!["Hit.Critical".into()]
        } else {
            vec![]
        },
    }
}

/// A system sees each player, not only the first: `Move` adds up the push of all.
#[test]
fn a_system_counts_every_player() {
    let mut both = Both::new(
        kepler_example_motion::SCRIPT,
        &build("kepler-example-motion"),
    );
    for players in [0, 1, 3] {
        let want = f64::from(u32::try_from(players).unwrap());
        assert_eq!(pushed(&mut both.native, players), want, "native");
        assert_eq!(pushed(&mut both.wasm, players), want, "wasm");
    }
}

#[test]
fn a_damage_formula_gives_the_same_bits() {
    let mut both = Both::combat();
    let mut random = Pcg32::new(7, 1);
    let stream = Pcg32::new(1, 0);
    let mut expected = stream.clone();
    let mut actual = stream;
    let mut critical = 0;
    for _ in 0..2000 {
        let mut game = fight(&mut random);
        // All executions of one effect draw from one stream.
        game.random = expected;
        let want = reference(&mut game);
        expected = std::mem::replace(&mut game.random, actual);
        let got = both.calculate(DAMAGE, &mut game);
        actual = game.random;
        assert_eq!(bits(&Ok(want.clone())), bits(&Ok(got.clone().unwrap())));
        assert_eq!(got, Ok(want.clone()));
        critical += want.tags.len();
    }
    assert_eq!(actual, expected);
    assert!((500..1500).contains(&critical), "{critical}");
}

#[test]
fn a_task_waits_for_its_threshold() {
    let mut both = Both::combat();
    let game = |health| Game::new(&[], &[("Health", health)]);
    let below = [
        ("threshold", number(30.0)),
        ("comparison", text("LessThan")),
    ];
    let done = Step {
        state: None,
        timer: None,
        effects: vec![],
    };
    // It holds already.
    assert_eq!(both.start(THRESHOLD, &below, &game(29.0)), Ok(done.clone()));

    let waiting = both.start(THRESHOLD, &below, &game(100.0)).unwrap();
    let state = waiting.state.clone().unwrap();
    assert_eq!(state, [&30f64.to_le_bytes()[..], &[0]].concat());
    let mut resume = |cause, health| both.resume(THRESHOLD, &state, cause, &game(health));
    assert_eq!(resume(Cause::Wake(0), 30.0), Ok(waiting));
    assert_eq!(resume(Cause::Wake(0), 29.0), Ok(done.clone()));
    assert_eq!(resume(Cause::Cancel, 100.0), Ok(done.clone()));
    let nothing = Error::NoFunction(format!("{THRESHOLD}, wake 1"));
    assert_eq!(resume(Cause::Wake(1), 100.0), Err(nothing));

    let wrong = [("threshold", number(30.0)), ("comparison", text("About"))];
    assert_eq!(
        both.start(THRESHOLD, &wrong, &game(1.0)),
        Err(Error::Panicked("unknown comparison `About`".into()))
    );
    for parameters in [
        &below[1..],
        &[("threshold", text("30")), ("comparison", text("LessThan"))],
    ] {
        assert_eq!(
            both.start(THRESHOLD, parameters, &game(1.0)),
            Err(Error::NoParameter("threshold".into()))
        );
    }
}

/// A task may wake in the same tick.
#[test]
fn a_task_can_wake_at_once() {
    let mut both = Both::mischief();
    let parameters = [("delay", number(0.0)), ("name", text(""))];
    let step = both.start("Busy", &parameters, &Game::x(0.0)).unwrap();
    assert_eq!(step.timer, Some(0.0));
}

#[test]
fn a_task_can_use_everything() {
    use Action::{ApplyEffectToOwner, ApplyEffectToTarget, RemoveEffectFromOwner};

    let mut both = Both::mischief();
    let mut game = Game::x(0.0);
    let parameters = [("delay", number(0.25)), ("name", text("Zoë"))];
    let step = both.start("Busy", &parameters, &game).unwrap();
    assert_eq!(step.timer, Some(0.25));
    assert_eq!(step.effects, [effect(ApplyEffectToOwner, "GE_Aura")]);
    let first = step.state.unwrap();

    game.tags = vec!["State.Wet".into()];
    let step = both.resume("Busy", &first, Cause::Wake(0), &game).unwrap();
    assert_eq!(step.timer, None);
    assert_eq!(step.effects, [effect(ApplyEffectToTarget, "GE_Spark")]);
    let second = step.state.unwrap();
    game.tags = vec!["State.Stunned".into()];
    let step = both.resume("Busy", &second, Cause::Wake(4), &game).unwrap();
    let third = step.state.unwrap();

    let step = both.resume("Busy", &third, Cause::Timer, &game).unwrap();
    assert_eq!((step.state, step.timer), (None, None));
    let end = |lines: &[&str]| {
        let mut effects = vec![effect(RemoveEffectFromOwner, "GE_Aura")];
        effects.extend(lines.iter().map(|line| effect(ApplyEffectToOwner, line)));
        effects
    };
    let lines = [
        "Zoë",
        "Event(\"Event.Hit\") (true, false)",
        "Attribute(\"Health\") (false, true)",
        "timer 2 Some(12.5) -7 true 0.1",
        "done",
    ];
    assert_eq!(step.effects, end(&lines));

    // An older state still works, as after a rollback.
    let step = both.resume("Busy", &first, Cause::Cancel, &game).unwrap();
    assert_eq!(step.effects, end(&["Zoë", "cancelled"]));

    // Cut off, too long, or with a bad length, bool or text.
    let mut bad = vec![vec![], first[..first.len() - 1].to_vec()];
    bad.push([&first[..], &[0]].concat());
    for (at, value) in [(4, 255), (12, 255), (16, 2)] {
        let mut state = first.clone();
        state[at] = value;
        bad.push(state);
    }
    for state in bad {
        let result = both.resume("Busy", &state, Cause::Timer, &game);
        assert_eq!(result, Err(Error::BadState), "{state:?}");
    }
    let result = both.resume("Edited", &first, Cause::Timer, &game);
    assert_eq!(result, Err(Error::BadState));
}

#[test]
fn a_calculation_can_use_every_operation() {
    let mut both = Both::mischief();
    let mut game = Game::x(0.0);
    let roll = game.random.clone().next_int(-3, 1 << 31).unwrap();
    let want = Outcome {
        changes: vec![
            change(Operation::Override, "Health", 1.0),
            change(Operation::Multiply, "Health", roll.into()),
            change(Operation::AddPost, "Health", f64::INFINITY),
        ],
        tags: vec!["Hit.Odd".into()],
    };
    assert_eq!(both.calculate("EveryOperation", &mut game), Ok(want));
}

#[test]
fn a_script_says_what_it_needs() {
    let both = Both::combat();
    let mischief = Both::mischief();
    for script in [&both.native, &both.wasm] {
        assert!(script.names().eq([DAMAGE, THRESHOLD]));
        let Calculation {
            captures,
            predictable,
        } = script.calculation(DAMAGE).unwrap();
        assert!(predictable);
        assert_eq!(captures.len(), 7);
        let capture = |side, attribute: &str| Capture {
            side,
            attribute: attribute.into(),
            time: CaptureTime::OnExecution,
        };
        assert_eq!(captures[0], capture(Side::Source, "AttackPower"));
        assert_eq!(captures[5], capture(Side::Target, "Armor"));
        let wakes = &script.task(THRESHOLD).unwrap().wakes;
        assert_eq!(wakes[..], [Wake::Attribute("Health".into())]);
        assert!(script.task(DAMAGE).is_none() && script.calculation(THRESHOLD).is_none());
    }
    for script in [&mischief.native, &mischief.wasm] {
        let nan = script.calculation("Nan").unwrap();
        assert!(!nan.predictable);
        assert_eq!(nan.captures[0].time, CaptureTime::OnApplication);
        let wakes = &script.task("Busy").unwrap().wakes;
        assert_eq!(wakes[0], Wake::Event("Event.Hit".into()));
        assert_eq!(wakes[3], Wake::Tag("State.Wet".into()));
    }
}

#[test]
fn a_failed_calculation_changes_nothing() {
    let mut both = Both::mischief();
    let range = "an integer range must satisfy -2^31 <= min < max <= 2^31";
    let unknown = |name: &str| Error::UnknownAttribute(name.into());
    for (name, error) in [
        ("Nan", Error::NotANumber),
        ("Undeclared", unknown("Y")),
        ("WrongSide", unknown("X")),
        (
            "Panics",
            Error::Panicked("index out of bounds: the len is 0 but the index is 3".into()),
        ),
        ("BadRange", Error::Crashed(range.into())),
        ("Nobody", Error::NoFunction("Nobody".into())),
        ("Busy", Error::NoFunction("Busy".into())),
    ] {
        let mut game = Game::x(3.0);
        let before = game.random.clone();
        assert_eq!(both.calculate(name, &mut game), Err(error));
        assert_eq!(game.random, before, "{name}");
        // The next call works.
        assert!(both.calculate("EveryOperation", &mut game).is_ok());
    }

    // The game doesn't have what the script declares, or has a NaN there.
    let mut empty = Game::new(&[], &[]);
    assert_eq!(both.calculate("Memory", &mut empty), Err(unknown("X")));
    let mut nan = Game::x(f64::NAN);
    assert_eq!(both.calculate("Memory", &mut nan), Err(Error::NotANumber));
}

#[test]
fn a_task_cannot_keep_a_nan_or_read_what_it_hides() {
    let mut both = Both::mischief();
    let game = Game::x(0.0);
    let past = "a task can't wake after -1 seconds";
    for (mode, error) in [
        ("state", Error::NotANumber),
        ("timer", Error::NotANumber),
        ("past", Error::Crashed(past.into())),
        ("attribute", Error::UnknownAttribute("Health".into())),
        ("tag", Error::UnknownTag("State.Wet".into())),
        ("number", Error::NoParameter("mode".into())),
    ] {
        let result = both.start("NanTask", &[("mode", text(mode))], &game);
        assert_eq!(result, Err(error), "{mode}");
    }
    assert!(both.start("NanTask", &[("mode", text(""))], &game).is_ok());
    let nan = [("mode", text("")), ("more", number(f64::NAN))];
    assert_eq!(both.start("NanTask", &nan, &game), Err(Error::NotANumber));
}

/// Such a state never comes from a script, but the world can hold damaged bytes. `Cancel` doesn't
/// save, so only reading can notice it.
#[test]
fn a_task_cannot_get_a_nan_from_its_state() {
    let mut both = Both::mischief();
    let game = Game::x(0.0);
    let state = both.start("NanTask", &[("mode", text(""))], &game);
    let state = state.unwrap().state.unwrap();
    let mut cancel = |value: f64| {
        let state = [&value.to_le_bytes(), &state[8..]].concat();
        both.resume("NanTask", &state, Cause::Cancel, &game)
    };
    assert!(cancel(f64::NEG_INFINITY).is_ok());
    let signaling = f64::from_bits(0x7ff0_0000_0000_0001);
    for value in [f64::NAN, -f64::NAN, signaling] {
        assert_eq!(cancel(value), Err(Error::NotANumber));
    }

    // An `f32`: the last field.
    let parameters = [("delay", number(1.0)), ("name", text(""))];
    let state = both.start("Busy", &parameters, &game).unwrap().state;
    let mut state = state.unwrap();
    let at = state.len() - 4;
    assert_eq!(state[at..], 0.1f32.to_le_bytes());
    state[at..].copy_from_slice(&f32::NAN.to_le_bytes());
    let result = both.resume("Busy", &state, Cause::Cancel, &game);
    assert_eq!(result, Err(Error::NotANumber));
}

/// Otherwise, a script without `unsafe` could get the same memory twice.
#[test]
fn safe_code_cannot_reset_the_memory() {
    // Its own folder, so that it can't disturb the good build of the same crate.
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("refused");
    let mut cargo = cargo("kepler-test-mischief", &folder);
    let output = cargo.args(["--cfg", "resets_memory"]).output().unwrap();
    let errors = String::from_utf8(output.stderr).unwrap();
    assert!(!output.status.success());
    // "This needs `unsafe`", for the allocator and for the reset. There is no other error.
    assert_eq!(errors.matches("error[E0133]").count(), 2, "{errors}");
    assert_eq!(errors.matches("error[").count(), 2, "{errors}");
}

/// Wasm has one panic handler: the SDK's. So the compiler refuses all that links `std`.
#[test]
fn a_script_with_std_does_not_build() {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("refused");
    let mut cargo = cargo("kepler-test-mischief", &folder);
    let output = cargo.args(["--cfg", "links_std"]).output().unwrap();
    let errors = String::from_utf8(output.stderr).unwrap();
    assert!(!output.status.success());
    assert!(errors.contains("`panic_impl`"), "{errors}");
    assert_eq!(errors.matches("error[").count(), 1, "{errors}");
}

/// Wasm calculates these, and native code has an instruction for each.
#[test]
fn exact_functions_give_the_same_bits() {
    let mut both = Both::mischief();
    let outcome = both.calculate("Exact", &mut Game::x(0.0)).unwrap();
    assert_eq!(outcome.changes.len(), 1000);
    let positive = |c: &&Change| c.attribute == "Sqrt" && c.magnitude > 0.0;
    assert!(outcome.changes.iter().filter(positive).count() > 300);
}

/// Native code would end the program.
#[test]
fn a_panic_in_the_message_of_a_panic_is_a_crash() {
    let mut both = Both::mischief();
    let result = only_wasm(&mut both, "PanicsTwice", 0.0);
    assert!(matches!(result, Err(Error::Crashed(_))), "{result:?}");
    assert!(both.calculate("EveryOperation", &mut Game::x(0.0)).is_ok());
}

fn only_wasm(script: &mut Both, name: &str, x: f64) -> Result<Outcome, Error> {
    named(name, script.wasm.calculate(name, &mut Game::x(x)))
}

#[test]
fn a_static_that_changes_is_refused() {
    let mut both = Both::mischief();
    for _ in 0..3 {
        assert_eq!(only_wasm(&mut both, "Counts", 0.0), Err(Error::KeepsState));
    }
    // What native code can't notice.
    let mut game = Game::x(0.0);
    let mut count = || both.native.calculate("Counts", &mut game).unwrap();
    assert_ne!(count(), count());
}

/// Pointers as keys pass every lint, so only a run at other addresses sees them.
#[test]
#[should_panic(expected = "Addresses: two native runs differ at other addresses")]
fn a_script_that_reads_an_address_is_caught() {
    let mut both = Both::mischief();
    let wasm = only_wasm(&mut both, "Addresses", 1.0);
    assert_eq!(wasm.unwrap().changes.len(), 3);
    _ = both.calculate("Addresses", &mut Game::x(1.0));
}

#[test]
fn a_runaway_script_stops() {
    let mut both = Both::mischief();
    let before = Game::x(0.0);
    let mut game = before.clone();
    let result = both.wasm.calculate("Endless", &mut game);
    assert_eq!(named("Endless", result), Err(Error::TooLong));
    assert_eq!(game.random, before.random);
    let deep = only_wasm(&mut both, "Recursion", 0.0);
    assert_eq!(deep, Err(Error::TooDeep));
    // Clearing memory costs its length. If it didn't, this would run for minutes.
    let fills = only_wasm(&mut both, "Fills", 8e6);
    assert_eq!(fills, Err(Error::TooLong));
    let much = only_wasm(&mut both, "Memory", 1e9);
    assert!(matches!(much, Err(Error::Crashed(_))), "{much:?}");
    assert!(only_wasm(&mut both, "Rounds", 5.0).is_ok());
}

/// Both builds stop at the same item, so `Both` compares them at the limit and after it.
#[test]
fn a_script_cannot_hand_over_too_much() {
    let mut both = Both::mischief();
    let mut run = |name: &str, x: usize, sign: f64| {
        let x = f64::from(u32::try_from(x).unwrap());
        both.calculate(name, &mut Game::x(x * sign))
    };
    let most = MAX_BYTES / (1000 + ITEM_COST);
    assert_eq!(run("Marks", most, 1.0).unwrap().tags.len(), most);
    assert_eq!(run("Marks", most + 1, 1.0), Err(Error::TooMuch));
    assert_eq!(run("Changes", most, 1.0).unwrap().changes.len(), most);
    assert_eq!(run("Changes", most + 1, 1.0), Err(Error::TooMuch));
    // Empty names cost something too.
    let most = MAX_BYTES / ITEM_COST;
    assert_eq!(run("Marks", most, -1.0).unwrap().tags.len(), most);
    assert_eq!(run("Marks", most + 1, -1.0), Err(Error::TooMuch));

    let longest = MAX_BYTES - ITEM_COST;
    let text = "x".repeat(longest);
    for (name, error) in [
        ("LongNan", Error::NotANumber),
        ("LongName", Error::UnknownAttribute(text.clone())),
        ("LongPanic", Error::Panicked(text)),
    ] {
        assert!(run(name, longest, 1.0) == Err(error), "{name}");
        assert_eq!(run(name, longest + 1, 1.0), Err(Error::TooMuch), "{name}");
    }
}

#[test]
fn a_task_cannot_hand_over_too_much() {
    let mut both = Both::mischief();
    let game = Game::x(0.0);
    let long = "x".repeat(1000);
    let mut run = |what: &str, count: usize| {
        let count = f64::from(u32::try_from(count).unwrap());
        let parameters = [
            ("count", number(count)),
            ("what", text(what)),
            ("long", text(&long)),
        ];
        both.start("Heavy", &parameters, &game)
    };
    let item = |length: usize| length + ITEM_COST;
    for (what, each, last) in [
        // At the end, the task saves an empty text: 4 bytes.
        ("effects", item(1000), item(4)),
        ("numbers", item("count".len()), item(4)),
        ("texts", item("long".len()) + item(1000), item(4)),
        ("state", 1, item(4)),
    ] {
        let before = item("count".len()) + item("what".len()) + item(what.len());
        let most = (MAX_BYTES - before - last) / each;
        assert!(run(what, most).is_ok(), "{what}");
        assert_eq!(run(what, most + 1), Err(Error::TooMuch), "{what}");
    }
}

#[test]
fn a_description_has_a_limit() {
    const NAME: &str = match std::str::from_utf8(&[b'x'; MAX_BYTES]) {
        Ok(name) => name,
        Err(_) => unreachable!(),
    };
    const ENTRY: kepler_sdk::abi::Entry = kepler_sdk::abi::Entry {
        name: NAME,
        ..kepler_example_combat::SCRIPT.entries[0]
    };
    let script = kepler_sdk::Script { entries: &[ENTRY] };
    assert_eq!(Script::native(script).err(), Some(Error::TooMuch));
}

/// The interface allows calls that the SDK never makes. Both builds must agree on them too.
#[test]
fn the_interface_is_the_same_in_any_order() {
    let mut both = Both::mischief();
    let parameters = [("name", text("Zoë")), ("count", number(2.0))];
    let mut results = [0, 0];
    // Every call of `raw`, except the one that reads the state many times.
    let calls = || (1..16).filter(|&call| call != 14);
    for first in calls() {
        for second in calls() {
            for third in calls() {
                let plan = f64::from(first + 16 * second + 256 * third);
                let values = [("Plan", plan), ("Count", 0.5)];
                let mut game = Game::new(&values, &values);
                game.tags = vec!["State.Wet".into()];
                let start = both.start("RawTask", &parameters, &game);
                let resume = both.resume("RawTask", b"old", Cause::Timer, &game);
                let calculation = both.calculate("RawCalculation", &mut game);
                for ok in [start.is_ok(), resume.is_ok(), calculation.is_ok()] {
                    results[usize::from(ok)] += 1;
                }
            }
        }
    }
    // Many plans end with an error, but not all.
    assert!(results.iter().all(|&n| n > 1000), "{results:?}");
}

#[test]
fn a_task_can_read_its_state_again() {
    let mut both = Both::mischief();
    let mut run = |plan: u32, count: usize, state: &[u8]| {
        let count = f64::from(u32::try_from(count).unwrap());
        let values = [("Plan", f64::from(plan)), ("Count", count)];
        both.resume("RawTask", state, Cause::Timer, &Game::new(&[], &values))
    };
    // Reads, saves, reads.
    let step = run(0x141, 0, b"old").unwrap();
    let old = effect(Action::ApplyEffectToOwner, "old");
    assert_eq!(step.effects, [old.clone(), old]);
    assert_eq!(step.state, Some(b"new".into()));

    // The first read is free, the others are not.
    let state = [b'x'; 1000];
    let most = 1 + MAX_BYTES / (state.len() + ITEM_COST);
    assert!(run(14, most, &state).is_ok());
    assert_eq!(run(14, most + 1, &state), Err(Error::TooMuch));
    let most = 1 + MAX_BYTES / ITEM_COST;
    assert!(run(14, most, b"").is_ok());
    assert_eq!(run(14, most + 1, b""), Err(Error::TooMuch));

    // So the largest state that a task can save doesn't lock it.
    let state = vec![b'x'; MAX_BYTES - ITEM_COST];
    assert!(run(13, 0, &state).unwrap().state == Some(state));
}

/// How many rounds fit in the fuel.
fn most_rounds(both: &mut Both) -> u32 {
    let (mut fits, mut too_many) = (0, u32::try_from(FUEL).unwrap());
    while too_many - fits > 1 {
        let middle = fits + (too_many - fits) / 2;
        match only_wasm(both, "Rounds", middle.into()) {
            Ok(_) => fits = middle,
            Err(Error::TooLong) => too_many = middle,
            Err(other) => panic!("{other}"),
        }
    }
    fits
}

#[test]
fn what_ran_before_does_not_matter() {
    let mut both = Both::mischief();
    let most = most_rounds(&mut both);
    assert!(most > 1000, "{most}");
    let first = only_wasm(&mut both, "Leftovers", 0.0).unwrap();
    assert_eq!(first.changes[0], change(Operation::Add, "Byte", 0.0));
    // Twice this is more than the memory that the script starts with, so it has to grow.
    let bytes = 40_000.0;
    let want = Outcome {
        changes: vec![
            change(Operation::Add, "Zeros", 0.0),
            change(Operation::Add, "Ones", bytes),
        ],
        tags: vec![],
    };
    for _ in 0..2 {
        let mut game = Game::x(bytes);
        assert_eq!(both.calculate("Memory", &mut game), Ok(want.clone()));
        assert!(only_wasm(&mut both, "Counts", 0.0).is_err());
        assert!(only_wasm(&mut both, "Panics", 0.0).is_err());
        assert_eq!(most_rounds(&mut both), most);
        let again = only_wasm(&mut both, "Leftovers", 0.0);
        assert_eq!(again.as_ref(), Ok(&first));
    }
}

#[test]
fn a_script_for_another_version_is_refused() {
    let name = b"kepler_abi_1";
    let mut bytes = combat_wasm().to_vec();
    let at = bytes.windows(name.len()).position(|w| w == name).unwrap();
    bytes[at + name.len() - 1] = b'7';
    let error = Script::wasm(&Engine::new(), &bytes).err().unwrap();
    assert_eq!(
        error,
        Error::WrongVersion {
            script: 7,
            engine: 1
        }
    );
    let message = error.to_string();
    assert!(message.contains("version 7") && message.contains("version 1"));

    // An empty module, and what isn't one.
    for bytes in [&b"\0asm\x01\0\0\0"[..], b"", b"hello"] {
        let result = Script::wasm(&Engine::new(), bytes);
        assert!(matches!(result, Err(Error::Invalid(_))));
    }
    // The words of the parser that found it.
    let error = Script::wasm(&Engine::new(), b"hello").err();
    let Some(Error::Invalid(why)) = error else {
        panic!("{error:?}")
    };
    assert!(why.starts_with("magic header not detected"), "{why}");
}

/// No module may make the engine panic, also not on a 32-bit machine.
#[test]
fn a_script_with_another_layout_is_refused() {
    let load = |globals: &str, heap: &str| {
        let module = format!(
            r#"(module
                (memory (export "memory") 1)
                {globals}
                (func (export "kepler_abi_1"))
                (func (export "kepler_describe"))
                (func (export "kepler_run") (param i32 i32))
                (func (export "kepler_heap") {heap}))"#
        );
        Script::wasm(&Engine::new(), &wat::parse_str(module).unwrap()).err()
    };
    let stack = "(global (mut i32) (i32.const 1024))";
    let heap = "(result i32) (i32.const 2048)";
    assert_eq!(load(stack, heap), None);
    let layout = Some(Error::Invalid("its memory has another layout".into()));
    for globals in [
        "",
        "(global i32 (i32.const 1024))",
        "(global (mut i32) (i32.const 1024)) (global (mut i32) (i32.const 0))",
        "(global (mut i32) (i32.const 4096))",
        "(global (mut i32) (i32.const -1))",
        "(global (mut i64) (i64.const 1024))",
        "(global (mut i64) (i64.const 0x100000400))",
        "(global (mut i64) (i64.const -1))",
        // The bits of 1024.
        "(global (mut f32) (f32.const 0x1p-139))",
        "(global (mut f64) (f64.const 0x1p-1064))",
    ] {
        assert_eq!(load(globals, heap), layout, "{globals}");
    }
    for heap in [
        "",
        "(result i64) (i64.const 2048)",
        // It would crash if it ran.
        "(result i64) (unreachable)",
        "(result i32) (i32.const 65537)",
        "(result i32) (i32.const -1)",
    ] {
        assert_eq!(load(stack, heap), layout, "{heap}");
    }

    // A code section that says that it has 4 GiB.
    let bytes = b"\0asm\x01\0\0\0\x0a\xff\xff\xff\xff\x0f\0";
    let error = Script::wasm(&Engine::new(), bytes).err();
    assert_eq!(error, Some(Error::Invalid("a section is cut off".into())));
}

#[test]
fn a_script_with_two_things_of_one_name_is_refused() {
    const ENTRY: kepler_sdk::abi::Entry = kepler_example_combat::SCRIPT.entries[0];
    let script = kepler_sdk::Script {
        entries: &[ENTRY, ENTRY],
    };
    let error = Script::native(script).err().unwrap();
    assert_eq!(
        error,
        Error::Invalid(format!("it has two entries `{DAMAGE}`"))
    );
}

#[test]
fn a_calculation_reads_an_attribute_once_from_each_side() {
    use kepler_sdk::abi::{Declare, Entry};

    const BOTH_SIDES: Entry = Entry {
        describe: |name, host| {
            host.declare(Declare::Calculation, name);
            host.declare(Declare::SourceOnExecution, "Armor");
            host.declare(Declare::TargetOnExecution, "Armor");
        },
        ..kepler_example_combat::SCRIPT.entries[0]
    };
    const TWICE: Entry = Entry {
        describe: |name, host| {
            (BOTH_SIDES.describe)(name, host);
            host.declare(Declare::SourceOnApplication, "Armor");
        },
        ..BOTH_SIDES
    };
    let load = |entries| Script::native(kepler_sdk::Script { entries }).err();
    assert_eq!(load(&[BOTH_SIDES]), None);
    let why = "a calculation reads `Armor` twice from one side";
    assert_eq!(load(&[TWICE]), Some(Error::Invalid(why.into())));
}

#[test]
fn a_loading_script_comes_once() {
    let engine = Engine::new();
    let mut loading = Script::load(&engine, combat_wasm());
    let script = loading.poll().unwrap().unwrap();
    assert!(script.names().eq([DAMAGE, THRESHOLD]));
    assert!(loading.poll().is_none());
    // A page starts a script again from code that it loaded once.
    let loaded = Script::load(&engine, combat_wasm());
    for _ in 0..2 {
        assert!(matches!(loaded.clone().poll(), Some(Ok(_))));
    }
    let mut loading = Script::load(&engine, b"hello");
    assert!(matches!(loading.poll(), Some(Err(Error::Invalid(_)))));
    assert!(loading.poll().is_none());
}

/// The bits don't depend on the machine or on the engine that runs the wasm.
#[test]
fn a_nan_from_a_calculation_has_the_usual_bits() {
    let mut both = Both::mischief();
    let outcome = only_wasm(&mut both, "NanBits", 1.0).unwrap();
    let bits = |name: &str| -> Vec<u32> {
        let changes = outcome.changes.iter().filter(|c| c.attribute == name);
        changes.map(|c| c.magnitude as u32).collect()
    };
    let calculated = [0x7ff8_0000; 7];
    // The negative of a NaN, its absolute value, a 1 with its sign, and a copy of an odd one.
    let others = [0xfff8_0000, 0x7ff8_0000, 0x3ff0_0000, 0xfff4_0000];
    assert_eq!(bits("High"), [&calculated[..], &others].concat());
    assert_eq!(bits("Low"), [&[0; 10][..], &[0xdead_beef]].concat());
    let small = [&[0x7fc0_0000; 5][..], &[0x3f80_0000, 0xffa0_beef]].concat();
    assert_eq!(bits("Small"), small);
}

struct Nobody;

impl kepler_script::Host for Nobody {
    fn count(&self) -> i32 {
        0
    }
    fn attr(&self, _: i32, _: i32) -> Option<f64> {
        None
    }
    fn set_attr(&mut self, _: i32, _: i32, _: f64) -> bool {
        false
    }
    fn roll(&mut self) -> f64 {
        0.0
    }
}

/// Calls the function `f` of a module with one number.
fn call(module: &str, x: i32, fuel: u64) -> Result<Option<Value>, Error> {
    let engine = Engine::new();
    let module = Module::new(&engine, &wat::parse_str(module).unwrap()).unwrap();
    let mut script = Instance::new(&engine, &module, Nobody).unwrap();
    script.call("f", &[Value::I32(x)], fuel)
}

/// The numbers here follow from the wasm alone, so they are the same on every machine.
#[test]
fn a_script_stops_at_an_exact_place() {
    // 64 bytes, and 16 for each of the parameter, two locals of the engine and three operands.
    let deep = r#"(module (func $f (export "f") (param i32) (result i32)
        (if (result i32) (local.get 0)
            (then (i32.add
                (i32.const 1)
                (call $f (i32.sub (local.get 0) (i32.const 1)))))
            (else (i32.const 0)))))"#;
    let most = MAX_DEPTH / (64 + 16 * 6) - 1;
    assert_eq!(call(deep, most, 1_000_000), Ok(Some(Value::I32(most))));
    assert_eq!(call(deep, most + 1, 1_000_000), Err(Error::TooDeep));

    // Leaving in the middle gives the space back too. Each round calls once.
    let leaves = r#"(module
        (func $early (param i32) (result i32)
            (loop (br_if 1 (i32.const 5) (local.get 0)) (return (i32.const 7)))
            (unreachable))
        (func (export "f") (param i32) (result i32) (local i32)
            (loop
                (local.set 1 (i32.add (local.get 1)
                    (call $early (i32.and (local.get 0) (i32.const 1)))))
                (br_if 0 (local.tee 0 (i32.sub (local.get 0) (i32.const 1)))))
            (local.get 1)))"#;
    assert_eq!(
        call(leaves, 10_000, 1_000_000),
        Ok(Some(Value::I32(60_000)))
    );

    // Five instructions in each round, and one at the end.
    let counts = r#"(module (func (export "f") (param i32) (result i32)
        (loop (br_if 0 (local.tee 0 (i32.sub (local.get 0) (i32.const 1)))))
        (local.get 0)))"#;
    let cost = 1000 * 5 + 1;
    assert_eq!(call(counts, 1000, cost), Ok(Some(Value::I32(0))));
    assert_eq!(call(counts, 1000, cost - 1), Err(Error::TooLong));

    // Clearing memory: four instructions and an eighth of the length, then the result.
    let clears = r#"(module (memory (export "memory") 1)
        (func (export "f") (param i32) (result i32)
            (memory.fill (i32.const 0) (i32.const 0) (local.get 0))
            (local.get 0)))"#;
    let cost = 4 + 8000 / 8 + 1;
    assert_eq!(call(clears, 8000, cost), Ok(Some(Value::I32(8000))));
    assert_eq!(call(clears, 8000, cost - 1), Err(Error::TooLong));
    // Outside the memory, which costs too.
    assert!(matches!(
        call(clears, 80_000, 100_000),
        Err(Error::Crashed(_))
    ));
    assert_eq!(call(clears, -1, 100_000), Err(Error::TooLong));
}

/// `cargo test --release -p kepler-sdk -- --ignored --nocapture`
#[test]
#[ignore = "it measures, and checks nothing"]
fn time_per_calculation() {
    let bytes = [combat_wasm(), mischief_wasm()];
    let mut load = f64::INFINITY;
    for _ in 0..5 {
        let start = Instant::now();
        for bytes in bytes {
            std::hint::black_box(Script::wasm(&Engine::new(), bytes).unwrap());
        }
        load = load.min(start.elapsed().as_secs_f64());
    }
    println!("loading both scripts: {:.1} ms", load * 1e3);

    let (combat, mischief) = (Both::combat(), Both::mischief());
    let builds = [
        ("native", combat.native, mischief.native),
        ("wasm", combat.wasm, mischief.wasm),
    ];
    for (build, combat, mischief) in builds {
        let fight = fight(&mut Pcg32::new(7, 1));
        for (mut script, name, mut game, calls) in [
            (combat, DAMAGE, fight, 200_000),
            (mischief, "Work", Game::x(1e5), 100),
        ] {
            let mut best = f64::INFINITY;
            for _ in 0..5 {
                let start = Instant::now();
                for _ in 0..calls {
                    std::hint::black_box(script.calculate(name, &mut game).unwrap());
                }
                best = best.min(start.elapsed().as_secs_f64());
            }
            let time = best / f64::from(calls) * 1e6;
            println!("{build}, {name}: {time:.2} microseconds per call");
        }
    }
}

/// A script without memory can't take one from a snapshot.
#[test]
fn a_snapshot_with_memory_does_not_fit_a_script_without() {
    let engine = Engine::new();
    let wat = r#"(module (func (export "f")))"#;
    let module = Module::new(&engine, &wat::parse_str(wat).unwrap()).unwrap();
    let mut script = Instance::new(&engine, &module, Nobody).unwrap();
    let mut saved = script.save().unwrap();
    assert_eq!(script.load(&saved), Ok(()));
    saved.memory = vec![0; 1 << 16];
    let wrong = Error::Invalid("the snapshot is from another script".into());
    assert_eq!(script.load(&saved), Err(wrong));
}
