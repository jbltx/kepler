//! Each entry does one thing that a script should not do, or uses a part that the example doesn't.

// For `resets_memory` and `links_std`, which only a test sets.
#![allow(unexpected_cfgs)]
#![no_std]

use core::{
    hint::black_box,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};

use kepler_sdk::alloc::collections::BTreeMap;
use kepler_sdk::{
    Capture, ExecCalc, Execution, Run, Script, State, Task, Wake,
    abi::{Action, Declare, Entry, Host, Operation, Reason},
    math, on_application,
    prelude::*,
    state,
};

/// A script that gets `std` back. It must not build, which a test checks.
#[cfg(links_std)]
extern crate std;

/// A calculation that reads `X` from its source.
macro_rules! calculation {
    ($name:ident, $calc:ident, $body:block) => {
        struct $name;
        impl ExecCalc for $name {
            const SOURCE: &'static [Capture] = &[on_application("X")];
            const PREDICTABLE: bool = false;
            fn execute($calc: &mut Execution) $body
        }
    };
}

// All of these first change something, to show that a failed call doesn't.
calculation!(Nan, calc, {
    let x = calc.random() * 0.0;
    calc.add("Health", 1.0);
    calc.add("Health", x * f64::NAN);
});
calculation!(Undeclared, calc, {
    calc.random();
    let y = calc.source("Y");
    calc.add("Health", y);
});
calculation!(WrongSide, calc, {
    let x = calc.target("X");
    calc.add("Health", x);
});
calculation!(Panics, calc, {
    calc.random();
    let empty: Vec<u32> = vec![];
    let at = calc.source("X") as usize;
    calc.add("Health", empty[at].into());
});
calculation!(BadRange, calc, {
    calc.random_int(5, 5);
});
calculation!(EveryOperation, calc, {
    calc.set("Health", 1.0);
    let roll = calc.random_int(-3, 1 << 31);
    calc.multiply("Health", roll.into());
    calc.add_post("Health", f64::INFINITY);
    calc.set_tag("Hit.Odd");
});
calculation!(Counts, calc, {
    static CALLS: AtomicU32 = AtomicU32::new(0);
    let before = CALLS.fetch_add(1, Relaxed);
    calc.add("Health", before.into());
});
// A message that panics while it is written.
calculation!(PanicsTwice, calc, {
    struct Bad;
    impl core::fmt::Display for Bad {
        fn fmt(&self, _: &mut core::fmt::Formatter) -> core::fmt::Result {
            panic!("again")
        }
    }
    calc.random();
    panic!("{Bad}");
});
// The functions that wasm calculates and native code has an instruction for.
calculation!(Exact, calc, {
    for _ in 0..200 {
        let x = calc.random() * 1000.0 - 100.0;
        calc.add("Sqrt", math::sqrt(math::max(x, 0.0)));
        calc.add(
            "Sqrt",
            math::sqrt(math::max(x, 0.0) * f64::MIN_POSITIVE / 1e6),
        );
        calc.add("Floor", math::floor(x));
        calc.add("Ceil", math::ceil(x));
        calc.add("Trunc", math::trunc(x));
    }
});
calculation!(Endless, calc, {
    loop {
        calc.random();
    }
});
calculation!(Recursion, calc, {
    fn deeper(x: f64) -> f64 {
        if x < 0.0 { x } else { deeper(x + 1.0) + x }
    }
    let x = calc.source("X");
    calc.add("Health", deeper(x));
});
// Hands over `X` names of 1000 bytes, or empty ones if `X` is negative.
calculation!(Marks, calc, {
    let x = calc.source("X");
    let tag = "x".repeat(if x < 0.0 { 0 } else { 1000 });
    for _ in 0..x.abs() as u32 {
        calc.set_tag(&tag);
    }
});
calculation!(Changes, calc, {
    let attribute = "x".repeat(1000);
    for _ in 0..calc.source("X") as u32 {
        calc.add(&attribute, 1.0);
    }
});
// The limit comes before the check of the number.
calculation!(LongNan, calc, {
    calc.add(&"x".repeat(calc.source("X") as usize), f64::NAN);
});
calculation!(LongName, calc, {
    let y = calc.source(&"x".repeat(calc.source("X") as usize));
    calc.add("Health", y);
});
calculation!(LongPanic, calc, {
    panic!("{}", "x".repeat(calc.source("X") as usize));
});
// `X` rounds, so that a test can find where the fuel ends.
calculation!(Rounds, calc, {
    let mut sum = 0.0;
    for _ in 0..calc.source("X") as u32 {
        sum += calc.source("X");
    }
    calc.add("Health", sum);
});
// Uses `X` bytes of memory, and says what is in there before.
calculation!(Memory, calc, {
    let zeros = vec![0u8; calc.source("X") as usize];
    let used: Vec<u8> = zeros.iter().map(|x| x + 1).collect();
    let sum = |bytes: &[u8]| bytes.iter().map(|&x| f64::from(x)).sum();
    calc.add("Zeros", sum(&zeros));
    calc.add("Ones", sum(&used));
});
// Leaves something at the end of the memory, and says what was there and how much memory it has.
#[cfg(target_arch = "wasm32")]
calculation!(Leftovers, calc, {
    let pages = core::arch::wasm32::memory_size(0);
    let last = ((pages << 16) - 1) as *mut u8;
    // SAFETY: the address is in the memory, and nothing in this call uses it.
    let before = unsafe { last.read_volatile() };
    unsafe { last.write_volatile(1) };
    calc.add("Byte", before.into());
    calc.add("Pages", pages as f64);
});
// `X` calls inside each other. The addition comes after the call, so it can't become a loop.
calculation!(Depth, calc, {
    fn down(x: f64) -> f64 {
        if x <= 0.0 { 0.0 } else { down(x - 1.0) + x }
    }
    let x = calc.source("X");
    calc.add("Health", down(x));
});
// The same with a lot in each call.
calculation!(WideDepth, calc, {
    fn down(x: f64) -> f64 {
        if x <= 0.0 {
            return 0.0;
        }
        let many: [f64; 12] = core::array::from_fn(|i| black_box(x + i as f64));
        let inner = down(x - 1.0);
        many.iter().fold(inner, |sum, one| sum * 0.5 + one)
    }
    let x = calc.source("X");
    calc.add("Health", down(x));
});
// Numbers and memory, without the engine: for the time that the counting takes.
calculation!(Work, calc, {
    let mut cells = [1.0f64; 64];
    let mut hash = 7u32;
    for _ in 0..calc.source("X") as u32 {
        hash = (hash ^ (hash >> 13)).wrapping_mul(1_274_126_177);
        let at = (hash >> 26) as usize;
        let next = cells[at] * 0.7 + cells[(at + 1) % 64] * 0.2 + f64::from(hash) / 4_294_967_296.0;
        cells[at] = if next < 9.0 { next } else { math::sqrt(next) };
    }
    calc.add("Health", cells.iter().sum());
});
// Each round is a few instructions and clears `X` bytes.
calculation!(Fills, calc, {
    let mut bytes = vec![1u8; calc.source("X") as usize];
    loop {
        black_box(&mut bytes).fill(0);
    }
});
// The bits of a NaN from the instructions that `core` has, and its sign. Wasm leaves them open.
// `web.rs` has the other instructions.
#[cfg(target_arch = "wasm32")]
calculation!(NanBits, calc, {
    let zero = black_box(calc.source("X") * 0.0);
    let odd = black_box(f64::from_bits(0xfff4_0000_dead_beef));
    let odd32 = black_box(f32::from_bits(0xffa0_beef));
    let infinite = black_box(f64::INFINITY);
    let nan = zero / zero;
    let wide = [
        nan,
        infinite - infinite,
        infinite * zero,
        odd + 1.0,
        1.0 - odd,
        odd * odd,
        f64::from(odd32),
        -nan,
        nan.abs(),
        1f64.copysign(nan),
        // Copies aren't calculations, so they keep their bits.
        odd,
    ];
    for value in wide {
        let bits = value.to_bits();
        calc.add("High", ((bits >> 32) as u32).into());
        calc.add("Low", (bits as u32).into());
    }
    let zero = zero as f32;
    let small = [
        zero / zero,
        odd32 + 1.0,
        1.0 - odd32,
        odd32 * 2.0,
        odd as f32,
        1f32.copysign(zero / zero),
        odd32,
    ];
    for value in small {
        calc.add("Small", value.to_bits().into());
    }
});
// Reads outside its memory.
#[cfg(target_arch = "wasm32")]
calculation!(Outside, calc, {
    let far = (core::arch::wasm32::memory_size(0) << 16) as *const u8;
    // SAFETY: wasm stops the script here, which is what the tests want to see.
    let byte = unsafe { far.read_volatile() };
    calc.add("Health", byte.into());
});
// Asks for `X` more pages, twice.
#[cfg(target_arch = "wasm32")]
calculation!(Grows, calc, {
    for _ in 0..2 {
        let pages = calc.source("X") as usize;
        let before = core::arch::wasm32::memory_grow(0, pages);
        calc.add("Pages", (before as i32).into());
    }
});
// Keys a map by where its values are. No lint sees it, but their order is the order of the heap.
calculation!(Addresses, calc, {
    let values: Vec<Box<f64>> = (0..3)
        .map(|i| Box::new(calc.source("X") + f64::from(i)))
        .collect();
    let by_address: BTreeMap<*const f64, f64> =
        values.iter().map(|v| (&raw const **v, **v)).collect();
    for value in by_address.values() {
        calc.add("Health", *value);
    }
});
// Native code can't do these.
#[cfg(not(target_arch = "wasm32"))]
calculation!(Leftovers, _calc, {});
#[cfg(not(target_arch = "wasm32"))]
calculation!(NanBits, _calc, {});
#[cfg(not(target_arch = "wasm32"))]
calculation!(Outside, _calc, {});
#[cfg(not(target_arch = "wasm32"))]
calculation!(Grows, _calc, {});

state! {
    /// Each kind of state.
    struct Busy {
        steps: u32,
        log: Vec<String>,
        last: Option<f64>,
        small: i8,
        on: bool,
        ratio: f32,
    }
}

impl Task for Busy {
    const WAKES: &'static [Wake] = &[
        Wake::Event("Event.Hit"),
        Wake::Tag("State.Stunned"),
        Wake::Attribute("Mana"),
        Wake::Tag("State.Wet"),
        Wake::Attribute("Health"),
    ];

    fn start(run: &mut Run) -> Self {
        run.wake_after(9.0);
        run.wake_after(run.number("delay"));
        run.apply_effect_to_owner("GE_Aura");
        Self {
            steps: 0,
            log: vec![run.text("name")],
            last: None,
            small: -7,
            on: true,
            ratio: 0.1,
        }
    }

    fn wake(&mut self, wake: Wake, run: &mut Run) {
        self.steps += 1;
        self.on = !self.on;
        self.last = Some(run.attribute("Health") / run.attribute("Mana"));
        let tags = (run.has_tag("State.Wet"), run.has_tag("State.Stunned"));
        self.log.push(format!("{wake:?} {tags:?}"));
        run.apply_effect_to_target("GE_Spark");
    }

    fn timer(&mut self, run: &mut Run) {
        self.log.push(format!(
            "timer {} {:?} {} {} {}",
            self.steps, self.last, self.small, self.on, self.ratio
        ));
        // Ending wins over the timer.
        run.wake_after(1.0);
        run.complete();
    }

    fn end(&mut self, cancelled: bool, run: &mut Run) {
        run.remove_effect_from_owner("GE_Aura");
        for line in &self.log {
            run.apply_effect_to_owner(line);
        }
        run.apply_effect_to_owner(if cancelled { "cancelled" } else { "done" });
    }
}

state! {
    struct NanTask { value: f64, mode: String }
}

impl Task for NanTask {
    const WAKES: &'static [Wake] = &[Wake::Attribute("Mana")];

    fn start(run: &mut Run) -> Self {
        let mode = run.text("mode");
        let mut task = Self { value: 1.0, mode };
        match task.mode.as_str() {
            "state" => task.value = f64::NAN,
            "timer" => run.wake_after(f64::NAN),
            "past" => run.wake_after(-1.0),
            "attribute" => task.value = run.attribute("Health"),
            "tag" => task.value = f64::from(u8::from(run.has_tag("State.Wet"))),
            "number" => task.value = run.number("mode"),
            _ => {}
        }
        task
    }
}

state! {
    struct Heavy { bytes: String }
}

/// Does one thing `count` times.
impl Task for Heavy {
    fn start(run: &mut Run) -> Self {
        let count = run.number("count") as usize;
        let name = "x".repeat(1000);
        let mut bytes = String::new();
        match run.text("what").as_str() {
            "effects" => (0..count).for_each(|_| run.apply_effect_to_owner(&name)),
            "numbers" => (0..count).for_each(|_| _ = run.number("count")),
            "texts" => (0..count).for_each(|_| _ = run.text("long")),
            _ => bytes = "x".repeat(count),
        }
        Self { bytes }
    }
}

/// Another layout of the same task, as after an edit.
struct Edited(u8);

impl State for Edited {
    fn write(&self, out: &mut kepler_sdk::Writer) {
        self.0.write(out);
    }
    fn read(input: &mut kepler_sdk::Reader) -> Self {
        Self(u8::read(input))
    }
}

impl Task for Edited {
    fn start(_: &mut Run) -> Self {
        Self(1)
    }
}

/// Safe code that resets the memory while it holds some. It must not build, which a test checks.
#[cfg(resets_memory)]
pub fn resets_memory() -> [Vec<u8>; 2] {
    use kepler_sdk::wasm::{Bump, run};

    static MEMORY: Bump = Bump::new();
    let first = vec![1];
    run(SCRIPT, &MEMORY, 0, 0);
    [first, vec![2]]
}

/// Calls the interface itself, as the SDK never does: twice, or in another order. The first value is
/// the plan. Each of its digits is a call, and the last digit comes first.
fn raw(_cause: u32, host: &dyn Host) {
    // A calculation gives back tags, and a task effects.
    let log = |text: &str| {
        host.mark(text);
        host.act(Action::ApplyEffectToOwner, text);
    };
    let mut plan = host.value(0) as u32;
    while plan > 0 {
        match plan % 16 {
            1 => log(&String::from_utf8(host.state()).unwrap()),
            2 => log(&host.text("name")),
            3 => log(&host.number("count").to_string()),
            4 => host.save(b"new"),
            5 => host.save(b""),
            6 => log(&host.value(1).to_string()),
            7 => log(&host.has_tag(0).to_string()),
            8 => log(&host.random().to_string()),
            9 => log(&host.random_int(0, 100).to_string()),
            10 => host.change(Operation::Add, "Health", 1.0),
            11 => host.wake_after(host.value(1)),
            12 => host.declare(Declare::Task, "late"),
            13 => host.save(&host.state()),
            14 => (0..host.value(1) as u32).for_each(|_| _ = host.state()),
            _ => host.fail(Reason::BadState, ""),
        }
        plan /= 16;
    }
}

const RAW_CALCULATION: Entry = Entry {
    name: "RawCalculation",
    describe: |name, host| {
        host.declare(Declare::Calculation, name);
        host.declare(Declare::SourceOnExecution, "Plan");
        host.declare(Declare::SourceOnExecution, "Count");
    },
    run: raw,
};

const RAW_TASK: Entry = Entry {
    name: "RawTask",
    describe: |name, host| {
        host.declare(Declare::Task, name);
        host.declare(Declare::WakeOnAttribute, "Plan");
        host.declare(Declare::WakeOnAttribute, "Count");
        host.declare(Declare::WakeOnTag, "State.Wet");
    },
    run: raw,
};

/// A system that first changes the world, to show that a failed one doesn't, then does `$body`.
macro_rules! system {
    ($name:ident, $tick:ident, $body:block) => {
        struct $name;
        impl kepler_sdk::System for $name {
            const READS: &'static [kepler_sdk::Access] =
                &[kepler_sdk::component("motion.velocity")];
            const WRITES: &'static [kepler_sdk::Access] =
                &[kepler_sdk::component("motion.position")];
            fn run($tick: &mut kepler_sdk::Tick) {
                $tick.random();
                let new = $tick.spawn();
                $tick.set("motion.position", new, &[1.0, 2.0]);
                for entity in $tick.entities("motion.position") {
                    $tick.set("motion.position", entity, &[9.0, 9.0]);
                }
                $body
            }
        }
    };
}

system!(SystemPanics, tick, {
    let empty: Vec<u32> = vec![];
    black_box(empty[tick.entities("motion.position").len()]);
});
system!(SystemNan, tick, {
    let nan = tick.random() * f64::NAN;
    tick.set("motion.position", 0, &[nan, 0.0]);
});
system!(SystemUndeclared, tick, {
    black_box(tick.entities("countdown.timer"));
});
system!(SystemReadOnly, tick, {
    for entity in tick.entities("motion.velocity") {
        tick.set("motion.velocity", entity, &[0.0, 0.0]);
    }
});

/// Asks each question about bodies and space, and writes the answers, in order, to `asked.answers`.
/// Then sets the pose of entity 3 and the velocity of entity 4.
struct SystemAsks;
impl kepler_sdk::System for SystemAsks {
    const READS: &'static [kepler_sdk::Access] = &[];
    const WRITES: &'static [kepler_sdk::Access] = &[kepler_sdk::resource("asked.answers")];
    fn run(tick: &mut kepler_sdk::Tick) {
        let mut answers = vec![];
        let pose = tick.pose(5);
        answers.extend(pose.position);
        answers.extend(pose.rotation);
        answers.extend(tick.velocity(6));
        let mut found = tick.overlap_sphere([0.0; 3], 1.0);
        found.extend(tick.overlap_box([0.0; 3], [1.0; 3], [0.0, 0.0, 0.0, 1.0]));
        found.extend(tick.overlap_cone([0.0; 3], [1.0, 0.0, 0.0], 2.0, 0.5));
        answers.extend(found.iter().map(|e| *e as f64));
        for hit in tick.cast_ray([1.0, 2.0, 3.0], [0.0, 0.0, -4.0]) {
            answers.push(hit.entity as f64);
            answers.push(hit.distance);
            answers.extend(hit.point);
            answers.extend(hit.normal);
        }
        answers.push(f64::from(u8::from(tick.sees(1, 2))));
        answers.push(f64::from(u8::from(tick.sees(2, 1))));
        tick.set_resource("asked.answers", &answers);
        let pose = kepler_sdk::Pose {
            position: [1.5, -2.0, 0.25],
            rotation: [0.0, 0.6, 0.0, 0.8],
        };
        tick.set_pose(3, pose);
        tick.set_velocity(4, [-1.0, 0.0, 9.5]);
        tick.set_angular_velocity(4, [0.5, -3.0, 0.0]);
    }
}

/// Reads and changes attributes, tags and effects, reads who controls two entities, and writes the
/// answers, in order, to `played.answers`.
struct SystemPlays;
impl kepler_sdk::System for SystemPlays {
    const READS: &'static [kepler_sdk::Access] = &[];
    const WRITES: &'static [kepler_sdk::Access] = &[kepler_sdk::resource("played.answers")];
    fn run(tick: &mut kepler_sdk::Tick) {
        let yes = |b: bool| f64::from(u8::from(b));
        let mut answers = vec![
            tick.attribute(5, "Health"),
            tick.base_attribute(5, "Health"),
            tick.tag_count(5, "State") as f64,
            yes(tick.has_tag(5, "State")),
        ];
        let handle = tick.apply_effect(5, "Burn");
        answers.push(handle.map_or(-1.0, |h| h as f64));
        answers.push(tick.apply_effect(5, "Burns").map_or(-1.0, |h| h as f64));
        if let Some(handle) = handle {
            tick.remove_effect_by_handle(5, handle);
        }
        answers.push(tick.remove_effect(5, "Burn") as f64);
        answers.push(yes(tick.grant_tag(6, "Cold")));
        answers.push(yes(tick.revoke_tag(5, "Cold")));
        answers.push(yes(tick.revoke_tag(6, "Cold")));
        answers.push(tick.leave_regions(5) as f64);
        answers.push(yes(tick.keep_out_of_regions(5, true)));
        answers.push(yes(tick.keep_out_of_regions(5, false)));
        answers.push(yes(tick.keep_out_of_regions(6, false)));
        answers.push(yes(tick.try_ability(5, "Strike", 6)));
        answers.push(yes(tick.try_ability(5, "Strike", 7)));
        answers.push(yes(tick.has_attribute(5, "Health")));
        answers.push(yes(tick.has_attribute(5, "Speed")));
        // How many players control an entity, whether by the lowest number first, whether
        // `player_of` finds each, and the player of an entity that no world has.
        let listed = tick.controlled();
        answers.push(listed.len() as f64);
        answers.push(yes(listed.windows(2).all(|w| w[0].0 < w[1].0)));
        answers.push(yes(listed
            .iter()
            .all(|(e, p)| tick.player_of(*e) == Some(*p))));
        answers.push(tick.player_of(u64::MAX).map_or(-1.0, f64::from));
        tick.set_resource("played.answers", &answers);
    }
}

/// Writes, then names an effect that the game lacks.
struct SystemPlaysUnknown;
impl kepler_sdk::System for SystemPlaysUnknown {
    const READS: &'static [kepler_sdk::Access] = &[];
    const WRITES: &'static [kepler_sdk::Access] = &[kepler_sdk::resource("played.answers")];
    fn run(tick: &mut kepler_sdk::Tick) {
        tick.set_resource("played.answers", &[]);
        tick.apply_effect(5, "Nothing");
    }
}

/// Written by hand, because `script!` has no way to list the raw entries.
pub const SCRIPT: Script = Script {
    entries: &[
        Entry::calculation::<Nan>("Nan"),
        Entry::calculation::<Undeclared>("Undeclared"),
        Entry::calculation::<WrongSide>("WrongSide"),
        Entry::calculation::<Panics>("Panics"),
        Entry::calculation::<BadRange>("BadRange"),
        Entry::calculation::<EveryOperation>("EveryOperation"),
        Entry::calculation::<Counts>("Counts"),
        Entry::calculation::<PanicsTwice>("PanicsTwice"),
        Entry::calculation::<Exact>("Exact"),
        Entry::calculation::<Endless>("Endless"),
        Entry::calculation::<Recursion>("Recursion"),
        Entry::calculation::<Marks>("Marks"),
        Entry::calculation::<Changes>("Changes"),
        Entry::calculation::<LongNan>("LongNan"),
        Entry::calculation::<LongName>("LongName"),
        Entry::calculation::<LongPanic>("LongPanic"),
        Entry::calculation::<Rounds>("Rounds"),
        Entry::calculation::<Memory>("Memory"),
        Entry::calculation::<Leftovers>("Leftovers"),
        Entry::calculation::<Depth>("Depth"),
        Entry::calculation::<WideDepth>("WideDepth"),
        Entry::calculation::<Work>("Work"),
        Entry::calculation::<Fills>("Fills"),
        Entry::calculation::<NanBits>("NanBits"),
        Entry::calculation::<Outside>("Outside"),
        Entry::calculation::<Grows>("Grows"),
        Entry::calculation::<Addresses>("Addresses"),
        Entry::task::<Busy>("Busy"),
        Entry::task::<NanTask>("NanTask"),
        Entry::task::<Heavy>("Heavy"),
        Entry::task::<Edited>("Edited"),
        RAW_CALCULATION,
        RAW_TASK,
        Entry::system::<SystemPanics>("SystemPanics"),
        Entry::system::<SystemNan>("SystemNan"),
        Entry::system::<SystemUndeclared>("SystemUndeclared"),
        Entry::system::<SystemReadOnly>("SystemReadOnly"),
        Entry::system::<SystemAsks>("SystemAsks"),
        Entry::system::<SystemPlays>("SystemPlays"),
        Entry::system::<SystemPlaysUnknown>("SystemPlaysUnknown"),
    ],
};

kepler_sdk::script!(@exports);
