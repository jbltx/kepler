//! The session's checks, one at a time.

mod common;

use common::{Fighters, Pad, Pair};
use kepler_netsim::{Channel, Impairments, Network, Side, Transport};
use kepler_rollback::{Config, Error, Session};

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
