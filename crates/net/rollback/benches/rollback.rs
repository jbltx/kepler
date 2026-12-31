//! Rolling back 8 ticks of the test game, which must fit in one frame at 60 frames a second.
//! `cargo bench -p kepler-rollback` runs it once and prints the time.

use std::hint::black_box;
use std::time::Instant;

#[path = "../tests/common/mod.rs"]
mod common;

use common::{Pad, TICK, Walkers};
use kepler_netsim::{Impairments, Network, Side};
use kepler_rollback::{Config, Session};

const STILL: Pad = Pad {
    walk: [0, 0],
    fire: false,
};
const WALK: Pad = Pad {
    walk: [1, 0],
    fire: true,
};

/// A session of player 0's that guessed 8 ticks of player 1's wrong, and the network that holds
/// player 1's real inputs for them.
fn guessed_wrong() -> (Session<Walkers>, Network) {
    let config = Config::new(2, 0);
    let mut sessions = [
        Session::new(Walkers::new(), config).unwrap(),
        Session::new(Walkers::new(), Config { me: 1, ..config }).unwrap(),
    ];
    let mut network = Network::symmetric(1, Impairments::NONE);
    let sides = [Side::A, Side::B];
    for frame in 0..40 {
        network.advance_to(frame * TICK);
        // Player 1 walks from frame 29, and player 0 hears nothing from frame 30: it has the
        // inputs up to the walk, and guesses the whole window of 8 ticks wrong.
        let deaf = frame >= 30;
        let walks = frame >= 29;
        for me in 0..2 {
            let link = &mut network.endpoint(sides[me]);
            let session = &mut sessions[me];
            if !(deaf && me == 0) {
                session.receive(1 - me, link);
            }
            session.input(if walks && me == 1 { WALK } else { STILL });
            session.advance().unwrap();
            session.send(1 - me, link).unwrap();
        }
    }
    let [session, _] = sessions;
    (session, network)
}

#[inline(never)]
fn bench_rollback_8_ticks_of_the_test_game(
    session: &mut Session<Walkers>,
    network: &mut Network,
) -> u64 {
    session.receive(1, &mut network.endpoint(Side::A));
    session.advance().unwrap().rolled_back
}

fn main() {
    let (mut session, mut network) = guessed_wrong();
    network.advance(TICK);
    let start = Instant::now();
    let rolled_back =
        bench_rollback_8_ticks_of_the_test_game(black_box(&mut session), &mut network);
    let took = start.elapsed();
    assert_eq!(rolled_back, 8);
    println!("rolled back {rolled_back} ticks of the test game and ran 1 more in {took:?}");
    #[cfg(not(debug_assertions))]
    assert!(
        took.as_micros() < u128::from(TICK),
        "{took:?} is more than a frame"
    );
}
