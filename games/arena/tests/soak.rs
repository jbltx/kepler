//! Arena's won round again and again over the net: a server and two clients through
//! `kepler-netsim` at 150 ms there and back with 2% loss. Each round must be won, and what arena
//! keeps must not grow from round to round: the entities and the saved bytes of the server's and
//! each client's world, the live heap, and the packets, allocations and allocated bytes of a
//! round. Arena's own leak, such as an entity that a restart forgets or a buffer outside the
//! world that keeps growing, shows here.
//!
//! Everything is counted, nothing is timed. The counting allocator is the soak gate's: this test
//! includes `crates/net/client/tests/soak.rs` by its path, so the allocator stays where the rules
//! allow it, and so do its limits for the heap, in `gates/baselines/soak.json`. The gate's own
//! checks run here too. `KEPLER_ARENA_SOAK_ROUNDS` plays more rounds, for a look by hand in a
//! build for speed: only the starts that the check compares are kept, so a long run doesn't grow
//! the heap with its own history. They are printed once the run is over, not as they come: the
//! test harness keeps what a test prints until the test ends.

use kepler_arena::{Arena, DOCUMENTS, Input as Action, Outcome, Setup};
use kepler_client::{Config, Predictor};
use kepler_netsim::{Chance, Impairments, Network, Side};
use kepler_replay::{Game, Header};
use kepler_server::{Host, Note, Player, Time};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};

/// The soak gate, for its counting allocator. Its soak on the test game stays ignored here.
#[path = "../../../crates/net/client/tests/soak.rs"]
mod gate;
use gate::{Heap, LIMITS, heap, limit};

#[allow(dead_code)]
#[path = "../examples/arena_digest.rs"]
mod arena_digest;
use arena_digest::{ROUND_WON, Step, steps};

const TICK: Time = 16_667;
/// Ticks before the first round starts, so that both clients joined and have a snapshot.
const WAIT: u64 = 60;
/// The rounds of a run in the tests: one to warm up, the others measured.
const ROUNDS: u64 = 5;
const ROUNDS_VAR: &str = "KEPLER_ARENA_SOAK_ROUNDS";
/// How much the saved bytes of a world may differ between round starts, in percent: numbers
/// that grow, such as the tick, may take a byte more.
const SAVED_SLACK: f64 = 1.0;
/// How much the packets of a round may rise, in percent: loss differs from round to round.
const PACKETS_SLACK: f64 = 5.0;
const HEADER: Header = Header {
    build: 0,
    content: 0,
    scripts: 0,
    seed: 7,
};

/// The round's inputs, by the number of ticks that ran before them, and the round's length.
fn script(setup: &Setup) -> (BTreeMap<u64, Vec<Action>>, u64) {
    let mut script: BTreeMap<u64, Vec<Action>> = BTreeMap::new();
    let mut tick = 0;
    for step in steps(setup, ROUND_WON).unwrap() {
        match step {
            Step::Inputs(inputs) => script.entry(tick).or_default().extend(inputs),
            Step::Ticks(ticks) => tick += ticks,
            Step::Observe(_) => {}
        }
    }
    // A pause after the win, then Enter starts the next round.
    let length = tick + 120;
    script.entry(length - 1).or_default().push(Action::Restart);
    (script, length)
}

struct Seat {
    network: Network,
    player: Player,
    predictor: Predictor<Arena>,
}

impl Seat {
    fn new(setup: &Arc<Setup>, host: &mut Host<Arena>, seed: u64) -> Self {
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
        let mut predictor = Predictor::new(Arena::new(setup, 7), Config::DEFAULT);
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

/// What arena keeps at the start of a round.
#[derive(Clone, Debug, Default, PartialEq)]
struct Start {
    /// The entities of the server's world, then of each client's.
    entities: Vec<usize>,
    /// The saved bytes of the server's world, then of each client's.
    saved: Vec<usize>,
    /// The packets sent so far, both ways.
    packets: u64,
    /// What this thread allocated so far, and holds.
    heap: Heap,
}

impl Start {
    fn now(host: &Host<Arena>, seats: &[Seat]) -> Self {
        let worlds = std::iter::once(host.game().world())
            .chain(seats.iter().map(|s| s.predictor.game().world()));
        let (entities, saved) = worlds
            .map(|w| (w.entity_count(), w.save().unwrap().len()))
            .unzip();
        Start {
            entities,
            saved,
            packets: seats
                .iter()
                .map(|s| s.network.stats(Side::A).sent + s.network.stats(Side::B).sent)
                .sum(),
            heap: heap(),
        }
    }
}

/// A run: the check of each round start, and the rounds won and lost.
struct Run {
    check: Check,
    joined: u64,
    won: u64,
    lost: u64,
}

fn play(rounds: u64) -> Run {
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    let (script, round) = script(&setup);
    let mut host = Host::new(
        Arena::new(&setup, 7),
        HEADER,
        kepler_server::Config {
            tick_micros: TICK as u32,
            ..kepler_server::Config::DEFAULT
        },
    )
    .unwrap();
    let mut seats: Vec<Seat> = (0..2)
        .map(|seed| Seat::new(&setup, &mut host, seed))
        .collect();
    let mut given = 0;
    let mut run = Run {
        check: Check::default(),
        joined: 0,
        won: 0,
        lost: 0,
    };
    let mut outcome = None;

    // One tick more than the rounds, so that the last start is measured too.
    for step in 0..=WAIT + rounds * round {
        let time = step * TICK;
        if step >= WAIT && (step - WAIT).is_multiple_of(round) {
            // No print here: the test harness keeps what a test prints until it ends, on this
            // thread's heap, so a print per round would grow the heap that the check measures.
            run.check.see(Start::now(&host, &seats));
        }
        for seat in &mut seats {
            seat.network.advance_to(time);
            let link = &mut seat.network.endpoint(Side::A);
            for note in host.receive(seat.player, link, time).unwrap() {
                match note {
                    Note::Joined => run.joined += 1,
                    Note::Queued { .. } | Note::Input { .. } => {}
                    other => panic!("tick {step}: {other:?}"),
                }
            }
        }
        host.tick(time).unwrap();
        let now = host.game().outcome();
        if now != outcome {
            match now {
                Some(Outcome::Won) => run.won += 1,
                Some(Outcome::Lost) => run.lost += 1,
                None => {}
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
    run
}

/// One counter of a start.
type Measure = fn(&Start) -> u64;

/// The round starts that the check compares, and the problems that it found so far: the starts
/// in between are checked as they come, and dropped.
#[derive(Default)]
struct Check {
    /// The round starts seen so far.
    seen: usize,
    /// The start after the first round, the warm-up, and the one after that.
    warm: Option<Start>,
    second: Option<Start>,
    /// The last start, and the one before it.
    last: Option<Start>,
    before: Option<Start>,
    problems: Vec<String>,
}

impl Check {
    fn see(&mut self, start: Start) {
        let round = self.seen;
        self.seen += 1;
        if let Some(warm) = &self.warm {
            for (world, (&now, &then)) in start.entities.iter().zip(&warm.entities).enumerate() {
                if now > then {
                    self.problems.push(format!(
                        "world {world} had {now} entities at the start of round {round}, {then} \
                         after the warm-up"
                    ));
                }
            }
            for (world, (&now, &then)) in start.saved.iter().zip(&warm.saved).enumerate() {
                if now as f64 > then as f64 * (1.0 + SAVED_SLACK / 100.0) {
                    self.problems.push(format!(
                        "world {world} saved {now} bytes at the start of round {round}, {then} \
                         after the warm-up"
                    ));
                }
            }
        }
        match round {
            0 => {}
            1 => self.warm = Some(start),
            2 => {
                self.second = Some(start.clone());
                self.last = Some(start);
            }
            _ => self.before = self.last.replace(start),
        }
    }

    /// The starts that the check compares, to print once the run is over.
    fn kept(&self) -> [(&'static str, Option<&Start>); 4] {
        [
            ("after the warm-up", self.warm.as_ref()),
            ("the one after", self.second.as_ref()),
            ("the one before the end", self.before.as_ref()),
            ("the end", self.last.as_ref()),
        ]
    }

    /// The problems of the whole run: each names the measure and both numbers.
    fn problems(self, limits: &Value) -> Vec<String> {
        assert!(self.seen >= 4, "{} round starts are too few", self.seen);
        let (Some(warm), Some(second), Some(before), Some(end)) =
            (self.warm, self.second, self.before, self.last)
        else {
            unreachable!("four starts were seen");
        };
        let mut problems = self.problems;
        let growth = end.heap.live - warm.heap.live;
        let slack = limit(limits, "live heap growth, bytes");
        if growth as f64 > slack {
            problems.push(format!(
                "the live heap grew by {growth} bytes, from {} after the warm-up to {} at the \
                 end, more than the {slack} that gates/baselines/soak.json allows",
                warm.heap.live, end.heap.live
            ));
        }
        let rise = limit(limits, "rise per tick, percent");
        let per_round = |a: &Start, b: &Start, of: Measure| (of(b) - of(a)) as f64;
        let measures: [(&str, Measure, f64); 3] = [
            ("packets", |s| s.packets, PACKETS_SLACK),
            ("allocations", |s| s.heap.allocations, rise),
            ("allocated bytes", |s| s.heap.allocated, rise),
        ];
        for (what, of, slack) in measures {
            let first = per_round(&warm, &second, of);
            let last = per_round(&before, &end, of);
            if last > first * (1.0 + slack / 100.0) {
                problems.push(format!(
                    "the {what} of a round rose from {first} after the warm-up to {last} in the \
                     last"
                ));
            }
        }
        problems
    }
}

/// The check of a list of starts.
fn problems(starts: &[Start], limits: &Value) -> Vec<String> {
    let mut check = Check::default();
    for start in starts {
        check.see(start.clone());
    }
    check.problems(limits)
}

#[test]
fn arena_rounds_over_the_net_keep_no_more_each_time() {
    let rounds = std::env::var(ROUNDS_VAR).map_or(ROUNDS, |r| r.parse().expect(ROUNDS_VAR));
    let run = play(rounds);
    assert_eq!(run.joined, 2, "both clients join");
    assert!(
        run.won == rounds && run.lost == 0,
        "the server's game won {} of {rounds} rounds and lost {}",
        run.won,
        run.lost
    );
    for (when, start) in run.check.kept() {
        println!("arena soak: the round start {when}: {start:?}");
    }
    let limits: Value = serde_json::from_str(LIMITS).unwrap();
    let found = run.check.problems(&limits);
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// The check itself: more entities, more saved bytes, a growing heap and more packets,
/// allocations or allocated bytes each fail it.
#[test]
fn the_check_names_what_grew() {
    let limits: Value = serde_json::json!({
        "live heap growth, bytes": 100,
        "rise per tick, percent": 5,
    });
    let start = |i: u64| Start {
        entities: vec![10, 10],
        saved: vec![1000, 1000],
        packets: 100 * i,
        heap: Heap {
            live: 5000,
            allocations: 1000 * i,
            allocated: 20_000 * i,
        },
    };
    let steady: Vec<Start> = (0..6).map(start).collect();
    assert_eq!(problems(&steady, &limits), Vec::<String>::new());

    let mut more = steady.clone();
    more[5].entities[1] = 11;
    more[3].saved[0] = 1011;
    more[5].packets = 510;
    more[5].heap.live = 5101;
    more[5].heap.allocations = 5051;
    more[5].heap.allocated = 101_001;
    let found = problems(&more, &limits);
    assert_eq!(
        found,
        [
            "world 0 saved 1011 bytes at the start of round 3, 1000 after the warm-up",
            "world 1 had 11 entities at the start of round 5, 10 after the warm-up",
            "the live heap grew by 101 bytes, from 5000 after the warm-up to 5101 at the end, \
             more than the 100 that gates/baselines/soak.json allows",
            "the packets of a round rose from 100 after the warm-up to 110 in the last",
            "the allocations of a round rose from 1000 after the warm-up to 1051 in the last",
            "the allocated bytes of a round rose from 20000 after the warm-up to 21001 in the \
             last",
        ]
    );
    // Within the slack.
    let mut near = steady;
    near[3].saved[0] = 1010;
    near[5].packets = 505;
    near[5].heap.live = 5100;
    near[5].heap.allocations = 5050;
    near[5].heap.allocated = 101_000;
    assert_eq!(problems(&near, &limits), Vec::<String>::new());
}

/// The check keeps the warm-up's start, the one after it and the last two, and no more: a long
/// run doesn't grow the heap with its own history.
#[test]
fn the_check_keeps_four_starts() {
    let start = |i: u64| Start {
        packets: i,
        ..Start::default()
    };
    let mut check = Check::default();
    for i in 0..100 {
        check.see(start(i));
    }
    let kept: Vec<u64> = check
        .kept()
        .into_iter()
        .map(|(_, s)| s.map_or(u64::MAX, |s| s.packets))
        .collect();
    assert_eq!(kept, [1, 2, 98, 99]);
    assert_eq!(check.seen, 100);
}
