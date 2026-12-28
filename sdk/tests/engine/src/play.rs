use std::{
    collections::BTreeMap,
    fmt::{Debug, Write},
};

use kepler_ecs::{Component, Entity, Resource, World};
use kepler_math::Pcg32;
use kepler_script::{Cause, Error, ITEM_COST, MAX_BYTES, Operation, Outcome, Parameter, Script};
use serde::{Deserialize, Serialize};

use crate::{DAMAGE, Game, THRESHOLD, fight};

/// How the scripts run.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Run {
    /// Without what native code can't survive or doesn't notice.
    Native,
    Wasm,
}

/// Runs everything and returns one line for each thing that happened.
pub fn play(combat: &mut Script, mischief: &mut Script, run: Run) -> String {
    let mut log = Log(String::new());
    fights(combat, &mut log);
    calculations(mischief, run, &mut log);
    tasks(mischief, &mut log);
    plans(mischief, &mut log);
    game(combat, mischief, &mut log);
    if run == Run::Wasm {
        limits(mischief, &mut log);
        many_memories(mischief, &mut log);
        // Nothing of all that is left.
        calculations(mischief, run, &mut log);
    }
    log.0
}

/// A line about a script that was only loaded, and two for each call of its calculations. The
/// second call shows that the first left the script as it found it.
pub fn loaded(script: &mut Result<Script, Error>) -> String {
    let mut log = Log(String::new());
    let names = script
        .as_ref()
        .map(|s| s.names().map(String::from).collect::<Vec<_>>())
        .map_err(Error::clone);
    log.line("load", &names);
    if let (Ok(script), Ok(names)) = (script, names) {
        for name in names {
            for round in 0..2 {
                let result = script.calculate(&name, &mut Game::x(0.0));
                log.line((&name, round), result);
            }
        }
    }
    log.0
}

struct Log(String);

impl Log {
    /// `Debug` writes a float so that it gives the same bits again, except for a NaN. No result can
    /// have one.
    fn line(&mut self, what: impl Debug, result: impl Debug) {
        let mut text = format!("{result:?}");
        if text.len() > 2000 {
            // FNV-1a.
            let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
            });
            text = format!("{} bytes, hash {hash:016x}", text.len());
        }
        writeln!(self.0, "{what:?}: {text}").expect("a string takes all");
    }
}

fn fights(combat: &mut Script, log: &mut Log) {
    let mut random = Pcg32::new(7, 1);
    let mut stream = Pcg32::new(1, 0);
    for index in 0..2000 {
        let mut game = fight(&mut random);
        game.random = stream;
        let result = combat.calculate(DAMAGE, &mut game);
        stream = game.random;
        log.line(("fight", index), (result, &stream));
    }
}

fn calculations(mischief: &mut Script, run: Run, log: &mut Log) {
    let most = (MAX_BYTES / (1000 + ITEM_COST)) as f64;
    let most_empty = (MAX_BYTES / ITEM_COST) as f64;
    let longest = (MAX_BYTES - ITEM_COST) as f64;
    let both = [
        ("EveryOperation", 0.0),
        ("Nan", 3.0),
        ("Undeclared", 3.0),
        ("WrongSide", 3.0),
        ("Panics", 3.0),
        ("BadRange", 0.0),
        ("Nobody", 0.0),
        ("Busy", 0.0),
        ("Marks", most),
        ("Marks", most + 1.0),
        ("Marks", -most_empty),
        ("Marks", -most_empty - 1.0),
        ("Changes", most),
        ("Changes", most + 1.0),
        ("LongNan", longest),
        ("LongNan", longest + 1.0),
        ("LongName", longest),
        ("LongName", longest + 1.0),
        ("LongPanic", longest),
        ("LongPanic", longest + 1.0),
        ("Memory", 40_000.0),
        ("Memory", f64::NAN),
        ("Depth", 100.0),
        ("WideDepth", 50.0),
        ("Work", 10_000.0),
        ("Exact", 0.0),
    ];
    let only_wasm = [
        ("Counts", 0.0),
        ("PanicsTwice", 0.0),
        ("Endless", 0.0),
        ("Recursion", 0.0),
        ("Memory", 1e9),
        ("Memory", 16e6),
        ("Leftovers", 0.0),
        ("Leftovers", 0.0),
        ("NanBits", 1.0),
        ("Outside", 0.0),
        ("Fills", 1e6),
        ("Grows", 1.0),
        ("Grows", 200.0),
        ("Grows", 65_536.0),
        ("Grows", 4_294_967_295.0),
    ];
    let more = match run {
        Run::Native => &only_wasm[..0],
        Run::Wasm => &only_wasm,
    };
    for &(name, x) in both.iter().chain(more) {
        let mut game = Game::x(x);
        let result = mischief.calculate(name, &mut game);
        log.line((name, x), (result, game.random));
    }
}

/// The most that each of these can do in one call, and what happens after that.
fn limits(mischief: &mut Script, log: &mut Log) {
    for name in ["Rounds", "Depth", "WideDepth", "Memory"] {
        let mut run = |x: u32| mischief.calculate(name, &mut Game::x(x.into()));
        let (mut fits, mut too_much) = (0, 100_000_000);
        while too_much - fits > 1 {
            let middle = fits + (too_much - fits) / 2;
            match run(middle) {
                Ok(_) => fits = middle,
                Err(_) => too_much = middle,
            }
        }
        log.line(("most", name, fits), run(fits));
        log.line(("too much", name), run(too_much));
    }
}

/// A memory can't shrink, so each of these calls leaves one behind.
fn many_memories(mischief: &mut Script, log: &mut Log) {
    let mut run = || mischief.calculate("Grows", &mut Game::x(1.0));
    let first = run();
    let same = (0..5000).take_while(|_| run() == first).count();
    log.line(("memories", same), first);
}

fn parameters(list: &[(&str, Parameter)]) -> BTreeMap<String, Parameter> {
    list.iter().map(|(n, p)| ((*n).into(), p.clone())).collect()
}

fn text(value: &str) -> Parameter {
    Parameter::Text(value.into())
}

fn tasks(mischief: &mut Script, log: &mut Log) {
    let mut game = Game::x(0.0);
    for mode in ["", "state", "timer", "past", "attribute", "tag", "number"] {
        let result = mischief.start_task("NanTask", &parameters(&[("mode", text(mode))]), &game);
        log.line(("NanTask", mode), result);
    }
    for (what, count) in [
        ("effects", 900.0),
        ("effects", 1000.0),
        ("numbers", 15_000.0),
        ("numbers", 16_000.0),
        ("state", 1e6),
        ("state", 2e6),
    ] {
        let list = [
            ("count", Parameter::Number(count)),
            ("what", text(what)),
            ("long", text("")),
        ];
        let result = mischief.start_task("Heavy", &parameters(&list), &game);
        log.line(("Heavy", what, count), result);
    }

    let list = [("delay", Parameter::Number(0.25)), ("name", text("Zoë"))];
    let first = mischief.start_task("Busy", &parameters(&list), &game);
    log.line("Busy", &first);
    let mut state = first.ok().and_then(|step| step.state).unwrap_or_default();
    let start = state.clone();
    for (tag, cause) in [
        ("State.Wet", Cause::Wake(0)),
        ("State.Stunned", Cause::Wake(4)),
        ("State.Stunned", Cause::Wake(9)),
        ("State.Wet", Cause::Timer),
    ] {
        game.tags = vec![tag.into()];
        let result = mischief.resume_task("Busy", &state, cause, &game);
        log.line(("Busy", tag, cause), &result);
        if let Ok(Some(next)) = result.map(|step| step.state) {
            state = next;
        }
    }
    // Each byte damaged in turn.
    for at in 0..start.len() {
        let mut state = start.clone();
        state[at] ^= 0xff;
        let result = mischief.resume_task("Busy", &state, Cause::Cancel, &game);
        log.line(("Busy, damaged", at), result);
    }
}

/// The interface in any order: see `raw` in the scripts.
fn plans(mischief: &mut Script, log: &mut Log) {
    let list = [("name", text("Zoë")), ("count", Parameter::Number(2.0))];
    for plan in 0..16 * 16 {
        let values = [("Plan", f64::from(plan)), ("Count", 0.5)];
        let mut game = Game::new(&values, &values);
        game.tags = vec!["State.Wet".into()];
        let start = mischief.start_task("RawTask", &parameters(&list), &game);
        log.line(("start", plan), start);
        let resume = mischief.resume_task("RawTask", b"old", Cause::Timer, &game);
        log.line(("resume", plan), resume);
        let result = mischief.calculate("RawCalculation", &mut game);
        log.line(("calculate", plan), (result, game.random));
    }
}

#[derive(Serialize, Deserialize)]
struct Health(f64);
impl Component for Health {
    const NAME: &str = "test.health";
}

/// The state of a task.
#[derive(Serialize, Deserialize)]
struct Waits(Vec<u8>);
impl Component for Waits {
    const NAME: &str = "test.waits";
}

#[derive(Serialize, Deserialize)]
struct Stream(Pcg32);
impl Resource for Stream {
    const NAME: &str = "test.stream";
}

/// Fighters hit each other, tasks wait in the world, and some scripts fail. The hash of the world
/// after each tick holds all of it.
fn game(combat: &mut Script, mischief: &mut Script, log: &mut Log) {
    let mut world = World::new();
    world.register::<Health>();
    world.register::<Waits>();
    world.set_resource(Stream(Pcg32::new(3, 0)));
    let fighters: Vec<Entity> = (0..8).map(|_| world.spawn()).collect();
    for &fighter in &fighters {
        world.insert(fighter, Health(10_000.0));
    }
    let list = parameters(&[
        ("threshold", Parameter::Number(5000.0)),
        ("comparison", text("LessThan")),
    ]);
    let mut random = Pcg32::new(9, 0);
    for tick in 0..300 {
        for &fighter in &fighters {
            let mut game = fight(&mut random);
            game.random = world.resource::<Stream>().0.clone();
            let mut health = world.read::<Health>().get(fighter).map_or(0.0, |h| h.0);
            // A script that fails takes a point, so an engine where it doesn't gets other hashes.
            let name = ["Panics", "Nan", "EveryOperation"][tick % 3];
            game.source.insert("X".into(), 3.0);
            if mischief.calculate(name, &mut game).is_err() {
                health -= 1.0;
            }
            if let Ok(Outcome { changes, .. }) = combat.calculate(DAMAGE, &mut game) {
                for change in changes {
                    if change.operation == Operation::Add {
                        health += change.magnitude;
                    }
                }
            }
            game.target.insert("Health".into(), health);
            let state = world.read::<Waits>().get(fighter).map(|w| w.0.clone());
            let step = match state {
                Some(state) => combat.resume_task(THRESHOLD, &state, Cause::Wake(0), &game),
                None => combat.start_task(THRESHOLD, &list, &game),
            };
            match step.ok().and_then(|step| step.state) {
                Some(state) => _ = world.insert(fighter, Waits(state)),
                // The fighter is weak: it rests.
                None => {
                    health = 10_000.0;
                    world.remove::<Waits>(fighter);
                }
            }
            world.insert(fighter, Health(health));
            world.resource_mut::<Stream>().0 = game.random;
        }
        log.line(("hash", tick), world.hash());
    }
}
