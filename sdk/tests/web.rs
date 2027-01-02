//! Runs the same small game three times and compares every result, error, limit and state hash: with
//! native scripts, with wasm in wasmtime, and as a browser does, where the engine is wasm too and
//! JavaScript's own WebAssembly engine runs the scripts.
//!
//! Node stands in for the browser. It has the engine of Chrome. `KEPLER_JS` names another program,
//! such as the shell of Safari's engine, which every Mac has:
//!
//! ```sh
//! KEPLER_JS=/System/Library/Frameworks/JavaScriptCore.framework/Versions/Current/Helpers/jsc \
//!     cargo test -p kepler-sdk --test web
//! ```

mod build;

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use build::build;
use kepler_script::{Engine, FUEL, Script};
use kepler_test_engine::{Run, loaded, play, shun, systems, warm};

/// Runs `play.mjs` and returns what it prints.
fn javascript(what: &str, files: &[PathBuf]) -> String {
    let runner = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/engine/run.mjs");
    let program = std::env::var("KEPLER_JS").unwrap_or_else(|_| "node".into());
    let mut command = Command::new(&program);
    if program.ends_with("jsc") {
        command.arg("-m").arg(runner).arg("--");
    } else {
        command.arg(runner);
    }
    let output = command.arg(what).args(files).output();
    let output = output.unwrap_or_else(|e| panic!("{program}: {e}"));
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{program}: {errors}");
    String::from_utf8(output.stdout).unwrap()
}

/// Writes the modules to files, the engine first.
fn files(name: &str, scripts: &[Vec<u8>]) -> Vec<PathBuf> {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::create_dir_all(&folder).unwrap();
    let engine = build("kepler-test-engine");
    let modules = [&engine].into_iter().chain(scripts).enumerate();
    let files = modules.map(|(index, bytes)| {
        let file = folder.join(format!("{index}.wasm"));
        fs::write(&file, bytes).unwrap();
        file
    });
    files.collect()
}

fn same(left: &str, right: &str) {
    for (left, right) in left.lines().zip(right.lines()) {
        assert_eq!(left, right);
    }
    assert_eq!(left.lines().count(), right.lines().count());
}

/// Modules that no compiler makes from a script. Each engine has its own words for what is wrong
/// with them, or takes one that another doesn't.
fn odd_scripts() -> Vec<Vec<u8>> {
    let whole = |imports: &str, memory: &str, globals: &str, more: &str, describe: &str| {
        let text = format!(
            r#"(module
                {imports}
                {memory}
                (global (mut i32) (i32.const 1024))
                {globals}
                (func (export "kepler_abi_1"))
                (func (export "kepler_describe") {describe})
                (func (export "kepler_run") (param i32 i32))
                (func (export "kepler_heap") (result i32) (i32.const 2048))
                {more})"#
        );
        wat::parse_str(text).unwrap()
    };
    let module = |imports: &str, memory: &str, globals: &str, more: &str| {
        whole(imports, memory, globals, more, "")
    };
    let memory = r#"(memory (export "memory") 1)"#;
    let described = |more: &str, describe: &str| whole("", memory, "", more, describe);
    let body = |code: &str| module("", memory, "", &format!("(func {code})"));
    let mut scripts = vec![
        module("", memory, "", ""),
        // Not a script, or not even wasm.
        b"hello".to_vec(),
        b"\0asm\x01\0\0\0".to_vec(),
        // What the engine doesn't have, or has with another type. JavaScript takes the second.
        module(r#"(import "kepler" "save_file" (func))"#, memory, "", ""),
        module(
            r#"(import "kepler" "mark" (func (param f64)))"#,
            memory,
            "",
            "",
        ),
        module(
            r#"(import "other" "mark" (func (param i32 i32)))"#,
            memory,
            "",
            "",
        ),
        module(r#"(import "kepler" "g" (global i32))"#, memory, "", ""),
        // Memory.
        module("", "", "", ""),
        module("", r#"(memory (export "memory") 256)"#, "", ""),
        module("", r#"(memory (export "memory") 257)"#, "", ""),
        module("", memory, "", r#"(data (i32.const 65535) "too long")"#),
        module("", memory, "", r#"(data (i32.const -1) "x")"#),
        // The engine's own names.
        module(
            "",
            memory,
            r#"(global (export "kepler:fuel") i32 (i32.const 0))"#,
            "",
        ),
        // Newer than WebAssembly 2.0, so one engine may have it and another not.
        body("(return_call 0)"),
        module("", r#"(memory (export "memory") i64 1)"#, "", ""),
        body("(result v128) (i32x4.relaxed_trunc_f32x4_s (v128.const i64x2 0 0))"),
        // Several floats at once, and several whole numbers.
        body("(drop (f64x2.add (v128.const i64x2 0 0) (v128.const i64x2 0 0)))"),
        body("(drop (f32x4.splat (f32.const nan)))"),
        body("(drop (i64x2.add (v128.const i64x2 0 0) (v128.const i64x2 0 0)))"),
        body("(result i32 i32) (i32.const 1) (i32.const 2)"),
    ];
    // Functions with several results. `$three` ends in three ways: at its end, with a `return` and
    // with a jump.
    let several = r#"
        (type $pair (func (param i32 i32) (result i32 i32)))
        (type $three (func (param i32) (result i32 i64 f64)))
        (type $last (func (result i64)))
        (table funcref (elem $three $last))
        (func $last (type $last) (i64.const 6))
        (func $three (type $three)
            (block $out
                (br_if $out (i32.eqz (local.get 0)))
                (if (i32.eq (local.get 0) (i32.const 1))
                    (then (return (i32.const 5) (i64.const 6) (f64.const 7))))
                (br 1 (i32.const 5) (i64.const 6) (f64.const 7)))
            (i32.const 5) (call_indirect (type $last) (i32.const 1)) (f64.const 7))
        (func $swap (type $pair) (local.get 1) (local.get 0))
        (func $check (param i32 i64 f64)
            (br_if 0 (i32.and (i32.and
                (i32.eq (local.get 0) (i32.const 5))
                (i64.eq (local.get 1) (i64.const 6)))
                (f64.eq (local.get 2) (f64.const 7))))
            (unreachable))
        (func $spin (param i32)
            (loop (br_if 0 (local.tee 0 (i32.sub (local.get 0) (i32.const 1))))))"#;
    // Often enough to run out of space for calls, if one way out doesn't give it back.
    let checks = "(local i32)
        (loop
            (call $check (call $three (i32.const 0)))
            (call $check (call $three (i32.const 1)))
            (call $check (call $three (i32.const 2)))
            (if (i32.ne (i32.sub (call $swap (i32.const 1) (i32.const 3))) (i32.const 2))
                (then (unreachable)))
            (br_if 0 (i32.lt_u
                (local.tee 0 (i32.add (local.get 0) (i32.const 1)))
                (i32.const 5000))))";
    scripts.push(described(several, checks));
    // All the fuel, and one more than that. `$three` takes 10 of it and pays for its last part at
    // the end, so the second script stops there. The rest is 5 for each round of `$spin`, and 4 here.
    for more in [
        "(i32.const 0) drop",
        "(i32.const 0) drop (i32.const 0) drop",
    ] {
        let rounds = (FUEL - 10 - 4 - 1) / 5;
        let code = format!(
            "{more} (call $spin (i32.const {rounds})) (call $three (i32.const 1)) drop drop drop"
        );
        scripts.push(described(several, &code));
    }
    // Results take space too.
    let many = format!(
        "(func $deep (result {}) (call $deep))",
        "v128 ".repeat(1000)
    );
    let code = format!("(call $deep) {}", "drop ".repeat(1000));
    scripts.push(described(&many, &code));
    // The bits of a NaN from the instructions that a Rust script without `std` can't ask for. The
    // odd NaN comes in as a parameter. A wrong result stops the script.
    let mut checks = String::new();
    for (ty, int, odd, nan) in [
        ("f64", "i64", "nan:0x4_0000_dead_beef", "0x7ff8000000000000"),
        ("f32", "i32", "nan:0x20_beef", "0x7fc00000"),
    ] {
        for (name, value) in [
            ("sqrt", "-1"),
            ("sqrt", odd),
            ("floor", odd),
            ("ceil", odd),
            ("trunc", odd),
            ("nearest", odd),
        ] {
            checks += &format!(
                "(if ({int}.ne ({int}.reinterpret_{ty} ({ty}.{name} (call ${ty} ({ty}.const {value}))))
                    ({int}.const {nan})) (then (unreachable)))"
            );
        }
    }
    let same = "(func $f64 (param f64) (result f64) (local.get 0))
        (func $f32 (param f32) (result f32) (local.get 0))";
    scripts.push(described(same, &checks));
    // Calls that never end, with little and with much in each. An engine whose own stack is full
    // before the limit gives another error. The numbers are all needed after the call.
    for (ty, start, count) in [
        ("i32", "(i32.const 7)", 0),
        ("i32", "(i32.const 7)", 1),
        ("f64", "(f64.const 7)", 12),
        ("i64", "(i64.const 7)", 100),
        ("f64", "(f64.const 7)", 1000),
        ("v128", "(v128.const i64x2 7 7)", 1000),
    ] {
        let each = |code: &dyn Fn(usize) -> String| (0..count).map(code).collect::<String>();
        let locals = format!("(local {})", format!("{ty} ").repeat(count));
        let set = each(&|n| format!("(local.set {n} {start})"));
        let read = each(&|n| format!("(local.get {n})"));
        let drop = "drop ".repeat(count * 2);
        // Once in locals and once as operands.
        let code = format!("{locals} {set} {read} (call $deep) {read} {drop}");
        let more = format!("(func $deep {code})");
        scripts.push(described(&more, "(call $deep)"));
    }
    // Its memory grows before the engine saves it, and again in a call. To go back, a fresh
    // instance has to grow by the difference.
    let grows = r#"(module
        (import "kepler" "declare" (func $declare (param i32 i32 i32)))
        (memory (export "memory") 1)
        (global (mut i32) (i32.const 1024))
        (data (i32.const 4096) "Grow")
        (func (export "kepler_abi_1"))
        (func (export "kepler_describe") (call $declare (i32.const 0) (i32.const 4096) (i32.const 4)))
        (func (export "kepler_run") (param i32 i32) (drop (memory.grow (i32.const 1))))
        (func (export "kepler_heap") (result i32)
            (drop (memory.grow (i32.const 1)))
            (i32.const 2048)))"#;
    scripts.push(wat::parse_str(grows).unwrap());
    // Code that names a global or a function which only exists after the engine added its own.
    for code in [
        "(global.set 9 (i32.const 5))",
        "(drop (call 9 (i32.const 5)))",
    ] {
        let mut bytes = module(
            "",
            memory,
            &"(global (mut i64) (i64.const 0))".repeat(9),
            &format!(
                "{} (func {code})",
                "(func (param i32) (result i32) (i32.const 0))".repeat(9)
            ),
        );
        // Now there is one less than the code says.
        let (from, to) = if code.contains("global") {
            (b"\x41\x05\x24\x09".to_vec(), b"\x41\x05\x24\x0a".to_vec())
        } else {
            (b"\x41\x05\x10\x09".to_vec(), b"\x41\x05\x10\x0e".to_vec())
        };
        let at = bytes.windows(4).position(|w| w == from).unwrap();
        bytes[at..at + 4].copy_from_slice(&to);
        scripts.push(bytes);
    }
    scripts
}

#[test]
fn a_browser_does_what_wasmtime_and_native_code_do() {
    let mut scripts = vec![
        build("kepler-example-combat"),
        build("kepler-test-mischief"),
    ];
    scripts.extend(odd_scripts());
    let browser = javascript("play", &files("web", &scripts));

    let engine = Engine::new();
    let mut loads = scripts.iter().map(|bytes| Script::wasm(&engine, bytes));
    let mut next = || loads.next().unwrap().unwrap();
    let mut wasmtime = play(&mut next(), &mut next(), Run::Wasm);
    let others: Vec<String> = loads.map(|mut script| loaded(&mut script)).collect();
    // The first of them is fine, and the others are not, except for eight.
    assert!(others[0].contains("Ok"), "{}", others[0]);
    let good = others.iter().filter(|line| line.contains("Ok")).count();
    assert_eq!(good, 8, "{others:#?}");
    let grows = others.iter().find(|line| line.contains("Grow")).unwrap();
    assert_eq!(grows.matches("Ok(Outcome").count(), 2, "{grows}");
    let long = others
        .iter()
        .filter(|line| line.contains("TooLong"))
        .count();
    assert_eq!(long, 1, "{others:#?}");
    let deep = others
        .iter()
        .filter(|line| line.contains("TooDeep"))
        .count();
    assert_eq!(deep, 7, "{others:#?}");
    wasmtime += &others.concat();
    same(&browser, &wasmtime);

    // Native code hangs or crashes with some scripts, so it leaves those out.
    let [mut combat, mut mischief] = [kepler_example_combat::SCRIPT, kepler_test_mischief::SCRIPT]
        .map(|script| Script::native(script).unwrap());
    let native = play(&mut combat, &mut mischief, Run::Native);
    let mut rest = wasmtime.lines();
    for line in native.lines() {
        assert!(rest.any(|other| other == line), "only native code: {line}");
    }
    assert!(native.lines().count() > 3000);
}

/// The ticks that `run.mjs` plays.
const TICKS: u32 = 3000;

#[test]
fn systems_give_the_same_hashes_natively_in_wasmtime_and_in_a_browser() {
    let scripts = [
        build("kepler-example-motion"),
        build("kepler-test-mischief"),
    ];
    let browser = javascript("systems", &files("systems", &scripts));

    let engine = Engine::new();
    let [mut motion, mut mischief] =
        [&scripts[0], &scripts[1]].map(|bytes| Script::wasm(&engine, bytes).unwrap());
    let wasmtime = systems(&mut motion, &mut mischief, TICKS);
    same(&browser, &wasmtime);

    let [mut motion, mut mischief] = [kepler_example_motion::SCRIPT, kepler_test_mischief::SCRIPT]
        .map(|script| Script::native(script).unwrap());
    let native = systems(&mut motion, &mut mischief, TICKS);
    same(&native, &wasmtime);

    // Entities came and went, and no system failed.
    let ticks: Vec<&str> = native.lines().filter(|l| l.starts_with("tick")).collect();
    assert_eq!(ticks.len(), TICKS as usize, "{native}");
    assert!(ticks.iter().all(|l| l.ends_with("5 entities")), "{native}");
    assert!(native.contains("tick 2999"));
    // `Move` moved the first entity by its velocity `[1, 0]` for one step of 1/60 s. No player
    // pushes in tick 0.
    let at = format!("first at: {:?}", Some(vec![1.0_f64 / 60.0, 0.0]));
    assert!(native.lines().any(|l| l == at), "{native}");
    // `Countdown` replaced all five: their timers end within 2 s, and 3000 ticks are 50 s.
    assert!(native.lines().any(|l| l == "first alive: 0"), "{native}");
    // Each failure names its system, says why and changes nothing.
    for (name, why) in [
        ("SystemPanics", "panicked"),
        ("SystemNan", "NaN"),
        (
            "SystemUndeclared",
            "`countdown.timer`, which it doesn't declare",
        ),
        (
            "SystemReadOnly",
            "writes `motion.velocity`, which it declares only in `READS`",
        ),
    ] {
        let line = native.lines().find(|l| l.starts_with(name)).unwrap();
        assert!(line.contains(&format!("Err(\"{name}: ")), "{line}");
        assert!(line.contains(why), "{line}");
        assert!(line.ends_with("unchanged: true"), "{line}");
    }
    // Each answer came back whole. The fake space of the test engine gives them.
    let answers = [
        5.0, 2.0, 3.0, 0.0, 0.0, 0.0, 1.0, // pose of 5
        -6.0, 0.5, 0.0, // velocity of 6
        4.0, 10.0, 8.0, // sphere, box and cone
        7.0, 3.0, 1.0, 2.0, 3.0, 0.0, 0.0, 1.0, // one hit
        1.0, 0.0, // 1 sees 2, 2 doesn't see 1
    ];
    let sets = [
        3.0, 1.5, -2.0, 0.25, 0.0, 0.6, 0.0, 0.8, // pose of 3
        4.0, -1.0, 0.0, 9.5, // velocity of 4
        4.0, 0.5, -3.0, 0.0, // spin of 4
    ];
    let line = format!("SystemAsks: Ok(()), answers: {answers:?}, sets: {sets:?}");
    assert!(native.lines().any(|l| l == line), "{native}");
    // Each answer from UGAS came back whole. The fake UGAS of the test engine gives them.
    let played = [
        11.0,
        -6.0,
        10.0,
        1.0, // attribute, base, tag count, has tag
        9.0,
        -1.0,
        3.0, // the handle of one applied, one refused, removed
        1.0,
        1.0,
        0.0, // granted, revoked, none to revoke
        6.0,
        1.0,
        0.0,
        1.0, // regions left, kept out, not let in, let in
        1.0,
        0.0, // an ability started on one target, not on another
        1.0,
        0.0, // an attribute the entity has, and one it lacks
        1.0,
        -1.0,
        2.0, // player 1 controls one entity, nobody the next, player 2 a later generation
        5.0,
        1.0,
        7.0,
        0.0,
        4294967299.0,
        2.0, // all that players control, the lowest number first
    ];
    let line = format!("SystemPlays: Ok(()), answers: {played:?}");
    assert!(native.lines().any(|l| l == line), "{native}");
    let line = native
        .lines()
        .find(|l| l.starts_with("SystemPlaysUnknown: "));
    let line = line.unwrap_or_else(|| panic!("{native}"));
    assert!(line.contains("the game has no effect `Nothing`"), "{line}");
    assert!(line.ends_with(&format!("answers: {played:?}")), "{line}");
}

/// As many as `run.mjs` asks for.
const WARM_TICKS: u32 = 40;

/// The example of #943 with real UGAS: `Warm` of the runtime's drift block warms each slow body
/// near the origin. `Twice`, the example of #975, warms it twice and removes one by its handle.
/// `Strike`, the example of #1001, tries an ability with a range and a cooldown on each other body.
/// Then the example of #976 with the runtime's regions too: `Shun` takes a body that a region
/// warmed out of the regions, and keeps it out.
#[test]
fn warm_and_shun_give_the_same_hashes_natively_in_wasmtime_and_in_a_browser() {
    let drift = build("kepler-runtime-test-drift");
    let browser = javascript("warm", &files("warm", std::slice::from_ref(&drift)));

    let mut script = Script::wasm(&Engine::new(), &drift).unwrap();
    let wasmtime = warm(&mut script, WARM_TICKS) + &shun(&mut script, WARM_TICKS);
    same(&browser, &wasmtime);

    let mut script = Script::native(kepler_runtime_test_drift::SCRIPT).unwrap();
    let native = warm(&mut script, WARM_TICKS) + &shun(&mut script, WARM_TICKS);
    same(&native, &wasmtime);

    for system in ["Warm", "Twice", "Strike"] {
        let ticks = native
            .lines()
            .filter(|l| l.starts_with(&format!("{system} tick")));
        assert_eq!(
            ticks.count(),
            WARM_TICKS as usize,
            "no system failed: {native}"
        );
        // Warmed once, not at the threshold, too far away. `Twice` removed one of its two by
        // handle, and left the other.
        let speeds = match system {
            // The first struck the second once, in range, and its cooldown held back the rest;
            // the system warmed the striker at that one start. The second may not strike, and the
            // third is out of range.
            "Strike" => "Strike speeds: [Some(2.0), Some(2.5), Some(1.0)], effects: [2, 1, 0]",
            _ => &format!("{system} speeds: [Some(2.0), Some(1.5), Some(1.0)], effects: [1, 0, 0]"),
        };
        assert!(native.lines().any(|l| l == speeds), "{native}");
    }
    let ticks = native.lines().filter(|l| l.starts_with("Shun tick"));
    assert_eq!(
        ticks.count(),
        WARM_TICKS as usize,
        "no system failed: {native}"
    );
    // Shunned, in a region too far away for `Shun`, in no region.
    let speeds = "Shun speeds: [Some(1.0), Some(2.0), Some(1.0)]";
    assert!(native.lines().any(|l| l == speeds), "{native}");
    assert!(
        native.lines().any(|l| l == "Shun inside: [[], [1]]"),
        "{native}"
    );
}

/// `cargo test --release -p kepler-sdk --test web -- --ignored --nocapture`
#[test]
#[ignore = "it measures, and checks nothing"]
fn time_in_a_browser() {
    let scripts = [
        build("kepler-example-combat"),
        build("kepler-test-mischief"),
    ];
    println!("{}", javascript("time", &files("time", &scripts)));
}
