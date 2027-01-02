//! The soak gate: a server and two clients play the test game's won round again and again through
//! `kepler-netsim` at 150 ms there and back with 2% loss, for the ticks of 30 minutes at 60 a
//! second, as fast as the machine allows. A counting allocator measures the live heap and the
//! allocations per tick. After a warm-up, neither may grow: a leak, or work per tick that rises,
//! slows a server down over hours (#812).
//!
//! Everything is counted, nothing is timed, so a busy machine can't turn it red. The limits live
//! in `gates/baselines/soak.json`, which may only get stricter.
//!
//! It takes minutes in a debug build, so the tests skip it. `cargo xtask soak` runs it in a build
//! for speed, as part of `cargo xtask gate`.

use kepler_client::{Config, Predictor};
use kepler_netsim::{Chance, Impairments, Network, Side};
use kepler_replay::Header;
use kepler_server::{Host, Note, Player, Time};
use kepler_testgame::{Input as Action, Outcome, SEED, Script, Step, Toy, round as steps};
use serde_json::Value;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    collections::BTreeMap,
};

/// Counts what each thread allocates. A sample's own soak may include this file by its path for
/// the same counts, so the allocator stays in the one file that the rules allow it in. Counting
/// per thread keeps a soak's numbers apart from the other tests that run beside it.
pub struct Counting;

/// What the calling thread has allocated so far.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Heap {
    /// The bytes it holds. A thread can free what another allocated, so this may go below 0.
    pub live: i64,
    pub allocations: u64,
    pub allocated: u64,
}

// Constant thread locals without a destructor: reading one never allocates.
thread_local! {
    static LIVE: Cell<i64> = const { Cell::new(0) };
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
    static ALLOCATED: Cell<u64> = const { Cell::new(0) };
}

/// The counters of the calling thread.
pub fn heap() -> Heap {
    Heap {
        live: LIVE.with(Cell::get),
        allocations: ALLOCATIONS.with(Cell::get),
        allocated: ALLOCATED.with(Cell::get),
    }
}

fn count(size: usize) {
    // `try_with`: a thread that ends still allocates and frees after its locals are gone.
    let _ = LIVE.try_with(|c| c.set(c.get().wrapping_add(size as i64)));
    let _ = ALLOCATIONS.try_with(|c| c.set(c.get().wrapping_add(1)));
    let _ = ALLOCATED.try_with(|c| c.set(c.get().wrapping_add(size as u64)));
}

fn free(size: usize) {
    let _ = LIVE.try_with(|c| c.set(c.get().wrapping_sub(size as i64)));
}

// SAFETY: `System` does all the work.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: the caller keeps the rules of `alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: the caller keeps the rules of `alloc_zeroed`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        free(layout.size());
        count(size);
        // SAFETY: the caller keeps the rules of `realloc`.
        unsafe { System.realloc(at, layout, size) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        free(layout.size());
        // SAFETY: the caller keeps the rules of `dealloc`.
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

pub const LIMITS: &str = include_str!("../../../../gates/baselines/soak.json");
/// 30 minutes at 60 ticks a second.
const TICKS: u64 = 30 * 60 * 60;
/// Fewer ticks, for a quick look by hand. `cargo xtask soak` takes it away.
const TICKS_VAR: &str = "KEPLER_SOAK_TICKS";
const TICK: Time = 16_667;
/// Ticks before the first round starts, so that both clients joined and have a snapshot.
const WAIT: u64 = 60;
const HEADER: Header = Header {
    build: 0,
    content: 0,
    scripts: 0,
    seed: SEED,
};

/// The round's inputs, by the number of ticks that ran before them, and the round's length.
fn script() -> (BTreeMap<u64, Vec<Action>>, u64) {
    let mut script: BTreeMap<u64, Vec<Action>> = BTreeMap::new();
    let mut tick = 0;
    for step in steps(Script::Won) {
        match step {
            Step::Inputs(inputs) => script.entry(tick).or_default().extend(inputs),
            Step::Ticks(ticks) => tick += ticks,
            Step::Observe(_) => {}
        }
    }
    // A pause after the win, then a restart starts the next round.
    let length = tick + 120;
    script.entry(length - 1).or_default().push(Action::Restart);
    (script, length)
}

struct Seat {
    network: Network,
    player: Player,
    predictor: Predictor<Toy>,
}

impl Seat {
    fn new(host: &mut Host<Toy>, seed: u64) -> Self {
        let link = Impairments {
            delay: 75_000,
            jitter: 5_000,
            loss: Chance::percent(2),
            duplicate: Chance::percent(1),
            reorder: Chance::percent(1),
            reorder_hold: 20_000,
            ..Impairments::NONE
        };
        let mut network = Network::symmetric(seed, link);
        let player = host.connect();
        let mut predictor = Predictor::new(Toy::new(SEED), Config::DEFAULT);
        predictor
            .join(&mut network.endpoint(Side::B), 0)
            .expect("a hello");
        Seat {
            network,
            player,
            predictor,
        }
    }
}

/// The counters at one moment. A sample's soak that includes this file fills them itself.
#[derive(Clone, Copy, Debug, Default)]
pub struct Counters {
    pub live: i64,
    pub allocations: u64,
    pub allocated: u64,
    pub packets: u64,
}

impl Counters {
    fn now(seats: &[Seat]) -> Self {
        let packets = seats
            .iter()
            .map(|s| s.network.stats(Side::A).sent + s.network.stats(Side::B).sent)
            .sum();
        let heap = heap();
        Counters {
            live: heap.live,
            allocations: heap.allocations,
            allocated: heap.allocated,
            packets,
        }
    }
}

/// What one stretch of whole rounds cost, per tick.
#[derive(Clone, Copy, Debug)]
struct PerTick {
    allocations: f64,
    allocated: f64,
    packets: f64,
}

impl PerTick {
    fn between(start: Counters, end: Counters, ticks: u64) -> Self {
        let per = |a: u64, b: u64| (b - a) as f64 / ticks as f64;
        PerTick {
            allocations: per(start.allocations, end.allocations),
            allocated: per(start.allocated, end.allocated),
            packets: per(start.packets, end.packets),
        }
    }
}

/// What a run did, besides its counters: an idle game would also keep them flat.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Progress {
    /// The clients that the server let in.
    joined: u64,
    /// The rounds that the server's game won, and lost.
    won: u64,
    lost: u64,
}

/// A run: the counters at the start of each round, the length of a round, and what it did.
struct Run {
    starts: Vec<Counters>,
    round: u64,
    progress: Progress,
}

/// Plays rounds until `ticks` ran.
fn play(ticks: u64) -> Run {
    let (script, round) = script();
    let mut host = Host::new(
        Toy::new(SEED),
        HEADER,
        kepler_server::Config {
            tick_micros: TICK as u32,
            ..kepler_server::Config::DEFAULT
        },
    )
    .unwrap();
    let mut seats: Vec<Seat> = (0..2).map(|seed| Seat::new(&mut host, seed)).collect();
    // The client's tick at which the player gave its next inputs, round by round.
    let mut given = 0;
    let mut starts = vec![];
    let mut progress = Progress::default();
    let mut outcome = Outcome::Playing;

    for step in 0..ticks {
        let time = step * TICK;
        if step >= WAIT && (step - WAIT).is_multiple_of(round) {
            starts.push(Counters::now(&seats));
        }
        for seat in &mut seats {
            seat.network.advance_to(time);
            let link = &mut seat.network.endpoint(Side::A);
            for note in host.receive(seat.player, link, time).unwrap() {
                match note {
                    Note::Joined => progress.joined += 1,
                    Note::Queued { .. } | Note::Input { .. } => {}
                    other => panic!("tick {step}: {other:?}"),
                }
            }
        }
        host.tick(time).unwrap();
        let now = host.game().outcome();
        if now != outcome {
            match now {
                Outcome::Won => progress.won += 1,
                Outcome::Lost => progress.lost += 1,
                Outcome::Playing => {}
            }
            outcome = now;
        }
        for seat in &mut seats {
            if host.players().any(|p| p == seat.player) {
                host.send(seat.player, &mut seat.network.endpoint(Side::A))
                    .unwrap();
            }
        }

        for (i, seat) in seats.iter_mut().enumerate() {
            let now = time + TICK / 2;
            seat.network.advance_to(now);
            let link = &mut seat.network.endpoint(Side::B);
            let predictor = &mut seat.predictor;
            predictor.receive(link, now).unwrap();
            // The first client plays, the other watches.
            if i == 0 && predictor.confirmed().is_some() {
                let tick = predictor.tick();
                while given < tick.saturating_sub(WAIT) {
                    if let Some(actions) = script.get(&(given % round)) {
                        for action in actions {
                            predictor.input(action.clone()).unwrap();
                        }
                    }
                    given += 1;
                }
            }
            predictor.advance(now).unwrap();
            predictor.send(link, now).unwrap();
        }
    }
    Run {
        starts,
        round,
        progress,
    }
}

pub fn limit(limits: &Value, name: &str) -> f64 {
    limits[name]
        .as_f64()
        .unwrap_or_else(|| panic!("no number {name} in gates/baselines/soak.json"))
}

/// The clients that play: one plays, one watches.
const SEATS: u64 = 2;

/// Whether the game was played at all: every client joined, and the server's game won each
/// round that the counters measure, and lost none. The last round may end early.
fn played(progress: Progress, rounds: usize) -> Vec<String> {
    let mut problems = vec![];
    if progress.joined != SEATS {
        problems.push(format!("{} of the {SEATS} clients joined", progress.joined));
    }
    let wanted = rounds.saturating_sub(1) as u64;
    if progress.won < wanted || progress.lost > 0 {
        problems.push(format!(
            "the server's game won {} rounds and lost {}, of {rounds} that started: each but the \
             last should be won",
            progress.won, progress.lost
        ));
    }
    problems
}

/// The problems of a run: each names the measure and both numbers.
pub fn problems(starts: &[Counters], round: u64, limits: &Value) -> Vec<String> {
    let warm = limit(limits, "warm-up rounds") as usize;
    let window = limit(limits, "rounds per window") as usize;
    assert!(
        starts.len() > warm + 2 * window,
        "{} rounds are too few for {warm} to warm up and two windows of {window}",
        starts.len()
    );
    let first = (starts[warm], starts[warm + window]);
    let last = (starts[starts.len() - 1 - window], starts[starts.len() - 1]);
    let ticks = window as u64 * round;
    let (early, late) = (
        PerTick::between(first.0, first.1, ticks),
        PerTick::between(last.0, last.1, ticks),
    );
    println!(
        "soak: {} rounds of {round} ticks; live heap {} B after the warm-up, {} B at the end",
        starts.len(),
        first.0.live,
        last.1.live
    );
    println!("soak: per tick, first window {early:?}");
    println!("soak: per tick, last window  {late:?}");

    let mut problems = vec![];
    let growth = last.1.live as f64 - first.0.live as f64;
    let slack = limit(limits, "live heap growth, bytes");
    if growth > slack {
        problems.push(format!(
            "the live heap grew by {growth} bytes, from {} after the warm-up to {} at the end, \
             more than the {slack} that gates/baselines/soak.json allows",
            first.0.live, last.1.live
        ));
    }
    let rise = limit(limits, "rise per tick, percent");
    let measures = [
        ("allocations", early.allocations, late.allocations),
        ("allocated bytes", early.allocated, late.allocated),
        ("packets sent", early.packets, late.packets),
    ];
    for (what, early, late) in measures {
        if late > early * (1.0 + rise / 100.0) {
            problems.push(format!(
                "{what} per tick rose from {early:.2} in the first window to {late:.2} in the \
                 last, more than the {rise} % that gates/baselines/soak.json allows",
            ));
        }
    }
    problems
}

#[test]
#[ignore = "minutes in a debug build: cargo xtask soak runs it"]
fn thirty_minutes_of_play_leak_nothing_and_get_no_slower() {
    let ticks = std::env::var(TICKS_VAR).map_or(TICKS, |t| t.parse().expect(TICKS_VAR));
    let limits: Value = serde_json::from_str(LIMITS).unwrap();
    let run = play(ticks);
    println!("soak: {ticks} ticks, {:?}", run.progress);
    let mut problems = played(run.progress, run.starts.len());
    problems.extend(self::problems(&run.starts, run.round, &limits));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The check itself: a leak and a rise each fail it, and name the numbers.
#[test]
fn the_check_names_a_leak_and_a_rise() {
    let limits: Value = serde_json::json!({
        "warm-up rounds": 1,
        "rounds per window": 2,
        "live heap growth, bytes": 100,
        "rise per tick, percent": 5,
    });
    let flat = |i: u64| Counters {
        live: 1000,
        allocations: 10 * i,
        allocated: 100 * i,
        packets: 3 * i,
    };
    let steady: Vec<Counters> = (0..8).map(flat).collect();
    assert_eq!(problems(&steady, 1, &limits), Vec::<String>::new());

    let mut leak = steady.clone();
    leak[7].live = 1101;
    let found = problems(&leak, 1, &limits);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains("grew by 101 bytes, from 1000"),
        "{found:?}"
    );

    let mut rise = steady;
    rise[7].allocations += 3;
    let found = problems(&rise, 1, &limits);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains("allocations per tick rose from 10.00 in the first window to 11.50"),
        "{found:?}"
    );
}

/// A game that nobody plays keeps the counters flat too: the check sees that it wasn't played.
#[test]
fn the_check_names_an_idle_game() {
    let played_all = Progress {
        joined: 2,
        won: 7,
        lost: 0,
    };
    assert_eq!(played(played_all, 8), Vec::<String>::new());

    let idle = Progress {
        joined: 2,
        ..Progress::default()
    };
    let found = played(idle, 8);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains("won 0 rounds and lost 0, of 8"),
        "{found:?}"
    );

    let alone = Progress {
        joined: 1,
        ..played_all
    };
    assert_eq!(played(alone, 8), vec!["1 of the 2 clients joined"]);

    let lost = Progress {
        lost: 1,
        ..played_all
    };
    assert_eq!(played(lost, 8).len(), 1);
}
