//! Rounds again and again over the net, through `kepler-runtime`: a server and two clients through
//! `kepler-netsim` at 150 ms there and back with 2% loss. The testbed plays the rounds block: the
//! hero stands in a region that burns it, goes down, its team loses, and the pilot's client sends
//! `RoundsRestart`. The restart puts the hero back at its spawn, in the region again. What the
//! runtime keeps must not grow from round to round: the entities and the saved bytes of the
//! server's and each client's world, the live heap, and the packets, allocations and allocated
//! bytes of a round. An engine's leak across restarts, such as an effect that a restart forgets, an
//! entity that a region leaves behind, or a buffer outside the world that keeps growing, shows
//! here.
//!
//! Everything is counted, nothing is timed. The counting allocator is the soak gate's: this test
//! includes `crates/net/client/tests/soak.rs` by its path, so the allocator stays where the rules
//! allow it, and so do its limits for the heap, in `gates/baselines/soak.json`. The gate's own
//! checks run here too. `KEPLER_TESTBED_SOAK_ROUNDS` plays more rounds, for a look by hand in a
//! build for speed: only the starts that the check compares are kept, so a long run doesn't grow
//! the heap with its own history.

mod support;

use std::collections::BTreeMap;
use std::fs;

use kepler_client::{Config, Predictor};
use kepler_netsim::{Chance, Impairments, Network, Side};
use kepler_project::Project;
use kepler_replay::Game;
use kepler_runtime::{Actions, Runtime, Seats, Taker};
use kepler_server::{Host, Note, Player, Rules, Time};
use serde_json::Value;
use support::{SEED, natives};

/// The soak gate, for its counting allocator. Its soak on the test game stays ignored here.
#[path = "../../../crates/net/client/tests/soak.rs"]
mod gate;
use gate::{Heap, LIMITS, heap, limit};

const TICK: Time = 16_667;
/// Ticks before the first restart, so that both clients joined and have a snapshot.
const WAIT: u64 = 60;
/// The ticks of a round: the hero goes down after about 45, then the round waits for its restart.
const ROUND: u64 = 120;
/// The rounds of a run in the tests: one to warm up, the others measured.
const ROUNDS: u64 = 5;
const ROUNDS_VAR: &str = "KEPLER_TESTBED_SOAK_ROUNDS";
/// How much the saved bytes of a world may differ between round starts, in percent: numbers
/// that grow, such as the tick, may take a byte more.
const SAVED_SLACK: f64 = 1.0;
/// How much the packets of a round may rise, in percent: loss differs from round to round.
const PACKETS_SLACK: f64 = 5.0;
/// The outcome of the rounds block once team 2 won.
const FOES_WON: [f64; 2] = [1.0, 2.0];

/// Burns whoever stands in the hero's region: 30 Health four times a second.
const SCORCH: &str = "\
kind: GameplayEffect
name: Scorch
durationPolicy: Infinite
period:
  period: 0.25
  executeOnApplication: true
modifiers:
  - attribute: Health
    operation: Add
    magnitude:
      type: ScalableFloat
      value: -30.0
";

/// The hero on team 1, at its spawn in the region, against two foes.
const STARTS: &str = r#"
[[starts]]
scene = "Field"
placement = "hero"
components = { rounds_team = [1], rounds_spawn = [-20, 0.4, 0] }

[[starts]]
scene = "Field"
placement = "foe-1"
components = { rounds_team = [2] }

[[starts]]
scene = "Field"
placement = "foe-2"
components = { rounds_team = [2] }
"#;

/// The testbed, with the region that burns and the teams.
fn project() -> Project {
    let root = support::folder("soak");
    let field = root.join("entities/field.yaml");
    let text = fs::read_to_string(&field).unwrap();
    let burning = "appliedEffects: [Warmth, Scorch]";
    let text = text.replace("appliedEffects: [Warmth]", burning);
    assert!(text.contains(burning));
    fs::write(&field, text).unwrap();
    fs::write(root.join("entities/soak.yaml"), SCORCH).unwrap();
    let manifest = root.join("project.toml");
    let text = fs::read_to_string(&manifest).unwrap() + STARTS;
    fs::write(&manifest, text).unwrap();
    kepler_project::load(&root).unwrap_or_else(|problems| panic!("{problems:#?}"))
}

fn start(project: &Project) -> Runtime {
    Runtime::new(project, natives(), SEED).unwrap()
}

/// The project's roles, in the order the players join.
struct Roles(Seats);

impl Rules<Actions> for Roles {
    fn allows(&self, player: Player, input: &Actions) -> bool {
        self.0.allows(player.0, input)
    }
}

fn restart() -> Actions {
    Actions {
        player: 0,
        values: BTreeMap::from([("RoundsRestart".to_owned(), 1.0)]),
    }
}

struct Seat {
    network: Network,
    player: Player,
    predictor: Predictor<Runtime>,
}

impl Seat {
    fn new(project: &Project, host: &mut Host<Runtime, Roles>, seed: u64) -> Self {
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
        let mut predictor = Predictor::new(start(project), Config::DEFAULT);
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

/// What the runtime keeps at the start of a round, once the server played its restart.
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
    fn now(host: &Host<Runtime, Roles>, seats: &[Seat]) -> Self {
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

/// A run: the check of each round start, and the rounds that the foes won.
struct Run {
    check: Check,
    joined: u64,
    won: u64,
    /// The restarts that the server played.
    restarts: u64,
    /// The samples that the check saw while a round was over, or the hero out of its region:
    /// there should be none.
    finished: u64,
}

/// Ticks after a restart until the world is the new round's: the regions run before the block
/// systems, so the hero enters its region again in the tick after the restart.
const SETTLED: u64 = 2;

/// Whether the hero is in its region, which adds 1 to its `Size`.
fn warm(runtime: &Runtime) -> bool {
    let hero = runtime.entity("hero").unwrap();
    let view = kepler_ugas::view(runtime.world(), hero).unwrap();
    view.current(kepler_ugas::AttributeId::of("Size"))
        .is_some_and(|size| size > 1.0)
}

/// The round of the rounds block, from 1.
fn round(runtime: &Runtime) -> u64 {
    let clock = runtime.values("rounds_clock").unwrap_or_default();
    clock.first().map_or(0, |round| *round as u64)
}

fn play(rounds: u64) -> Run {
    let project = project();
    let mut seats = Seats::new(&project);
    seats.join(Taker::Person);
    seats.join(Taker::Person);
    let first = start(&project);
    let header = first.header();
    let config = kepler_server::Config {
        tick_micros: TICK as u32,
        ..kepler_server::Config::DEFAULT
    };
    let mut host = Host::with_rules(first, header, config, Roles(seats)).unwrap();
    let mut seats: Vec<Seat> = (0..2)
        .map(|seed| Seat::new(&project, &mut host, seed))
        .collect();
    // The ticks of the rounds for which the pilot gave its inputs.
    let mut given = 0;
    let mut run = Run {
        check: Check::default(),
        joined: 0,
        won: 0,
        restarts: 0,
        finished: 0,
    };
    let mut outcome = None;
    let mut played = 1;
    let mut sample_at = None;

    // A round more after the last restart, so that the round it starts ends too.
    for step in 0..WAIT + (rounds + 1) * ROUND {
        let time = step * TICK;
        for seat in &mut seats {
            seat.network.advance_to(time);
            let link = &mut seat.network.endpoint(Side::A);
            for note in host.receive(seat.player, link, time).unwrap() {
                match note {
                    Note::Joined => run.joined += 1,
                    Note::Queued { .. } => {}
                    other => panic!("tick {step}: {other:?}"),
                }
            }
        }
        host.tick(time).unwrap();
        let now = host.game().values("rounds_outcome");
        if now != outcome {
            run.won += u64::from(now.as_deref() == Some(&FOES_WON[..]));
            outcome = now;
        }
        // Once the server played a restart, and the new round settled: the world as the restart
        // left it, with the hero back in its region.
        if round(host.game()) > played {
            played = round(host.game());
            run.restarts += 1;
            sample_at = Some(step + SETTLED);
        }
        if sample_at == Some(step) {
            let over = outcome.as_ref().is_some_and(|o| !o.is_empty());
            run.finished += u64::from(over || !warm(host.game()));
            // No print here: the test harness keeps what a test prints until it ends, on this
            // thread's heap, so a print per round would grow the heap that the check measures.
            run.check.see(Start::now(&host, &seats));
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
            // The first client restarts each round at its end, `rounds` times. The other watches.
            if i == 0 && predictor.confirmed().is_some() {
                let tick = predictor.tick();
                while given < tick.saturating_sub(WAIT).min(rounds * ROUND) {
                    if given % ROUND == ROUND - 1 {
                        predictor.input(restart()).unwrap();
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

#[test]
fn rounds_over_the_net_keep_no_more_across_restarts() {
    let rounds = std::env::var(ROUNDS_VAR).map_or(ROUNDS, |r| r.parse().expect(ROUNDS_VAR));
    let run = play(rounds);
    assert_eq!(run.joined, 2, "both clients join");
    // Each restart starts a round, and each round ends with the hero down: the first one too.
    assert_eq!(
        run.restarts, rounds,
        "the server played {} restarts",
        run.restarts
    );
    assert_eq!(run.won, rounds + 1, "the foes won {} rounds", run.won);
    assert_eq!(
        run.finished, 0,
        "samples of a round over, or the hero out of its region"
    );
    for (when, start) in run.check.kept() {
        println!("testbed soak: the round start {when}: {start:?}");
    }
    let limits: Value = serde_json::from_str(LIMITS).unwrap();
    let found = run.check.problems(&limits);
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// The check of a list of starts.
fn problems(starts: &[Start], limits: &Value) -> Vec<String> {
    let mut check = Check::default();
    for start in starts {
        check.see(start.clone());
    }
    check.problems(limits)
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
