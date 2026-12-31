//! Two peers play a whole match over a simulated network at 100 ms, through a rollback session.
//! They end with the same state, never run more than 8 ticks again, and each one's journal replays
//! to its own hashes.

use kepler_duel::{Duel, Pad, Rules, State};
use kepler_netsim::{Chance, Impairments, Network, Side};
use kepler_replay::Game;
use kepler_rollback::{Config, Journal, Pads, Parting, Session};
use std::collections::BTreeMap;

/// Microseconds of one tick at 60 ticks a second.
const TICK: u64 = 16_667;

/// A seeded player: walks to the other, strikes when near, blocks and jumps now and then.
struct Bot {
    state: u64,
    pad: Pad,
}

impl Bot {
    fn new(seed: u64) -> Self {
        Bot {
            state: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
            pad: Pad::default(),
        }
    }

    fn draw(&mut self) -> u64 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        self.state
    }

    /// What it holds this frame, as it sees the game.
    fn next(&mut self, me: usize, state: &State) -> Pad {
        let draw = self.draw();
        // A human changes what it holds every few frames, not every frame.
        if !draw.is_multiple_of(4) {
            return self.pad;
        }
        let [a, b] = [state.fighters[me], state.fighters[1 - me]];
        let toward = b.x > a.x;
        let near = (b.x - a.x).abs() < 1000;
        self.pad = match (draw >> 8) % 10 {
            0..=3 if near => Pad {
                light: true,
                ..Pad::default()
            },
            4 | 5 if near => Pad {
                heavy: true,
                ..Pad::default()
            },
            6 => Pad {
                block: true,
                ..Pad::default()
            },
            7 => Pad {
                jump: true,
                right: toward,
                left: !toward,
                ..Pad::default()
            },
            8 => Pad {
                right: !toward,
                left: toward,
                ..Pad::default()
            },
            _ => Pad {
                right: toward,
                left: !toward,
                ..Pad::default()
            },
        };
        self.pad
    }
}

/// Replays a journal on a new game, and asserts that each tick gives the hash that it holds.
fn replay(journal: &Journal) -> usize {
    let mut duel = Duel::new(Rules::default());
    for (n, entry) in journal.ticks.iter().enumerate() {
        assert_eq!(entry.tick, n as u64);
        let pads: Vec<Pad> = entry
            .pads
            .iter()
            .map(|p| serde_json::from_value(p.clone()).unwrap())
            .collect();
        duel.pads(&pads);
        duel.tick().unwrap();
        assert_eq!(duel.world().hash().unwrap(), entry.hash, "tick {n}");
    }
    journal.ticks.len()
}

#[test]
fn two_peers_play_a_whole_match_at_100_ms_and_agree() {
    let lag = Impairments {
        delay: 100_000,
        jitter: 8_000,
        loss: Chance::percent(2),
        ..Impairments::NONE
    };
    let mut network = Network::symmetric(7, lag);
    let config = Config::new(2, 0);
    let mut sessions = [0, 1]
        .map(|me| Session::new(Duel::new(Rules::default()), Config { me, ..config }).unwrap());
    let mut bots = [Bot::new(1), Bot::new(2)];
    let mut hashes = [BTreeMap::new(), BTreeMap::new()];
    let mut most_rolled_back = 0;
    let sides = [Side::A, Side::B];
    let over = |s: &Session<Duel>| s.game().state().winner.is_some();
    let mut frame = 0;
    // Two minutes at most, and a second more once both see the end, so that it is confirmed.
    let mut after_end = 0;
    while after_end < 60 {
        assert!(frame < 60 * 120, "no winner after two minutes");
        network.advance_to(frame * TICK);
        frame += 1;
        for me in 0..2 {
            let link = &mut network.endpoint(sides[me]);
            let session = &mut sessions[me];
            session.receive(1 - me, link);
            let state = session.game().state();
            session.input(bots[me].next(me, &state));
            let advance = session.advance().unwrap();
            assert!(advance.desync.is_none(), "{:?}", advance.desync);
            most_rolled_back = most_rolled_back.max(advance.rolled_back);
            session.send(1 - me, link).unwrap();
            hashes[me].extend(session.take_hashes());
        }
        if sessions.iter().all(over) {
            after_end += 1;
        }
    }

    let stats = sessions.each_ref().map(Session::stats);
    assert!(most_rolled_back <= 8, "{most_rolled_back}");
    // The lag made the peers guess wrong, and they ran again.
    assert!(stats.iter().all(|s| s.rollbacks > 0), "{stats:?}");
    assert!(stats.iter().all(|s| s.checked > 0), "{stats:?}");

    let [a, b] = &hashes;
    let mut both = 0;
    for (tick, hash) in a {
        if let Some(other) = b.get(tick) {
            assert_eq!(hash, other, "tick {tick}");
            both += 1;
        }
    }
    assert!(both > 10, "{both}");

    // Both ended at the same state, in which somebody won two rounds.
    let [ga, gb] = sessions.each_ref().map(|s| s.game().state());
    assert_eq!(ga, gb);
    let winner = ga.winner.unwrap();
    assert_eq!(ga.fighters[winner].wins, 2);
    // Their worlds may still differ in the guessed pads of the last ticks, so the hashes to compare
    // are those of the confirmed ticks, in the journals.

    let journals = sessions.each_ref().map(Session::journal);
    assert!(matches!(journals[0].compare(journals[1]), Parting::Same(n) if n > 600));
    for journal in journals {
        // The confirmed ticks reach past the knock-out that ended the match.
        let ticks = replay(journal);
        let mut duel = Duel::new(Rules::default());
        for entry in &journal.ticks {
            let pads: Vec<Pad> = entry
                .pads
                .iter()
                .map(|p| serde_json::from_value(p.clone()).unwrap())
                .collect();
            duel.pads(&pads);
            duel.tick().unwrap();
        }
        assert_eq!(duel.state().winner, Some(winner), "{ticks} ticks");
    }
}
