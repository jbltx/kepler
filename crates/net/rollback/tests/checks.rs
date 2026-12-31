//! The session's checks, one at a time.

mod common;

use common::{Fighters, Pad, Pair, TICK};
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
        let refused = Session::new(Fighters::new(), config);
        assert!(matches!(refused, Err(Error::Config(_))), "{config:?}");
    }
}

#[test]
fn a_session_waits_once_the_window_is_full() {
    let mut session = Session::new(Fighters::new(), Config::new(2, 0)).unwrap();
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
    let mut session = Session::new(Fighters::new(), Config::new(2, 0)).unwrap();
    let mut b = network.endpoint(Side::B);
    b.send(Channel::Datagram, b"hello".to_vec()).unwrap();
    b.send(Channel::Message, b"{}".to_vec()).unwrap();
    let mut other = Session::new(Fighters::new(), Config::new(3, 2)).unwrap();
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
        [Fighters::new(), Fighters::new()],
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
        [Fighters::new(), Fighters::new()],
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
    let mut a = Session::new(Fighters::new(), config).unwrap();
    let mut b = Session::new(Fighters::new(), Config { me: 1, ..config }).unwrap();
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
    let mut session = Session::new(Fighters::new(), Config::new(2, 0)).unwrap();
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
