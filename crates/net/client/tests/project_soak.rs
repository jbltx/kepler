//! The neutral project of `kepler-runtime`'s tests online: a server and two clients through `kepler-netsim`
//! at 150 ms there and back with 2 % loss. The pilot pushes now and then. The helper pulls, and
//! pushes too, which its role refuses. The server's offset shows each action that its role
//! allows, and none that it refuses, and each client ends with the server's hash.
//!
//! The soak gate plays it for the ticks of 30 minutes in a build for speed: after a warm-up, the
//! live heap may not grow, and the allocations and packets per tick may not rise. The counting
//! allocator, the check and its limits are those of the gate's file, `tests/soak.rs`, which this
//! test includes by its path. The tests play it for a second, for all but the check.

use std::collections::BTreeMap;
use std::path::Path;

use kepler_client::{Config, Event, Predictor};
use kepler_netsim::{Chance, Impairments, Network, Side};
use kepler_project::Project;
use kepler_replay::Game;
use kepler_runtime::{Actions, Runtime, Seats, Taker};
use kepler_script::Script;
use kepler_server::{Host, Note, Player, Refused, Rules, Time};
use serde_json::Value;

/// The soak gate, for its counting allocator and its check. Its soak on the test game stays
/// ignored here: the gate runs this file's by its name.
#[path = "soak.rs"]
mod gate;
use gate::{Counters, LIMITS, heap, problems};

const SEED: u64 = 7;
const TICK: Time = 16_667;
/// Ticks before the first stretch, so that both clients joined and have a snapshot.
const WAIT: u64 = 60;
/// The ticks of one stretch of the script, which repeats.
const STRETCH: u64 = 120;
/// Ticks at the end with no input, so that each client ends with what the server confirmed.
const QUIET: u64 = 120;
/// 30 minutes at 60 ticks a second.
const GATE_TICKS: u64 = 30 * 60 * 60;
/// Fewer ticks, for a quick look by hand. `cargo xtask soak` takes it away.
const TICKS_VAR: &str = "KEPLER_SOAK_TICKS";

fn project() -> Project {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sim/runtime/tests/project");
    kepler_project::load(&folder).unwrap_or_else(|problems| panic!("{problems:#?}"))
}

fn start(project: &Project) -> Runtime {
    let script = Script::native(kepler_runtime_test_drift::SCRIPT).unwrap();
    let scripts = BTreeMap::from([("drift".to_string(), (script, 1))]);
    Runtime::new(project, scripts, SEED).unwrap()
}

/// The project's roles, in the order the players join: the pilot, then the helper.
struct Roles(Seats);

impl Rules<Actions> for Roles {
    fn allows(&self, player: Player, input: &Actions) -> bool {
        self.0.allows(player.0, input)
    }
}

/// What `player` sends at this tick of a stretch. Far apart, so that a late input that the server
/// moves to a later tick meets no other of the same player's.
fn script(player: u32, tick: u64) -> Option<Actions> {
    let action = |name: &str, value: f64| Actions {
        player,
        values: BTreeMap::from([(name.to_owned(), value)]),
    };
    match (player, tick) {
        (0, 10 | 50) => Some(action("Push", 0.5)),
        (1, 30) => Some(action("Pull", 0.25)),
        // Only the pilot's role has `Push`.
        (1, 90) => Some(action("Push", 4.0)),
        _ => None,
    }
}

/// What a stretch adds to the offset on top of one per tick, with what the roles allow.
const STRETCH_MOVES: f64 = 2.0 * 0.5 - 0.25;

struct Seat {
    network: Network,
    player: Player,
    predictor: Predictor<Runtime>,
    /// The ticks of the stretches whose inputs the client gave.
    given: u64,
    /// The last snapshot event.
    last: Option<Event>,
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
            given: 0,
            last: None,
        }
    }
}

/// What a run did.
struct Run {
    /// The counters at the start of each stretch.
    starts: Vec<Counters>,
    /// The stretches whose inputs the clients gave.
    stretches: u64,
    joined: u64,
    /// The inputs that the roles refused.
    refused: u64,
    /// The server's offset, and the ticks it ran.
    offset: f64,
    ticks: u64,
    /// The last snapshot event of each client, and the server's last tick.
    last: Vec<Option<Event>>,
    next: u64,
}

fn play(stretches: u64) -> Run {
    let project = project();
    let mut seats = Seats::new(&project);
    assert_eq!(seats.join(Taker::Person), (0, Some("pilot")));
    assert_eq!(seats.join(Taker::Person), (1, Some("helper")));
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
    let mut starts = Vec::with_capacity(usize::try_from(stretches).unwrap_or(0) + 1);
    let (mut joined, mut refused) = (0, 0);
    let end = WAIT + stretches * STRETCH + QUIET;

    for step in 0..end {
        let time = step * TICK;
        if step >= WAIT && (step - WAIT).is_multiple_of(STRETCH) && step < end - QUIET {
            let packets = seats
                .iter()
                .map(|s| s.network.stats(Side::A).sent + s.network.stats(Side::B).sent)
                .sum();
            let heap = heap();
            starts.push(Counters {
                live: heap.live,
                allocations: heap.allocations,
                allocated: heap.allocated,
                packets,
            });
        }
        for seat in &mut seats {
            seat.network.advance_to(time);
            let link = &mut seat.network.endpoint(Side::A);
            for note in host.receive(seat.player, link, time).unwrap() {
                match note {
                    Note::Joined => joined += 1,
                    Note::Queued { .. } => {}
                    Note::Input {
                        refused: Refused::NotAllowed,
                        ..
                    } => refused += 1,
                    other => panic!("tick {step}: {other:?}"),
                }
            }
        }
        host.tick(time).unwrap();
        for seat in &mut seats {
            if host.players().any(|p| p == seat.player) {
                host.send(seat.player, &mut seat.network.endpoint(Side::A))
                    .unwrap();
            }
        }

        for seat in &mut seats {
            let now = time + TICK / 2;
            seat.network.advance_to(now);
            let link = &mut seat.network.endpoint(Side::B);
            let predictor = &mut seat.predictor;
            for event in predictor.receive(link, now).unwrap() {
                if let Event::Confirmed { .. } | Event::Corrected { .. } | Event::Loaded { .. } =
                    event
                {
                    seat.last = Some(event);
                }
            }
            if predictor.confirmed().is_some() {
                let tick = predictor.tick();
                while seat.given < tick.saturating_sub(WAIT).min(stretches * STRETCH) {
                    if let Some(actions) = script(seat.player.0, seat.given % STRETCH) {
                        predictor.input(actions).unwrap();
                    }
                    seat.given += 1;
                }
            }
            predictor.advance(now).unwrap();
            predictor.send(link, now).unwrap();
        }
    }
    Run {
        starts,
        stretches,
        joined,
        refused,
        offset: host.game().values("drift.offset").unwrap()[0],
        ticks: host.game().world().tick(),
        last: seats.into_iter().map(|s| s.last).collect(),
        next: host.next(),
    }
}

/// What the run should have done, besides its counters: an idle game would keep them flat too.
fn played(run: &Run) -> Vec<String> {
    let mut problems = vec![];
    if run.joined != 2 {
        problems.push(format!("{} of the 2 clients joined", run.joined));
    }
    if run.refused != run.stretches {
        problems.push(format!(
            "the roles refused {} inputs, not the helper's push of each of {} stretches",
            run.refused, run.stretches
        ));
    }
    let wanted = run.ticks as f64 + run.stretches as f64 * STRETCH_MOVES;
    if run.offset != wanted {
        problems.push(format!(
            "the server's offset is {}, not {wanted}: one per tick and what the roles allow",
            run.offset
        ));
    }
    for (client, last) in run.last.iter().enumerate() {
        match last {
            Some(Event::Confirmed { tick }) if tick + 30 >= run.next => {}
            other => problems.push(format!(
                "client {client} ended with {other:?}, not a confirmed tick near the server's \
                 {}",
                run.next
            )),
        }
    }
    problems
}

#[test]
fn a_project_online_keeps_its_roles_and_ends_with_the_servers_hash() {
    let run = play(4);
    let problems = played(&run);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert_eq!(run.starts.len(), 4);
}

#[test]
#[ignore = "minutes in a debug build: cargo xtask soak runs it"]
fn thirty_minutes_of_a_project_online_leak_nothing_and_get_no_slower() {
    let ticks = std::env::var(TICKS_VAR).map_or(GATE_TICKS, |t| t.parse().expect(TICKS_VAR));
    let limits: Value = serde_json::from_str(LIMITS).unwrap();
    let run = play(ticks.saturating_sub(WAIT + QUIET) / STRETCH);
    println!(
        "soak: {} ticks of the project, {} refused",
        run.ticks, run.refused
    );
    let mut problems = played(&run);
    problems.extend(self::problems(&run.starts, STRETCH, &limits));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// A run that misses what it should do says each thing.
#[test]
fn the_check_names_what_a_run_missed() {
    let run = Run {
        starts: vec![],
        stretches: 3,
        joined: 1,
        refused: 2,
        offset: 10.0,
        ticks: 10,
        last: vec![
            Some(Event::Corrected {
                tick: 5,
                replayed: 2,
            }),
            None,
        ],
        next: 100,
    };
    let found = played(&run);
    assert_eq!(found.len(), 5, "{found:?}");
    assert_eq!(found[0], "1 of the 2 clients joined");
    assert!(found[1].contains("refused 2 inputs"), "{found:?}");
    assert!(found[2].contains("offset is 10, not 12.25"), "{found:?}");
    assert!(
        found[3].contains("client 0 ended with Some(Corrected"),
        "{found:?}"
    );
    assert!(found[4].contains("client 1 ended with None"), "{found:?}");
}
