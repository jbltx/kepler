//! Arena's won round through `kepler-netsim` at 150 ms there and back with 2% loss. One client
//! plays it ahead of the server. Now and then it also walks sideways, which the server refuses: a
//! prediction that the server rejects. Another client only watches, so it predicts nothing of the
//! player. The server must play the round as it plays alone, each client must end with its state,
//! and the player's own character must never jump by more than a step between frames.

use kepler_arena::{Arena, DOCUMENTS, Input as Action, Setup};
use kepler_client::{Config, Event, Predictor, Smoothing};
use kepler_netsim::{Chance, Impairments, Network, Side};
use kepler_replay::{Game, Header};
use kepler_server::{Host, Note, Player, Time};
use std::collections::BTreeMap;
use std::sync::Arc;

#[allow(dead_code)]
#[path = "../../../../games/arena/examples/arena_digest.rs"]
mod arena_digest;
use arena_digest::{ROUND_WON, Step, steps};

const TICK: Time = 16_667;
/// Ticks before the round starts, so that both clients joined and have a snapshot.
const WAIT: u64 = 60;
const HEADER: Header = Header {
    build: 0,
    content: 0,
    scripts: 0,
    seed: 7,
};
/// The walk that the server refuses, and how long the player keeps it on.
const SIDEWAYS: [f32; 2] = [0.5, 0.0];
const SIDEWAYS_TICKS: u64 = 20;
/// When the player tries it, in ticks of the round.
const TRIES: [u64; 3] = [200, 900, 1500];

type Only = fn(Player, &Action) -> bool;

/// Player 0 drives the hero, but never sideways.
fn only(player: Player, input: &Action) -> bool {
    player == Player(0) && *input != Action::Move(SIDEWAYS)
}

fn hero(arena: &Arena) -> Option<[f32; 3]> {
    let actor = arena.actors().find(|actor| actor.is_player)?;
    actor.position.map(|p| [p.x, p.y, p.z])
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d: [f32; 3] = std::array::from_fn(|i| a[i] - b[i]);
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

/// The round's inputs, by the number of ticks that ran before them.
fn script(setup: &Setup) -> BTreeMap<u64, Vec<Action>> {
    let mut script: BTreeMap<u64, Vec<Action>> = BTreeMap::new();
    let mut tick = 0;
    for step in steps(setup, ROUND_WON).unwrap() {
        match step {
            Step::Inputs(inputs) => script.entry(tick).or_default().extend(inputs),
            Step::Ticks(ticks) => tick += ticks,
            Step::Observe(_) => {}
        }
    }
    script
}

struct Seat {
    network: Network,
    player: Player,
    predictor: Predictor<Arena>,
    events: Vec<Event>,
}

impl Seat {
    fn new(setup: &Arc<Setup>, host: &mut Host<Arena, Only>, seed: u64, config: Config) -> Self {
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
        let mut predictor = Predictor::new(Arena::new(setup, 7), config).with_focus(hero);
        predictor
            .join(&mut network.endpoint(Side::B), 0)
            .expect("a hello");
        Seat {
            network,
            player,
            predictor,
            events: vec![],
        }
    }
}

/// What the player's run gave.
struct Played {
    /// The hashes of the server, by tick.
    hashes: BTreeMap<u64, u64>,
    /// The server's hashes when it plays the round alone, from tick 1.
    alone: Vec<u64>,
    end: u64,
    seats: Vec<Seat>,
    late: usize,
    /// The longest move of the shown hero in one frame, beyond what its own run explains.
    worst_jump: f32,
    /// As that, of the predicted hero, without smoothing.
    worst_raw: f32,
    /// Ticks at which the predicted world was the one the server then had.
    right: usize,
}

fn play(config: Config) -> Played {
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    let mut script = script(&setup);
    let round = script.keys().last().copied().unwrap() + 120;
    let end = WAIT + round;

    // The round alone, after `WAIT` ticks with no input.
    let mut alone = Arena::new(&setup, 7);
    let mut alone_hashes = vec![];
    for tick in 0..end {
        if let Some(actions) = tick.checked_sub(WAIT).and_then(|t| script.get(&t)) {
            actions.iter().for_each(|a| alone.input(a).unwrap());
        }
        alone.tick().unwrap();
        alone_hashes.push(alone.world().hash().unwrap());
    }

    let mut host = Host::with_rules(
        Arena::new(&setup, 7),
        HEADER,
        kepler_server::Config {
            tick_micros: TICK as u32,
            ..kepler_server::Config::DEFAULT
        },
        only as Only,
    )
    .unwrap();
    let mut seats: Vec<Seat> = (0..2)
        .map(|seed| Seat::new(&setup, &mut host, seed, config))
        .collect();
    let mut hashes = BTreeMap::from([(0, host.game().world().hash().unwrap())]);
    let mut late = 0;
    // The walk that the script set last, which the player goes back to after walking sideways.
    let mut walk = Action::Move([0.0, 0.0]);
    let mut back = None;
    let mut tries = TRIES.iter().map(|t| t + WAIT).peekable();
    let mut shown: Option<[f32; 3]> = None;
    let mut raw: Option<[f32; 3]> = None;
    let mut worst_jump: f32 = 0.0;
    let mut worst_raw: f32 = 0.0;

    for step in 0..end + 60 {
        let time = step * TICK;
        for seat in &mut seats {
            seat.network.advance_to(time);
            let link = &mut seat.network.endpoint(Side::A);
            for note in host.receive(seat.player, link, time).unwrap() {
                match note {
                    Note::Queued { tick, at } if at > tick => late += 1,
                    Note::Joined | Note::Queued { .. } | Note::Input { .. } => {}
                    other => panic!("{other:?}"),
                }
            }
        }
        if step < end {
            host.tick(time).unwrap();
            let world = host.game().world();
            hashes.insert(world.tick(), world.hash().unwrap());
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
            let ahead = predictor.tick();
            seat.events.extend(predictor.receive(link, now).unwrap());
            // A correction runs the ticks again at once: the player never goes back in time.
            if predictor.confirmed().is_some_and(|tick| tick <= ahead) {
                assert_eq!(predictor.tick(), ahead, "client {i} went back");
            }
            if i == 0 && predictor.confirmed().is_some() {
                let tick = predictor.tick();
                while let Some(entry) = script.first_entry().filter(|e| *e.key() + WAIT <= tick) {
                    for action in entry.remove() {
                        if matches!(action, Action::Move(_)) {
                            walk = action.clone();
                        }
                        predictor.input(action).unwrap();
                    }
                }
                if tries.next_if(|t| *t <= tick).is_some() {
                    predictor.input(Action::Move(SIDEWAYS)).unwrap();
                    back = Some(tick + SIDEWAYS_TICKS);
                }
                if back.is_some_and(|b| b <= tick) {
                    predictor.input(walk.clone()).unwrap();
                    back = None;
                }
            }
            // Where the prediction is after the snapshot, before this frame's ticks.
            let corrected = predictor.predicted();
            predictor.advance(now).unwrap();
            predictor.send(link, now).unwrap();
            if i == 0 {
                // What the hero did itself this frame, walking or getting up somewhere else, isn't
                // a jump: only what the correction moved is.
                if let (
                    Some(shown_before),
                    Some(raw_before),
                    Some(corrected),
                    Some(shown),
                    Some(raw),
                ) = (
                    shown,
                    raw,
                    corrected,
                    predictor.shown(),
                    predictor.predicted(),
                ) {
                    let own: [f32; 3] = std::array::from_fn(|k| raw[k] - corrected[k]);
                    let moved: [f32; 3] = std::array::from_fn(|k| shown[k] - shown_before[k]);
                    worst_jump = worst_jump.max(distance(moved, own));
                    worst_raw = worst_raw.max(distance(corrected, raw_before));
                }
                shown = predictor.shown();
                raw = predictor.predicted();
            }
        }
    }
    let (replay, _) = host.finish().unwrap();
    assert_eq!(replay.hashes.len() as u64, end + 1);
    let right = seats[0]
        .events
        .iter()
        .filter(|e| matches!(e, Event::Confirmed { .. }))
        .count();
    Played {
        hashes,
        alone: alone_hashes,
        end,
        seats,
        late,
        worst_jump,
        worst_raw,
        right,
    }
}

fn corrections(seat: &Seat) -> usize {
    seat.events
        .iter()
        .filter(|e| matches!(e, Event::Corrected { .. }))
        .count()
}

#[test]
fn the_player_predicts_the_round_and_a_rejected_walk_leaves_no_trace() {
    let played = play(Config::DEFAULT);
    // The server refused every walk sideways: it played the round as it plays alone.
    let server: Vec<u64> = played.hashes.range(1..).map(|(_, h)| *h).collect();
    assert!(
        server == played.alone,
        "the server plays the round as alone"
    );
    assert_eq!(played.late, 0, "inputs that came after their tick");

    for (i, seat) in played.seats.iter().enumerate() {
        let predictor = &seat.predictor;
        // Each client ends with the server's state at its last tick.
        assert_eq!(predictor.confirmed(), Some(played.end), "client {i}");
        let last = seat.events.iter().rev().find_map(|e| match e {
            Event::Confirmed { tick } | Event::Corrected { tick, .. } | Event::Loaded { tick } => {
                Some(*tick)
            }
            _ => None,
        });
        assert_eq!(last, Some(played.end), "client {i}");
        assert_eq!(predictor.wire().pending(), 0, "client {i}");
        // It predicted past the server's end, with nothing that changes the round.
        assert!(predictor.tick() > played.end, "client {i}");
    }

    let player = &played.seats[0];
    println!(
        "{} confirmed, {} corrected; a correction moved the prediction {} and what is shown {}",
        played.right,
        corrections(player),
        played.worst_raw,
        played.worst_jump
    );
    // The player's prediction is wrong only after a walk that the server refused.
    let wrong = corrections(player);
    assert!(
        (1..=TRIES.len()).contains(&wrong),
        "{wrong} corrections: {:?}",
        player
            .events
            .iter()
            .filter(|e| matches!(e, Event::Corrected { .. }))
            .collect::<Vec<_>>()
    );
    assert!(player.events.iter().all(|e| match e {
        Event::Corrected { replayed, .. } => *replayed > 0,
        _ => true,
    }));
    assert!(played.right > 1000, "{} snapshots confirmed", played.right);
    // The watcher can't predict the player's inputs, and is corrected after them.
    assert!(corrections(&played.seats[1]) > wrong);

    // The prediction jumped back, and what is shown never did.
    let step = Smoothing::DEFAULT.step;
    assert!(played.worst_raw > 4.0 * step, "{}", played.worst_raw);
    assert!(played.worst_jump <= step + 1e-4, "{}", played.worst_jump);
    assert!(played.seats[0].predictor.correcting() < 1e-3);
}

/// Without smoothing, what is shown is what is predicted, and jumps.
#[test]
fn without_smoothing_the_character_jumps() {
    let played = play(Config {
        smoothing: Smoothing::NONE,
        ..Config::DEFAULT
    });
    assert!(played.worst_jump > 4.0 * Smoothing::DEFAULT.step);
    assert_eq!(played.worst_jump, played.worst_raw);
}
