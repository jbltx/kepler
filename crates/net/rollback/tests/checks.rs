//! The session's checks, one at a time.

mod common;

use common::{Pad, Pair, Rivals, TICK};
use kepler_ecs::{Resource, Schedule, World};
use kepler_netsim::{Channel, Impairments, Network, Side, Transport};
use kepler_replay::Game;
use kepler_rollback::{Config, Error, Pads, Session};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::marker::PhantomData;

const STILL: Pad = Pad {
    walk: [0, 0],
    fire: false,
};

#[test]
fn a_config_that_cant_work_is_refused() {
    for config in [
        Config::new(2, 2),
        Config::new(0, 0),
        Config {
            window: 0,
            ..Config::new(2, 0)
        },
        Config {
            most_pads: 0,
            ..Config::new(2, 0)
        },
    ] {
        let refused = Session::new(Rivals::new(), config);
        assert!(matches!(refused, Err(Error::Config(_))), "{config:?}");
    }
}

#[test]
fn a_session_waits_once_the_window_is_full() {
    let mut session = Session::new(Rivals::new(), Config::new(2, 0)).unwrap();
    // Nobody else sends: the first 2 ticks are known, then 8 more are guessed.
    let ran: Vec<bool> = (0..12).map(|_| session.advance().unwrap().ran).collect();
    assert_eq!(ran.iter().filter(|r| **r).count(), 10);
    assert_eq!(session.tick(), 10);
    assert_eq!(session.confirmed(), 2);
    assert_eq!(session.stats().waited, 2);
    // Ticks 0 and 1 had every input.
    assert_eq!(session.take_hashes().len(), 2);
    // Ticks without a local input held the last one. Inputs go up to the delay past the next tick.
    let ticks: Vec<_> = (0..4).map(|_| session.input(STILL)).collect();
    assert_eq!(ticks, [Some(10), Some(11), Some(12), None]);
}

#[test]
fn a_datagram_of_something_else_is_dropped() {
    let mut network = Network::symmetric(1, Impairments::NONE);
    let mut session = Session::new(Rivals::new(), Config::new(2, 0)).unwrap();
    let mut b = network.endpoint(Side::B);
    b.send(Channel::Datagram, b"hello".to_vec()).unwrap();
    b.send(Channel::Message, b"{}".to_vec()).unwrap();
    let mut other = Session::new(Rivals::new(), Config::new(3, 2)).unwrap();
    // From player 2, while the session reads player 1.
    other.send(0, &mut network.endpoint(Side::B)).unwrap();
    assert_eq!(session.receive(1, &mut network.endpoint(Side::A)), 0);
    assert_eq!(session.stats().dropped, 3);
}

#[test]
fn inputs_that_dont_fit_one_datagram_go_over_several() {
    let small = Impairments {
        mtu: 120,
        ..Impairments::NONE
    };
    let mut pair = Pair::new(
        Network::symmetric(1, small),
        [Rivals::new(), Rivals::new()],
        Config {
            window: 60,
            ..Config::new(2, 0)
        },
    );
    // B hears nothing for a while, so A's datagrams carry more and more inputs.
    let fire = Pad {
        walk: [1, -1],
        fire: true,
    };
    for _ in 0..40 {
        pair.frame([fire, STILL], [false, true]);
    }
    // A datagram holds about 2 pads: the 40 that B lacks go over many.
    for _ in 0..10 {
        pair.frame([STILL, STILL], [false, false]);
    }
    let agree = pair.agree();
    assert!(agree > 45, "{agree}");
}

#[test]
fn a_frame_without_a_local_input_holds_the_last() {
    let mut pair = Pair::new(
        Network::symmetric(1, Impairments::NONE),
        [Rivals::new(), Rivals::new()],
        Config::new(2, 0),
    );
    let walk = Pad {
        walk: [1, 0],
        fire: false,
    };
    pair.frame([walk, STILL], [false, false]);
    // A gives nothing for a while: its tick runs with the last walk.
    for _ in 0..10 {
        pair.sessions[0].advance().unwrap();
        pair.frame([walk, STILL], [false, false]);
    }
    let a = pair.sessions[0].tick();
    for _ in 0..20 {
        pair.frame([walk, STILL], [false, false]);
    }
    assert!(a > 10);
    assert!(pair.agree() > 30);
}

#[test]
fn most_pads_limits_each_datagram_not_the_send() {
    let mut network = Network::symmetric(1, Impairments::NONE);
    let config = Config {
        most_pads: 1,
        ..Config::new(2, 0)
    };
    let mut a = Session::new(Rivals::new(), config).unwrap();
    let mut b = Session::new(Rivals::new(), Config { me: 1, ..config }).unwrap();
    for _ in 0..4 {
        a.input(STILL);
        a.advance().unwrap();
    }
    // B has acked none of A's inputs for ticks 2 to 5: each goes in its own datagram.
    a.send(1, &mut network.endpoint(Side::A)).unwrap();
    network.advance(TICK);
    assert_eq!(b.receive(0, &mut network.endpoint(Side::B)), 4);
}

#[test]
fn a_packet_whose_ticks_overflow_is_dropped() {
    let mut network = Network::symmetric(1, Impairments::NONE);
    let mut session = Session::new(Rivals::new(), Config::new(2, 0)).unwrap();
    for first in [u64::MAX, u64::MAX - 1] {
        let packet = format!(
            r#"{{"from":1,"ack":0,"first":{first},"pads":[{{"walk":[0,0],"fire":false}},{{"walk":[0,0],"fire":false}}]}}"#
        );
        network
            .endpoint(Side::B)
            .send(Channel::Datagram, packet.into_bytes())
            .unwrap();
    }
    network.advance(TICK);
    assert_eq!(session.receive(1, &mut network.endpoint(Side::A)), 0);
    assert_eq!(session.stats().dropped, 2);
}

/// A game that only keeps the bits of the pads it was given.
struct Plain<P> {
    world: World,
    pad: PhantomData<P>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Held {
    bits: Vec<u32>,
}

impl Resource for Held {
    const NAME: &str = "test.held";
}

impl<P> Plain<P> {
    fn new() -> Self {
        let mut world = World::new();
        world.set_resource(Held { bits: vec![] });
        Plain {
            world,
            pad: PhantomData,
        }
    }
}

impl<P> Game for Plain<P> {
    const NAME: &'static str = "plain";
    type Input = ();
    type Error = String;

    fn input(&mut self, (): &()) -> Result<(), String> {
        Ok(())
    }

    fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
        Schedule::new().tick(&mut self.world)
    }

    fn world(&self) -> &World {
        &self.world
    }

    fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }
}

impl Pads for Plain<f32> {
    type Pad = f32;

    fn pads(&mut self, pads: &[f32]) {
        self.world.resource_mut::<Held>().bits = pads.iter().map(|p| p.to_bits()).collect();
    }
}

/// A pad that serde can read and write, but not as JSON: its map's keys are tuples.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Odd(BTreeMap<(u8, u8), u8>);

impl Pads for Plain<Odd> {
    type Pad = Odd;

    fn pads(&mut self, _: &[Odd]) {}
}

#[test]
fn a_real_pad_with_other_bits_than_the_guess_runs_again() {
    let mut session = Session::new(Plain::<f32>::new(), Config::new(2, 0)).unwrap();
    // Ticks 0 to 2 run, tick 2 with the guess 0.0 for player 1.
    for _ in 0..3 {
        session.advance().unwrap();
    }
    let mut network = Network::symmetric(1, Impairments::NONE);
    let packet = br#"{"from":1,"ack":0,"first":2,"pads":[-0.0]}"#;
    network
        .endpoint(Side::B)
        .send(Channel::Datagram, packet.to_vec())
        .unwrap();
    network.advance(TICK);
    assert_eq!(session.receive(1, &mut network.endpoint(Side::A)), 1);
    // `-0.0 == 0.0`, but the game can tell them apart: tick 2 runs again.
    assert_eq!(session.advance().unwrap().rolled_back, 1);
}

#[test]
fn a_pad_that_cant_be_json_is_an_error() {
    let mut network = Network::symmetric(1, Impairments::NONE);
    let mut session = Session::new(Plain::<Odd>::new(), Config::new(2, 0)).unwrap();
    session.input(Odd(BTreeMap::from([((1, 2), 3)])));
    let sent = session.send(1, &mut network.endpoint(Side::A));
    assert!(matches!(sent, Err(Error::Encode(_))), "{sent:?}");
}

/// Sends `packet` to player 0 as player 1 does, at once.
fn forged(session: &mut Session<Rivals>, packet: &str) -> usize {
    let mut network = Network::symmetric(1, Impairments::NONE);
    let bytes = packet.as_bytes().to_vec();
    let mut link = network.endpoint(Side::B);
    link.send(Channel::Datagram, bytes).unwrap();
    network.advance(TICK);
    session.receive(1, &mut network.endpoint(Side::A))
}

/// A correction alone runs the wrong guess again, up to the same tick. The next `advance` has
/// nothing left to correct.
#[test]
fn a_correction_goes_no_further_than_the_present() {
    let mut session = Session::new(Rivals::new(), Config::new(2, 0)).unwrap();
    for _ in 0..5 {
        session.advance().unwrap();
    }
    assert_eq!(session.correct().unwrap(), 0);
    let before = session.game().world().hash().unwrap();
    let walk = r#"{"from":1,"ack":0,"first":2,"pads":[{"walk":[1,0],"fire":false}]}"#;
    assert_eq!(forged(&mut session, walk), 1);
    assert_eq!(session.correct().unwrap(), 3);
    assert_eq!(session.tick(), 5);
    assert_ne!(session.game().world().hash().unwrap(), before);
    let advance = session.advance().unwrap();
    assert_eq!((advance.rolled_back, advance.ran), (0, true));
    assert_eq!(session.stats().rollbacks, 1);
}

#[test]
fn a_session_says_whom_it_waits_for() {
    let mut session = Session::new(Plain::<f32>::new(), Config::new(3, 1)).unwrap();
    let mut network = Network::symmetric(1, Impairments::NONE);
    let still = br#"{"from":2,"ack":0,"first":2,"pads":[0.0]}"#;
    let mut link = network.endpoint(Side::B);
    link.send(Channel::Datagram, still.to_vec()).unwrap();
    network.advance(TICK);
    assert_eq!(session.receive(2, &mut network.endpoint(Side::A)), 1);
    for _ in 0..10 {
        assert_eq!(session.waits_for(), None);
        assert!(session.advance().unwrap().ran);
    }
    assert_eq!(session.waits_for(), Some(0), "player 2 sent one more");
    assert!(!session.advance().unwrap().ran);
}

/// Nobody to wait for.
#[test]
fn a_session_of_one_never_waits() {
    let mut session = Session::new(Rivals::new(), Config::new(1, 0)).unwrap();
    for _ in 0..50 {
        assert!(session.advance().unwrap().ran);
    }
    assert_eq!((session.waits_for(), session.early()), (None, 0));
}

/// A peer that sends its inputs far ahead fills no memory: those past what a peer can run are
/// dropped, however they come.
#[test]
fn inputs_far_ahead_are_dropped() {
    let mut session = Session::new(Rivals::new(), Config::new(2, 0)).unwrap();
    let pads = vec![r#"{"walk":[0,0],"fire":false}"#; 30].join(",");
    let mut taken = 0;
    for packet in 0..100 {
        let first = 2 + packet * 30;
        let bytes = format!(r#"{{"from":1,"ack":0,"first":{first},"pads":[{pads}]}}"#);
        taken += forged(&mut session, &bytes);
    }
    // Ticks 2 to 1024.
    assert_eq!(taken, 1023);
}

/// A peer that never acknowledges ours, but goes on with its own, makes the session wait rather
/// than keep and send more and more of them.
#[test]
fn a_peer_that_acknowledges_nothing_is_waited_for() {
    let mut session = Session::new(Rivals::new(), Config::new(2, 0)).unwrap();
    let mut ran = 0;
    for tick in 0..100 {
        let first = tick + 2;
        let bytes = format!(
            r#"{{"from":1,"ack":0,"first":{first},"pads":[{{"walk":[0,0],"fire":false}}]}}"#
        );
        forged(&mut session, &bytes);
        ran += u64::from(session.advance().unwrap().ran);
    }
    // Two windows and delays past the 2 ticks that need no input, and one.
    assert_eq!(ran, 23);
    assert_eq!(session.waits_for(), Some(1));
}

/// A starts 6 frames before B, over a lag of 3 ticks. Each sees itself ahead by the lag, and what
/// they say of it gives the 6.
#[test]
fn a_session_knows_how_far_it_is_ahead_whatever_the_lag() {
    let lag = Impairments {
        delay: 3 * TICK,
        ..Impairments::NONE
    };
    let mut network = Network::symmetric(1, lag);
    let config = Config {
        window: 20,
        ..Config::new(2, 0)
    };
    let mut a = Session::new(Rivals::new(), config).unwrap();
    let mut b = Session::new(Rivals::new(), Config { me: 1, ..config }).unwrap();
    for frame in 0..40 {
        network.advance_to(frame * TICK);
        a.receive(1, &mut network.endpoint(Side::A));
        a.input(STILL);
        a.advance().unwrap();
        a.send(1, &mut network.endpoint(Side::A)).unwrap();
        if frame >= 6 {
            b.receive(0, &mut network.endpoint(Side::B));
            b.input(STILL);
            b.advance().unwrap();
            b.send(0, &mut network.endpoint(Side::B)).unwrap();
        }
    }
    assert_eq!((a.early(), b.early()), (6, -6));
    // What a broken peer says counts for no more than a peer can be ahead.
    let liar = format!(
        r#"{{"from":1,"ack":0,"first":9,"pads":[],"lead":{}}}"#,
        i64::MIN
    );
    forged(&mut a, &liar);
    assert!(a.early() < 40, "{}", a.early());
}

/// The caller takes the entries as they come, and a hash that comes late is still compared.
#[test]
fn taken_entries_are_the_whole_journal() {
    let lag = Impairments {
        delay: 5 * TICK,
        ..Impairments::NONE
    };
    let config = Config {
        check: 1,
        ..Config::new(2, 0)
    };
    let games = || [Rivals::new(), Rivals::new()];
    let mut kept = Pair::new(Network::symmetric(3, lag), games(), config);
    let mut took = Pair::new(Network::symmetric(3, lag), games(), config);
    let mut entries = vec![];
    for frame in 0..1300 {
        let walk = Pad {
            walk: [i8::from(frame % 20 < 10), 0],
            fire: false,
        };
        kept.frame([walk, STILL], [false, false]);
        took.frame([walk, STILL], [false, false]);
        entries.extend(took.sessions[0].take_entries());
        assert!(took.sessions[0].journal().ticks.is_empty());
    }
    assert!(entries.len() > 1200);
    assert_eq!(entries, kept.sessions[0].journal().ticks);
    let checked = took.sessions[0].stats().checked;
    assert!(checked > 1200, "{checked}");
    assert_eq!(checked, kept.sessions[0].stats().checked);
}
