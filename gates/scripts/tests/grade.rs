//! Runs each script in `tasks` as wasm and as native code. Both must give the bits of a reference.

use std::{
    cell::RefCell,
    fs,
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    process::Command,
};

use kepler_math::Pcg32;
use kepler_script::{Engine, Error, Host, Instance, MAX_PAGES, Module, Value};

const FUEL: u64 = 10_000_000;

// Per entity: HP, MAXHP, SHIELD, ARMOR, two unused, X, Y, two unused, TEAM, one unused.
const WIDTH: usize = 12;
const ENTITIES: usize = 200;

#[derive(Clone, Debug, PartialEq)]
struct Game {
    values: Vec<f64>,
    random: Pcg32,
}

impl Game {
    fn new(seed: u64, whole_positions: bool) -> Self {
        let mut random = Pcg32::new(seed, 0);
        let mut values = vec![];
        for i in 0..ENTITIES {
            let mut between = |a: f64, b: f64| a + (b - a) * f64::from(random.next_f32());
            let hp = between(0.0, 600.0);
            let (shield, armor) = (between(0.0, 100.0), between(0.0, 80.0));
            let (mut x, mut y) = (between(0.0, 200.0), between(0.0, 200.0));
            if whole_positions {
                // Makes equal distances.
                (x, y) = (x.floor(), y.floor());
            }
            let team = f64::from(u8::from(i % 2 == 0));
            values.extend([hp, 600.0, shield, armor, 0., 0., x, y, 0., 0., team, 0.]);
        }
        Self { values, random }
    }

    fn at(entity: i32, index: i32) -> Option<usize> {
        let (entity, index) = (usize::try_from(entity).ok()?, usize::try_from(index).ok()?);
        (entity < ENTITIES && index < WIDTH).then_some(entity * WIDTH + index)
    }

    fn get(&self, entity: i32, index: i32) -> f64 {
        self.attr(entity, index).unwrap()
    }

    /// Returns the health that was lost.
    fn hit(&mut self, entity: i32, damage: f64) -> f64 {
        let before = self.get(entity, 0);
        let after = if before - damage > 0.0 {
            before - damage
        } else {
            0.0
        };
        self.set_attr(entity, 0, after);
        before - after
    }
}

impl Host for Game {
    fn count(&self) -> i32 {
        i32::try_from(ENTITIES).unwrap()
    }
    fn attr(&self, entity: i32, index: i32) -> Option<f64> {
        Self::at(entity, index).map(|i| self.values[i])
    }
    fn set_attr(&mut self, entity: i32, index: i32, value: f64) -> bool {
        Self::at(entity, index)
            .map(|i| self.values[i] = value)
            .is_some()
    }
    fn roll(&mut self) -> f64 {
        f64::from(self.random.next_f32())
    }
}

// The scripts as native code. They call the functions below.
#[path = "../tasks/t1.rs"]
mod t1;
#[path = "../tasks/t2.rs"]
mod t2;
#[path = "../tasks/t3.rs"]
mod t3;
#[path = "../tasks/t4.rs"]
mod t4;
#[path = "../tasks/t5.rs"]
mod t5;

thread_local! {
    static GAME: RefCell<Option<Game>> = const { RefCell::new(None) };
}

fn with<R>(run: impl FnOnce(&mut Game) -> R) -> R {
    GAME.with(|game| run(game.borrow_mut().as_mut().expect("a game")))
}

#[unsafe(no_mangle)]
extern "C" fn attr(entity: i32, index: i32) -> f64 {
    with(|game| game.get(entity, index))
}
#[unsafe(no_mangle)]
extern "C" fn set_attr(entity: i32, index: i32, value: f64) {
    with(|game| assert!(game.set_attr(entity, index, value)));
}
#[unsafe(no_mangle)]
extern "C" fn count() -> i32 {
    with(|game| game.count())
}
#[unsafe(no_mangle)]
extern "C" fn roll() -> f64 {
    with(Host::roll)
}

#[derive(Clone, Copy, Debug)]
enum Call {
    Mitigate(i32, f64),
    Chain(i32, i32, i32, f64),
    Loot(f64),
    Noise(i32, i32, i32),
    AddBurn(i32, f64, f64),
    TickBurn(f64),
}

impl Call {
    fn wasm(self) -> (&'static str, Vec<Value>) {
        let (i, d) = (Value::I32, Value::F64);
        match self {
            Self::Mitigate(a, b) => ("mitigate", vec![i(a), d(b)]),
            Self::Chain(a, b, c, e) => ("chain", vec![i(a), i(b), i(c), d(e)]),
            Self::Loot(a) => ("loot", vec![d(a)]),
            Self::Noise(a, b, c) => ("noise", vec![i(a), i(b), i(c)]),
            Self::AddBurn(a, b, c) => ("add_burn", vec![i(a), d(b), d(c)]),
            Self::TickBurn(a) => ("tick_burn", vec![d(a)]),
        }
    }

    fn native(self) -> f64 {
        match self {
            Self::Mitigate(a, b) => t1::mitigate(a, b),
            Self::Chain(a, b, c, d) => t2::chain(a, b, c, d),
            Self::Loot(a) => f64::from(t3::loot(a)),
            Self::Noise(a, b, c) => t4::noise(a, b, c),
            Self::AddBurn(a, b, c) => {
                t5::add_burn(a, b, c);
                0.0
            }
            Self::TickBurn(a) => t5::tick_burn(a),
        }
    }

    /// `burns` holds entity, damage per second and time left.
    fn reference(self, game: &mut Game, burns: &mut Vec<(i32, f64, f64)>) -> f64 {
        match self {
            Self::Mitigate(target, raw) => {
                let damage = raw * 100.0 / (100.0 + game.get(target, 3));
                let shield = game.get(target, 2);
                let absorbed = if shield < damage { shield } else { damage };
                game.set_attr(target, 2, shield - absorbed);
                game.hit(target, damage - absorbed)
            }
            Self::Chain(source, first, jumps, mut damage) => {
                let team = game.get(source, 10);
                let mut done = vec![first];
                let mut total = game.hit(first, damage);
                for _ in 0..jumps {
                    let last = done[done.len() - 1];
                    let mut best: Option<(f64, i32)> = None;
                    for e in 0..game.count() {
                        let foe = game.get(e, 10) != team && game.get(e, 0) > 0.0;
                        let dx = game.get(e, 6) - game.get(last, 6);
                        let dy = game.get(e, 7) - game.get(last, 7);
                        let distance = dx * dx + dy * dy;
                        let near = distance <= 900.0 && best.is_none_or(|b| distance < b.0);
                        if foe && near && !done.contains(&e) {
                            best = Some((distance, e));
                        }
                    }
                    let Some((_, next)) = best else { break };
                    damage *= 0.7;
                    total += game.hit(next, damage);
                    done.push(next);
                }
                total
            }
            Self::Loot(luck) => {
                let more = 1.0 + luck;
                let weights = [50.0, 30.0, 15.0 * more, 4.0 * more, 1.0 * more];
                let mut r = game.roll() * weights.iter().sum::<f64>();
                for (index, weight) in (0u8..).zip(weights) {
                    if r < weight {
                        return f64::from(index);
                    }
                    r -= weight;
                }
                4.0
            }
            Self::Noise(x, y, seed) => {
                let mut h = seed.cast_unsigned()
                    ^ x.cast_unsigned().wrapping_mul(374_761_393)
                    ^ y.cast_unsigned().wrapping_mul(668_265_263);
                h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
                f64::from(h ^ (h >> 16)) / 4_294_967_296.0
            }
            Self::AddBurn(entity, dps, duration) => {
                burns.push((entity, dps, duration));
                0.0
            }
            Self::TickBurn(dt) => {
                let mut total = 0.0;
                burns.retain_mut(|(entity, dps, left)| {
                    let step = if dt < *left { dt } else { *left };
                    total += game.hit(*entity, *dps * step);
                    *left -= step;
                    *left > 0.0 && game.get(*entity, 0) > 0.0
                });
                total
            }
        }
    }
}

fn below(random: &mut Pcg32, n: i32) -> i32 {
    random.next_int(0, i64::from(n)).unwrap()
}

fn calls(task: &str, random: &mut Pcg32) -> Vec<Call> {
    let entity = |r: &mut Pcg32| below(r, i32::try_from(ENTITIES).unwrap());
    let part = |r: &mut Pcg32, n: i32, d: f64| f64::from(below(r, n)) / d;
    match task {
        "t1" => vec![Call::Mitigate(entity(random), part(random, 3000, 7.0))],
        "t2" => {
            let (source, first) = (entity(random), entity(random));
            vec![Call::Chain(
                source,
                first,
                below(random, 8),
                part(random, 9000, 7.0),
            )]
        }
        "t3" => vec![Call::Loot(part(random, 300, 100.0))],
        "t4" => {
            let mut any = || random.next_u32().cast_signed();
            vec![Call::Noise(any(), any(), any())]
        }
        "t5" => {
            let mut calls = vec![];
            for _ in 0..below(random, 4) {
                let (dps, time) = (part(random, 2000, 7.0), part(random, 300, 60.0));
                calls.push(Call::AddBurn(below(random, 12), dps, time));
            }
            let steps = [1.0 / 60.0, 0.1, 0.5];
            calls.push(Call::TickBurn(
                steps[usize::try_from(below(random, 3)).unwrap()],
            ));
            calls
        }
        _ => unreachable!(),
    }
}

/// Builds a script as people will: for wasm, optimized.
fn build(source: &Path) -> Vec<u8> {
    let name = source.file_stem().unwrap().to_str().unwrap();
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.wasm"));
    let status = Command::new("rustc")
        .args(["--target", "wasm32-unknown-unknown", "--edition", "2024"])
        .args(["-O", "--crate-type", "cdylib", "-C", "strip=symbols", "-o"])
        .args([&out, source])
        .status()
        .unwrap();
    assert!(status.success(), "{name} doesn't build");
    fs::read(out).unwrap()
}

fn grade(task: &str) {
    // Asked now, not when this was built: that can have been in another checkout.
    let folder = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let source = Path::new(&folder).join(format!("tasks/{task}.rs"));
    let engine = Engine::new();
    let module = Module::new(&engine, &build(&source)).unwrap();
    let mut game = Game::new(42, true);
    let mut burns = vec![];
    let mut wasm = Instance::new(&engine, &module, game.clone()).unwrap();
    GAME.with(|native| *native.borrow_mut() = Some(game.clone()));
    let mut random = Pcg32::new(7, 1);

    for case in 0..600 {
        if case % 40 == 0 {
            game = Game::new(case, case % 80 == 0);
            *wasm.host_mut() = game.clone();
            with(|native| *native = game.clone());
        }
        if case % 50 == 25 {
            // A script that goes back in time and runs again is where it was.
            let (saved, before) = (wasm.save().unwrap(), wasm.host().clone());
            for call in calls(task, &mut random.clone()) {
                let (name, args) = call.wasm();
                wasm.call(name, &args, FUEL).unwrap();
            }
            wasm.load(&saved).unwrap();
            *wasm.host_mut() = before;
        }
        for call in calls(task, &mut random) {
            let want = call.reference(&mut game, &mut burns);
            let (name, args) = call.wasm();
            let got = match wasm.call(name, &args, FUEL).unwrap() {
                Some(Value::F64(x)) => x,
                Some(Value::I32(x)) => f64::from(x),
                None => 0.0,
                other => panic!("{other:?}"),
            };
            let native = call.native();
            assert_eq!(want.to_bits(), got.to_bits(), "wasm, case {case}: {call:?}");
            assert_eq!(
                want.to_bits(),
                native.to_bits(),
                "native, case {case}: {call:?}"
            );
            assert!(
                *wasm.host() == game,
                "wasm changed the game differently, case {case}: {call:?}"
            );
            with(|native| {
                assert!(
                    *native == game,
                    "native changed the game differently, case {case}: {call:?}"
                )
            });
        }
    }
}

#[test]
fn t1_mitigate() {
    grade("t1");
}
#[test]
fn t2_chain() {
    grade("t2");
}
#[test]
fn t3_loot() {
    grade("t3");
}
#[test]
fn t4_noise() {
    grade("t4");
}
#[test]
fn t5_burns() {
    grade("t5");
}

fn small(name: &str, source: &str) -> Instance<Game> {
    let file = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.rs"));
    let imports = r#"#[link(wasm_import_module = "env")] unsafe extern "C" {
        safe fn attr(e: i32, i: i32) -> f64;
        safe fn set_attr(e: i32, i: i32, v: f64);
    }"#;
    fs::write(&file, format!("#![allow(dead_code)]{imports}{source}")).unwrap();
    let engine = Engine::new();
    let module = Module::new(&engine, &build(&file)).unwrap();
    Instance::new(&engine, &module, Game::new(1, false)).unwrap()
}

#[test]
fn a_runaway_script_stops_at_the_same_place() {
    let source = r#"
        use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
        static COUNT: AtomicI32 = AtomicI32::new(0);
        #[unsafe(no_mangle)] extern "C" fn run() { loop { set_attr(0, 0, attr(0, 0) + 1.0); COUNT.fetch_add(1, Relaxed); } }
        #[unsafe(no_mangle)] extern "C" fn read() -> i32 { COUNT.load(Relaxed) }"#;
    let mut script = small("runaway", source);
    let start = script.save().unwrap();
    let mut stops = vec![];
    for _ in 0..2 {
        script.host_mut().set_attr(0, 0, 0.0);
        assert_eq!(script.call("run", &[], 10_000), Err(Error::TooLong));
        stops.push(script.host().get(0, 0));
        assert_eq!(script.call("read", &[], 1000), Err(Error::Broken));
        assert_eq!(script.save(), Err(Error::Broken));
        script.load(&start).unwrap();
        assert_eq!(script.call("read", &[], 1000), Ok(Some(Value::I32(0))));
    }
    assert!(stops[0] > 100.0 && stops[0] == stops[1], "{stops:?}");
}

#[test]
fn a_nan_does_not_reach_the_game() {
    let source = r#"
        #[unsafe(no_mangle)] extern "C" fn write(x: f64) { set_attr(0, 0, x / x); }
        #[unsafe(no_mangle)] extern "C" fn give(x: f64) -> f64 { x / x }"#;
    let mut script = small("nan", source);
    let (start, before) = (script.save().unwrap(), script.host().clone());
    let zero = [Value::F64(0.0)];
    assert_eq!(script.call("write", &zero, 1000), Err(Error::NotANumber));
    assert!(*script.host() == before);
    script.load(&start).unwrap();
    assert_eq!(script.call("give", &zero, 1000), Err(Error::NotANumber));
}

#[test]
fn mistakes_are_errors() {
    let source = r#"#[unsafe(no_mangle)] extern "C" fn far() -> f64 { attr(-1, 0) }"#;
    let mut script = small("mistakes", source);
    let no_function = |r| assert!(matches!(r, Err(Error::NoFunction(_))));
    no_function(script.call("nope", &[], 1000));
    no_function(script.call("far", &[Value::I32(1)], 1000));
    assert!(matches!(
        script.call("far", &[], 1000),
        Err(Error::Crashed(_))
    ));
}

fn assemble(text: &str) -> Result<Instance<Game>, Error> {
    let engine = Engine::new();
    let module = Module::new(&engine, &wat::parse_str(text).unwrap())?;
    Instance::new(&engine, &module, Game::new(1, false))
}

#[test]
fn a_snapshot_holds_every_global() {
    let mut script = assemble(
        r#"(module
            (global i64 (i64.const 5))
            (global $a (mut i32) (i32.const -1))
            (global $b (mut i64) (i64.const -2))
            (global $c (mut f32) (f32.const 0.5))
            (global $d (mut f64) (f64.const 0.25))
            (func (export "add")
                (global.set $a (i32.sub (global.get $a) (i32.const 1)))
                (global.set $b (i64.sub (global.get $b) (i64.const 1)))
                (global.set $c (f32.add (global.get $c) (f32.const 1)))
                (global.set $d (f64.add (global.get $d) (f64.const 1))))
            (func (export "a") (result i32) (global.get $a))
            (func (export "b") (result i64) (global.get $b))
            (func (export "c") (result f32) (global.get $c))
            (func (export "d") (result f64) (global.get $d)))"#,
    )
    .unwrap();
    let start = script.save().unwrap();
    script.call("add", &[], 1000).unwrap();
    let later = script.save().unwrap();
    assert!(start != later);
    script.call("add", &[], 1000).unwrap();
    let mut check = |saved, values: [Value; 4]| {
        script.load(saved).unwrap();
        assert_eq!(script.save().as_ref(), Ok(saved));
        for (name, value) in ["a", "b", "c", "d"].into_iter().zip(values) {
            assert_eq!(script.call(name, &[], 1000), Ok(Some(value)));
        }
    };
    let (i, l, f, d) = (Value::I32, Value::I64, Value::F32, Value::F64);
    check(&later, [i(-2), l(-3), f(1.5), d(1.25)]);
    check(&start, [i(-1), l(-2), f(0.5), d(0.25)]);

    // A snapshot that doesn't fit changes nothing.
    let mut wrong = later.clone();
    wrong.globals.pop();
    assert!(matches!(script.load(&wrong), Err(Error::Invalid(_))));
    assert_eq!(script.save(), Ok(start));
}

#[test]
fn state_that_a_snapshot_misses_is_refused() {
    for (what, text) in [
        ("a hidden memory", r#"(memory 1) (func (export "f"))"#),
        (
            "a second memory",
            r#"(memory (export "memory") 1) (memory (export "more") 1)"#,
        ),
        (
            "a reference",
            r#"(global (mut funcref) (ref.null func)) (func (export "f"))"#,
        ),
        (
            "a table",
            r#"(table 1 funcref)
               (func (export "f") (table.set (i32.const 0) (ref.null func)))"#,
        ),
        (
            "a dropped segment",
            r#"(memory (export "memory") 1) (data $d "x")
               (func (export "f") (data.drop $d))"#,
        ),
        (
            "a hidden memory behind a function named `memory`",
            r#"(memory 1)
               (func (export "memory") (i32.store (i32.const 0) (i32.const 1)))"#,
        ),
        (
            "a shared memory",
            r#"(memory (export "memory") 1 1 shared)"#,
        ),
        (
            "an object",
            r#"(type $t (struct (field (mut i32))))
               (global $o (ref $t) (struct.new $t (i32.const 0)))
               (func (export "f") (struct.set $t 0 (global.get $o) (i32.const 1)))"#,
        ),
    ] {
        let result = assemble(&format!("(module {text})"));
        assert!(matches!(result, Err(Error::Invalid(_))), "{what}");
    }
}

#[test]
fn a_script_cannot_run_before_the_first_call() {
    for text in [
        r#"(import "env" "set_attr" (func $set (param i32 i32 f64)))
           (func $go (call $set (i32.const 0) (i32.const 0) (f64.const 7)))
           (func (export "f"))
           (start $go)"#,
        r#"(func (export "_start"))"#,
        r#"(func (export "_initialize"))"#,
    ] {
        let result = assemble(&format!("(module {text})"));
        assert!(matches!(result, Err(Error::Invalid(_))), "{text}");
    }
}

#[test]
fn rollback_does_not_collect_old_instances() {
    let mut script = assemble(r#"(module (func (export "f")))"#).unwrap();
    let saved = script.save().unwrap();
    script.host_mut().set_attr(0, 0, 7.0);
    // wasmtime allows 10,000 instances in one store.
    for _ in 0..10_001 {
        script.load(&saved).unwrap();
    }
    assert!(script.host().get(0, 0) == 7.0);
}

#[test]
fn a_nan_does_not_stay_in_a_global() {
    for (ty, size) in [("f32", 32), ("f64", 64)] {
        let module = |start: &str| {
            format!(
                r#"(module
                    (global $g (mut {ty}) ({ty}.const {start}))
                    (func (export "set") (param i{size})
                        (global.set $g ({ty}.reinterpret_i{size} (local.get 0)))))"#
            )
        };
        assert!(matches!(assemble(&module("nan")), Err(Error::NotANumber)));

        let mut script = assemble(&module("0.5")).unwrap();
        let start = script.save().unwrap();
        let (nan, one) = if size == 32 {
            let bits = |x: f32| Value::I32(x.to_bits().cast_signed());
            (bits(f32::NAN), bits(1.0))
        } else {
            let bits = |x: f64| Value::I64(x.to_bits().cast_signed());
            (bits(f64::NAN), bits(1.0))
        };
        assert_eq!(script.call("set", &[nan], 1000), Err(Error::NotANumber));
        assert_eq!(script.save(), Err(Error::Broken));
        script.load(&start).unwrap();
        assert_eq!(script.call("set", &[one], 1000), Ok(None));

        // Nor does it come in with a snapshot.
        let before = script.save().unwrap();
        let mut bad = start;
        bad.globals[0] = if size == 32 {
            f32::NAN.to_bits().into()
        } else {
            f64::NAN.to_bits()
        };
        assert_eq!(script.load(&bad), Err(Error::NotANumber));
        assert_eq!(script.save(), Ok(before));
    }
}

#[test]
fn a_nan_does_not_reach_the_script() {
    let mut script = assemble(
        r#"(module
            (import "env" "attr" (func $attr (param i32 i32) (result f64)))
            (memory (export "memory") 1)
            (func (export "take") (param f64) (f64.store (i32.const 0) (local.get 0)))
            (func (export "take_small") (param f32) (f32.store (i32.const 0) (local.get 0)))
            (func (export "read")
                (f64.store (i32.const 0) (call $attr (i32.const 0) (i32.const 0)))))"#,
    )
    .unwrap();
    let start = script.save().unwrap();
    for (name, nan) in [
        ("take", Value::F64(f64::NAN)),
        ("take_small", Value::F32(f32::NAN)),
    ] {
        assert_eq!(script.call(name, &[nan], 1000), Err(Error::NotANumber));
        // It didn't run, so it still works.
        assert_eq!(script.save().as_ref(), Ok(&start));
    }
    script.host_mut().set_attr(0, 0, f64::NAN);
    assert_eq!(script.call("read", &[], 1000), Err(Error::NotANumber));
}

/// A host that breaks its promises.
struct Bad;

impl Host for Bad {
    fn count(&self) -> i32 {
        panic!("on purpose")
    }
    fn attr(&self, _: i32, _: i32) -> Option<f64> {
        None
    }
    fn set_attr(&mut self, _: i32, _: i32, _: f64) -> bool {
        false
    }
    fn roll(&mut self) -> f64 {
        f64::NAN
    }
}

#[test]
fn a_script_stays_safe_with_a_bad_host() {
    let text = r#"(module
        (import "env" "count" (func $count (result i32)))
        (import "env" "roll" (func $roll (result f64)))
        (global $g (mut i32) (i32.const 0))
        (func (export "count") (global.set $g (i32.const 1)) (global.set $g (call $count)))
        (func (export "roll") (drop (call $roll))))"#;
    let engine = Engine::new();
    let module = Module::new(&engine, &wat::parse_str(text).unwrap()).unwrap();
    let mut script = Instance::new(&engine, &module, Bad).unwrap();
    let start = script.save().unwrap();
    assert_eq!(script.call("roll", &[], 1000), Err(Error::NotANumber));
    script.load(&start).unwrap();

    // A panic leaves the script half done, like any other failure.
    let call = AssertUnwindSafe(|| script.call("count", &[], 1000));
    assert!(catch_unwind(call).is_err());
    assert_eq!(script.save(), Err(Error::Broken));
    script.load(&start).unwrap();
    assert_eq!(script.save(), Ok(start));
}

#[test]
fn a_result_that_is_not_a_number_is_refused() {
    let text = r#"(module (func (export "f") (result v128) (v128.const i64x2 0 0)))"#;
    let result = assemble(text).unwrap().call("f", &[], 1000);
    assert!(matches!(result, Err(Error::NoFunction(_))), "{result:?}");
}

#[test]
fn a_snapshot_of_another_script_is_refused() {
    let text = |step: i32| {
        format!(
            r#"(module
                (global $g (mut i32) (i32.const 0))
                (func (export "f")
                    (global.set $g (i32.add (global.get $g) (i32.const {step})))))"#
        )
    };
    let mut one = assemble(&text(1)).unwrap();
    let mut two = assemble(&text(2)).unwrap();
    one.call("f", &[], 1000).unwrap();
    let (saved, before) = (one.save().unwrap(), two.save().unwrap());
    assert!(matches!(two.load(&saved), Err(Error::Invalid(_))));
    assert_eq!(two.save(), Ok(before));

    // The same script fits, also if it was compiled again.
    let mut again = assemble(&text(1)).unwrap();
    again.load(&saved).unwrap();
    assert_eq!(again.save(), Ok(saved));
}

#[test]
fn a_script_has_a_page_limit() {
    let max = i32::try_from(MAX_PAGES).unwrap();
    // `most` is what the memory's type allows.
    let with_memory = |pages: i32, most: &str| {
        assemble(&format!(
            r#"(module
                (memory (export "memory") {pages} {most})
                (func (export "grow") (param i32) (result i32) (memory.grow (local.get 0)))
                (func (export "size") (result i32) (memory.size)))"#
        ))
    };
    let mut script = with_memory(1, "").unwrap();
    let start = script.save().unwrap();
    let mut call = |name, args: &[Value]| script.call(name, args, 1000).unwrap().unwrap();
    let mut grow = |pages| call("grow", &[Value::I32(pages)]);
    // The script sees the limit and can go on.
    for pages in [max, 1000, 65_535, 65_536, -1] {
        assert_eq!(grow(pages), Value::I32(-1), "{pages}");
    }
    assert_eq!(grow(max - 1), Value::I32(1));
    assert_eq!(grow(1), Value::I32(-1));
    assert_eq!(grow(0), Value::I32(max));
    assert_eq!(call("size", &[]), Value::I32(max));

    // The largest snapshot fits. One more page doesn't, and changes nothing.
    let full = script.save().unwrap();
    script.load(&start).unwrap();
    script.load(&full).unwrap();
    script.load(&start).unwrap();
    let mut over = full;
    over.memory.resize((MAX_PAGES + 1) << 16, 0);
    assert!(matches!(script.load(&over), Err(Error::Invalid(_))));
    assert_eq!(script.save(), Ok(start));

    // A smaller limit of its own counts too.
    let mut script = with_memory(1, "2").unwrap();
    for (pages, result) in [(2, -1), (1, 1), (1, -1)] {
        let grown = script.call("grow", &[Value::I32(pages)], 1000);
        assert_eq!(grown, Ok(Some(Value::I32(result))));
    }

    assert!(with_memory(max, "").is_ok());
    assert!(matches!(with_memory(max + 1, ""), Err(Error::Invalid(_))));
}

#[test]
fn a_script_has_a_table_limit() {
    let table = |size: u32| {
        assemble(&format!(
            r#"(module (table {size} funcref) (func (export "f")))"#
        ))
    };
    assert!(table(1 << 16).is_ok());
    assert!(matches!(table((1 << 16) + 1), Err(Error::Invalid(_))));
}
