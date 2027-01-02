//! Two peers play the neutral project in `tests/project` through `kepler-rollback`, over
//! `kepler-netsim` at 100 ms each way with jitter and 2 % loss. The pilot pushes, the helper pulls,
//! each now and then, and the helper sends an action the project lacks too. Every tick that both
//! confirmed must have the same hash on both, and the hash of one runtime that had every pad in
//! time.

use std::collections::BTreeMap;
use std::path::Path;

use kepler_netsim::{Chance, Impairments, Network, Side};
use kepler_project::Project;
use kepler_replay::Game;
use kepler_rollback::{Config, Pads, Session};
use kepler_runtime::{Pad, Runtime};
use kepler_script::Script;

const SEED: u64 = 7;
/// 60 ticks a second.
const TICK: u64 = 16_667;
/// Ten seconds: the ball rests, and the box has gone through the region and stopped.
const FRAMES: u64 = 600;
const SIDES: [Side; 2] = [Side::A, Side::B];

fn project() -> Project {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/project");
    kepler_project::load(&folder).unwrap_or_else(|problems| panic!("{problems:#?}"))
}

fn start(project: &Project) -> Runtime {
    let script = Script::native(kepler_runtime_test_drift::SCRIPT).unwrap();
    let scripts = BTreeMap::from([("drift".to_string(), (script, 1))]);
    Runtime::new(project, scripts, SEED).unwrap()
}

fn lag() -> Impairments {
    Impairments {
        delay: 100_000,
        jitter: 8_000,
        loss: Chance::percent(2),
        ..Impairments::NONE
    }
}

/// What a player holds at `frame`: the pilot pushes, the helper pulls, each for a while now and
/// then. The helper holds `Jump`, which the project lacks, for a while too.
fn held(player: usize, frame: u64) -> Pad {
    let pad = |name: &str, value: f64| Pad::from([(name.to_owned(), value)]);
    match (player, frame % 50) {
        (0, 5..15) => pad("Push", 0.5),
        (1, 20..30) => pad("Pull", 0.25),
        (1, 35..40) => pad("Jump", 9.0),
        _ => Pad::new(),
    }
}

/// The pads of each player, by the tick they went to, and the hash of each tick that each peer
/// confirmed.
struct Played {
    given: [BTreeMap<u64, Pad>; 2],
    hashes: [BTreeMap<u64, u64>; 2],
    sessions: [Session<Runtime>; 2],
}

fn play(project: &Project) -> Played {
    let mut network = Network::symmetric(3, lag());
    let session = |me| Session::new(start(project), Config::new(2, me)).unwrap();
    let mut played = Played {
        given: [BTreeMap::new(), BTreeMap::new()],
        hashes: [BTreeMap::new(), BTreeMap::new()],
        sessions: [session(0), session(1)],
    };
    for frame in 0..FRAMES {
        network.advance_to(frame * TICK);
        for me in 0..2 {
            let other = 1 - me;
            let link = &mut network.endpoint(SIDES[me]);
            let session = &mut played.sessions[me];
            session.receive(other, link);
            let pad = held(me, frame);
            if let Some(tick) = session.input(pad.clone()) {
                played.given[me].insert(tick, pad);
            }
            let advance = session.advance().unwrap();
            assert_eq!(advance.desync, None, "frame {frame}");
            session.send(other, link).unwrap();
            played.hashes[me].extend(session.take_hashes());
        }
    }
    played
}

/// One runtime that takes each player's pads in time: the hash after each tick, and the runtime.
fn in_time(project: &Project, given: &[BTreeMap<u64, Pad>; 2]) -> (BTreeMap<u64, u64>, Runtime) {
    let mut runtime = start(project);
    let mut last = [Pad::new(), Pad::new()];
    let mut hashes = BTreeMap::new();
    for tick in 0..FRAMES {
        for (player, given) in given.iter().enumerate() {
            if let Some(pad) = given.get(&tick) {
                last[player].clone_from(pad);
            }
        }
        runtime.pads(&last);
        runtime.tick().unwrap();
        hashes.insert(tick, runtime.world().hash().unwrap());
    }
    (hashes, runtime)
}

#[test]
fn peers_agree_on_every_confirmed_tick_of_a_project_over_lag_and_loss() {
    let project = project();
    let played = play(&project);
    let [a, b] = &played.hashes;
    let both: Vec<u64> = a
        .keys()
        .filter(|tick| b.contains_key(tick))
        .copied()
        .collect();
    assert!(
        both.len() as u64 > FRAMES - 30,
        "only {} ticks confirmed on both",
        both.len()
    );
    let (alone, runtime) = in_time(&project, &played.given);
    for tick in &both {
        assert_eq!(a[tick], b[tick], "the peers differ after tick {tick}");
        assert_eq!(
            a[tick], alone[tick],
            "tick {tick} differs from a run in time"
        );
    }
    // The last tick that both confirmed: they end with equal hashes.
    let last = both.last().unwrap();
    assert_eq!(a[last], b[last]);

    // The pads arrived and moved the offset: one each tick, a push of 0.5 for 10 ticks and a pull
    // of 0.25 for 10 in each 50. `Jump` counted as nothing.
    let offset = runtime.values("drift.offset").unwrap()[0];
    // The input delay moves each pad 2 ticks later, still inside the run.
    let rounds = FRAMES as f64 / 50.0;
    assert_eq!(offset, FRAMES as f64 + rounds * (5.0 - 2.5));
    // Guesses were wrong now and then, and ran again.
    let stats = played.sessions[0].stats();
    assert!(stats.rollbacks > 10, "{stats:?}");
    assert!(stats.checked > 10, "{stats:?}");
}
