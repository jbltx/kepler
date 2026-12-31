//! Two peers play over `kepler-netsim` at 100 ms each way, with jitter and 2 % loss, with random
//! inputs. Every tick that both confirmed must have the same hash on both, and the hash of one
//! game that had every input in time.

mod common;

use common::{Fighters, Pair, Player, Walkers};
use kepler_netsim::{Chance, Impairments, Network};
use kepler_rollback::Config;

fn lag() -> Impairments {
    Impairments {
        delay: 100_000,
        jitter: 8_000,
        loss: Chance::percent(2),
        ..Impairments::NONE
    }
}

fn play<G: kepler_rollback::Pads<Pad = common::Pad>>(
    pair: &mut Pair<G>,
    frames: u64,
    seed: u64,
) -> u64 {
    let mut players = [Player::new(seed), Player::new(seed + 1)];
    for _ in 0..frames {
        let pads = [players[0].next(), players[1].next()];
        pair.frame(pads, [false, false]);
    }
    pair.agree() as u64
}

#[test]
fn fighters_agree_on_every_confirmed_tick_over_lag_and_loss() {
    let frames = 4000;
    let mut pair = Pair::new(
        Network::symmetric(3, lag()),
        [Fighters::new(), Fighters::new()],
        Config::new(2, 0),
    );
    let both = play(&mut pair, frames, 11);
    assert!(both > frames - 30, "only {both} ticks confirmed on both");
    let in_time = pair.in_time(Fighters::new(), frames);
    for (tick, hash) in &pair.hashes[0] {
        assert_eq!(
            in_time[tick], *hash,
            "tick {tick} differs from a run in time"
        );
    }
    let stats = pair.sessions[0].stats();
    assert!(stats.rollbacks > 100, "{stats:?}");
    assert!(pair.most_rolled_back <= 8, "{}", pair.most_rolled_back);
}

#[test]
fn walkers_agree_on_every_confirmed_tick_over_lag_and_loss() {
    let frames = 2000;
    let mut pair = Pair::new(
        Network::symmetric(5, lag()),
        [Walkers::new(), Walkers::new()],
        Config::new(2, 0),
    );
    let both = play(&mut pair, frames, 21);
    assert!(both > frames - 30, "only {both} ticks confirmed on both");
    let mut playing = 0;
    let in_time = pair.in_time_seeing(Walkers::new(), frames, |game| {
        playing += u64::from(game.playing());
    });
    // Rounds end and start again, so nearly every tick still walks and draws.
    assert!(
        playing > frames * 9 / 10,
        "only {playing} of {frames} ticks in a round that goes on"
    );
    for (tick, hash) in &pair.hashes[1] {
        assert_eq!(
            in_time[tick], *hash,
            "tick {tick} differs from a run in time"
        );
    }
    assert!(pair.sessions[1].stats().rollbacks > 50);
}
