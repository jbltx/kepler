//! Arena's won round again and again over the net: a server and two clients through
//! `kepler-netsim` at 150 ms there and back with 2% loss. Each round must be won, and what arena
//! keeps must not grow from round to round: the entities and the saved bytes of the server's and
//! each client's world, and the packets that a round sends. Arena's own leak, such as an entity
//! that a restart forgets, shows here.
//!
//! Everything is counted, nothing is timed. The heap and the allocations per tick are the soak
//! gate's, in `crates/net/client/tests/soak.rs`, on the test game: a counting allocator needs
//! `unsafe`, which this test avoids. `KEPLER_ARENA_SOAK_ROUNDS` plays more rounds, for a look by
//! hand in a build for speed.

use kepler_arena::{Arena, DOCUMENTS, Input as Action, Outcome, Setup};
use kepler_client::{Config, Predictor};
use kepler_netsim::{Chance, Impairments, Network, Side};
use kepler_replay::{Game, Header};
use kepler_server::{Host, Note, Player, Time};
use std::{collections::BTreeMap, sync::Arc};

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
        }
    }
}

/// A run: what arena kept at the start of each round, and the rounds won and lost.
struct Run {
    starts: Vec<Start>,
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
        starts: vec![],
        joined: 0,
        won: 0,
        lost: 0,
    };
    let mut outcome = None;

    // One tick more than the rounds, so that the last start is measured too.
    for step in 0..=WAIT + rounds * round {
        let time = step * TICK;
        if step >= WAIT && (step - WAIT).is_multiple_of(round) {
            run.starts.push(Start::now(&host, &seats));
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

/// The problems of the starts after the first, the warm-up: each names the measure and both
/// numbers.
fn problems(starts: &[Start]) -> Vec<String> {
    assert!(
        starts.len() >= 4,
        "{} round starts are too few",
        starts.len()
    );
    let warm = &starts[1];
    let mut problems = vec![];
    for (round, start) in starts.iter().enumerate().skip(2) {
        for (world, (&now, &then)) in start.entities.iter().zip(&warm.entities).enumerate() {
            if now > then {
                problems.push(format!(
                    "world {world} had {now} entities at the start of round {round}, {then} \
                     after the warm-up"
                ));
            }
        }
        for (world, (&now, &then)) in start.saved.iter().zip(&warm.saved).enumerate() {
            if now as f64 > then as f64 * (1.0 + SAVED_SLACK / 100.0) {
                problems.push(format!(
                    "world {world} saved {now} bytes at the start of round {round}, {then} after \
                     the warm-up"
                ));
            }
        }
    }
    let per_round = |pair: &[Start]| pair[1].packets - pair[0].packets;
    let first = per_round(&starts[1..3]);
    let last = per_round(&starts[starts.len() - 2..]);
    if last as f64 > first as f64 * (1.0 + PACKETS_SLACK / 100.0) {
        problems.push(format!(
            "the packets of a round rose from {first} after the warm-up to {last} in the last"
        ));
    }
    problems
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
    for (round, start) in run.starts.iter().enumerate() {
        println!("arena soak: round {round} starts with {start:?}");
    }
    let found = problems(&run.starts);
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// The check itself: more entities, more saved bytes and more packets each fail it.
#[test]
fn the_check_names_what_grew() {
    let start = |i: u64| Start {
        entities: vec![10, 10],
        saved: vec![1000, 1000],
        packets: 100 * i,
    };
    let steady: Vec<Start> = (0..5).map(start).collect();
    assert_eq!(problems(&steady), Vec::<String>::new());

    let mut more = steady.clone();
    more[4].entities[1] = 11;
    more[3].saved[0] = 1011;
    more[4].packets = 410;
    let found = problems(&more);
    assert_eq!(
        found,
        [
            "world 0 saved 1011 bytes at the start of round 3, 1000 after the warm-up",
            "world 1 had 11 entities at the start of round 4, 10 after the warm-up",
            "the packets of a round rose from 100 after the warm-up to 110 in the last",
        ]
    );
    // Within the slack.
    let mut near = steady;
    near[3].saved[0] = 1010;
    near[4].packets = 405;
    assert_eq!(problems(&near), Vec::<String>::new());
}
