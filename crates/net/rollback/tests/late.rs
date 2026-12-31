//! A late input makes a peer run again from its tick, and the result is that of a run that had it
//! in time.

mod common;

use common::{Fighters, Pad, Pair};
use kepler_netsim::{Impairments, Network};
use kepler_replay::Game;
use kepler_rollback::Config;

const STILL: Pad = Pad {
    walk: [0, 0],
    fire: false,
};
const LEFT: Pad = Pad {
    walk: [-1, 0],
    fire: true,
};

#[test]
fn a_late_input_rolls_back_to_the_run_that_had_it_in_time() {
    let mut pair = Pair::new(
        Network::symmetric(1, Impairments::NONE),
        [Fighters::new(), Fighters::new()],
        Config::new(2, 0),
    );
    for _ in 0..20 {
        pair.frame([STILL, STILL], [false, false]);
    }
    // A reads nothing for 5 frames while B walks: A guesses B stands still.
    for _ in 0..5 {
        pair.frame([STILL, LEFT], [true, false]);
    }
    let before = pair.sessions[0].stats();
    assert_eq!(before.rollbacks, 0);
    pair.frame([STILL, LEFT], [false, false]);
    let stats = pair.sessions[0].stats();
    assert_eq!(stats.rollbacks, 1, "{stats:?}");
    // B's first walk went to tick 20 + delay, and A ran up to 25 before it heard.
    assert_eq!(stats.most_rolled_back, 25 - 22);
    for _ in 0..10 {
        pair.frame([STILL, STILL], [false, false]);
    }

    let end = pair.sessions[0].tick();
    let in_time = pair.in_time(Fighters::new(), end);
    pair.agree();
    for (tick, hash) in &pair.hashes[0] {
        assert_eq!(in_time[tick], *hash, "tick {tick}");
    }
    assert_eq!(
        pair.sessions[0].game().world().hash().unwrap(),
        in_time[&(end - 1)]
    );
}
