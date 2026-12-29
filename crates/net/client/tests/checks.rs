//! The predictor's checks, one at a time, over a network with no impairment.

use kepler_arena::{Arena, DOCUMENTS, Input as Action, Setup};
use kepler_client::{Config, Error, Event, Predictor, Transport};
use kepler_delta::Encoder;
use kepler_ecs::World;
use kepler_netsim::{Impairments, Network, Side};
use kepler_replay::{Game, Header};
use kepler_server::{Host, Player};
use kepler_wire::{Refusal, Server};
use std::sync::Arc;

const TICK: u64 = 16_667;
const HEADER: Header = Header {
    build: 0,
    content: 0,
    scripts: 0,
    seed: 7,
};

fn setup() -> Arc<Setup> {
    Arc::new(Setup::from_texts(&DOCUMENTS).unwrap())
}

fn host(setup: &Arc<Setup>, most_players: usize) -> Host<Arena> {
    let config = kepler_server::Config {
        tick_micros: TICK as u32,
        most_players,
        ..kepler_server::Config::DEFAULT
    };
    Host::new(Arena::new(setup, 7), HEADER, config).unwrap()
}

struct Seat {
    network: Network,
    player: Player,
    predictor: Predictor<Arena>,
}

impl Seat {
    fn join(setup: &Arc<Setup>, host: &mut Host<Arena>, config: Config) -> Self {
        let mut network = Network::symmetric(3, Impairments::NONE);
        let player = host.connect();
        let mut predictor = Predictor::new(Arena::new(setup, 7), config);
        predictor.join(&mut network.endpoint(Side::B), 0).unwrap();
        Seat {
            network,
            player,
            predictor,
        }
    }

    /// One tick of the host at `step`, if `tick`, then a frame of the client.
    fn step(&mut self, host: &mut Host<Arena>, step: u64, tick: bool) -> Vec<Event> {
        let time = step * TICK;
        self.network.advance_to(time);
        host.receive(self.player, &mut self.network.endpoint(Side::A), time)
            .unwrap();
        if tick {
            host.tick(time).unwrap();
            if host.players().any(|p| p == self.player) {
                host.send(self.player, &mut self.network.endpoint(Side::A))
                    .unwrap();
            }
        }
        let link = &mut self.network.endpoint(Side::B);
        let events = self.predictor.receive(link, time).unwrap();
        self.predictor.advance(time).unwrap();
        self.predictor.send(link, time).unwrap();
        events
    }
}

#[test]
fn errors_say_what_happened() {
    let texts: Vec<String> = [
        Error::Wire(kepler_wire::Error::NotJoined),
        Error::Game(kepler_ecs::Error::NotASnapshot),
        Error::Unfit("no goblins".into()),
        Error::Encode("a map with keys that aren't text".into()),
        Error::NotReady,
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    assert_eq!(
        texts,
        [
            "the wire: the client hasn't joined",
            &format!("the game: {}", kepler_ecs::Error::NotASnapshot),
            "the server's state doesn't fit this game: no goblins",
            "an input that can't be encoded: a map with keys that aren't text",
            "no snapshot from the server yet",
        ]
    );
    assert_eq!(Config::default(), Config::DEFAULT);
    assert_eq!(
        kepler_client::Smoothing::default(),
        Config::DEFAULT.smoothing
    );
}

#[test]
fn before_the_first_snapshot_nothing_runs_and_no_input_goes() {
    let setup = setup();
    let mut predictor = Predictor::new(Arena::new(&setup, 7), Config::DEFAULT);
    assert!(matches!(
        predictor.input(Action::Move([1.0, 0.0])),
        Err(Error::NotReady)
    ));
    assert_eq!(predictor.advance(1_000_000).unwrap(), 0);
    let mut network = Network::symmetric(1, Impairments::NONE);
    predictor.send(&mut network.endpoint(Side::B), 0).unwrap();
    assert_eq!(network.in_flight(Side::A), 0);
    assert_eq!(predictor.lead(), None);
    assert_eq!(predictor.confirmed(), None);
    // Without a focus, nothing is shown or corrected.
    assert_eq!(predictor.shown(), None);
    assert_eq!(predictor.correcting(), 0.0);
}

#[test]
fn the_first_snapshot_is_loaded_and_the_client_runs_ahead() {
    let setup = setup();
    let mut host = host(&setup, 8);
    let mut seat = Seat::join(&setup, &mut host, Config::DEFAULT);
    let mut events = vec![];
    for step in 0..30 {
        events.extend(seat.step(&mut host, step, true));
    }
    assert!(matches!(events[0], Event::Welcome(_)), "{events:?}");
    assert!(matches!(events[1], Event::Loaded { .. }), "{events:?}");
    assert!(
        events[2..]
            .iter()
            .all(|e| matches!(e, Event::Confirmed { .. })),
        "{events:?}"
    );
    // No delay: the lead is the margin, and the client runs that far ahead of the tick that the
    // server's clock last started, the one before its next.
    assert_eq!(seat.predictor.lead(), Some(Config::DEFAULT.margin));
    assert_eq!(
        seat.predictor.tick(),
        host.next() - 1 + Config::DEFAULT.margin
    );

    // An input goes to the tick that runs next, and the server takes it there.
    let tick = seat.predictor.input(Action::Move([1.0, 0.0])).unwrap();
    assert_eq!(tick, seat.predictor.tick());
    for step in 30..40 {
        let events = seat.step(&mut host, step, true);
        assert!(
            events.iter().all(|e| matches!(e, Event::Confirmed { .. })),
            "{events:?}"
        );
    }
    assert_eq!(seat.predictor.wire().pending(), 0);
}

#[test]
fn past_the_window_the_client_waits() {
    let setup = setup();
    let mut host = host(&setup, 8);
    let config = Config {
        window: 10,
        ..Config::DEFAULT
    };
    let mut seat = Seat::join(&setup, &mut host, config);
    for step in 0..5 {
        seat.step(&mut host, step, true);
    }
    let confirmed = seat.predictor.confirmed().unwrap();
    // The server stops: the client runs a window past its last snapshot, a few ticks a frame.
    let ran: Vec<u64> = (5..15)
        .map(|step| {
            seat.step(&mut host, step, false);
            seat.predictor.tick()
        })
        .collect();
    assert_eq!(seat.predictor.tick(), confirmed + 10, "{ran:?}");
    assert!(ran.windows(2).all(|w| w[1] - w[0] <= config.most_ticks));
}

#[test]
fn a_full_server_refuses() {
    let setup = setup();
    let mut host = host(&setup, 0);
    let mut seat = Seat::join(&setup, &mut host, Config::DEFAULT);
    let events = seat.step(&mut host, 0, false);
    assert!(
        matches!(events[..], [Event::Refused(Refusal::Full)]),
        "{events:?}"
    );
}

#[test]
fn reliable_messages_and_damage_come_through() {
    let setup = setup();
    let mut host = host(&setup, 8);
    let mut seat = Seat::join(&setup, &mut host, Config::DEFAULT);
    seat.step(&mut host, 0, true);
    host.send_reliable(
        seat.player,
        &mut seat.network.endpoint(Side::A),
        b"gg".to_vec(),
    )
    .unwrap();
    seat.network
        .endpoint(Side::A)
        .send(kepler_netsim::Channel::Datagram, vec![0])
        .unwrap();
    let events = seat.step(&mut host, 1, false);
    assert!(
        matches!(&events[..], [Event::Reliable(b), Event::Dropped(_)] if b == b"gg"),
        "{events:?}"
    );
}

/// A snapshot of another game: the world refuses it and stays as it was, and it isn't kept.
#[test]
fn a_snapshot_that_doesnt_load_is_dropped() {
    let setup = setup();
    let mut server = Server::new(TICK as u32, 8);
    let mut network = Network::symmetric(5, Impairments::NONE);
    let player = server.connect();
    let mut predictor = Predictor::new(Arena::new(&setup, 7), Config::DEFAULT);
    predictor.join(&mut network.endpoint(Side::B), 0).unwrap();
    server
        .receive(player, &mut network.endpoint(Side::A), 0)
        .unwrap();
    let other = World::new();
    let encoder = Encoder::new(other.save().unwrap()).unwrap();
    server
        .send_snapshot(player, &mut network.endpoint(Side::A), &encoder)
        .unwrap();
    let before = predictor.game().world().hash().unwrap();
    let events = predictor
        .receive(&mut network.endpoint(Side::B), 0)
        .unwrap();
    assert!(
        matches!(
            events[..],
            [
                Event::Welcome(_),
                Event::Dropped(kepler_wire::Error::Damaged(_))
            ]
        ),
        "{events:?}"
    );
    assert_eq!(predictor.confirmed(), None);
    assert_eq!(predictor.wire().newest(), None);
    assert_eq!(predictor.game().world().hash().unwrap(), before);
}

fn hero(arena: &Arena) -> Option<[f32; 3]> {
    let actor = arena.actors().find(|actor| actor.is_player)?;
    actor.position.map(|p| [p.x, p.y, p.z])
}

/// Two snapshots in one frame, the newer first: the client keeps the newer. That first load
/// isn't a correction, so the hero shows where it is at once.
#[test]
fn of_snapshots_out_of_order_the_newest_counts() {
    let setup = setup();
    let mut server = Server::new(TICK as u32, 8);
    let mut network = Network::symmetric(5, Impairments::NONE);
    let player = server.connect();
    // A snap so long that only the fix keeps the first load from sliding.
    let config = Config {
        smoothing: kepler_client::Smoothing {
            snap: f32::MAX,
            ..Config::DEFAULT.smoothing
        },
        ..Config::DEFAULT
    };
    let mut predictor = Predictor::new(Arena::new(&setup, 7), config).with_focus(hero);
    let placeholder = predictor.predicted();
    predictor.join(&mut network.endpoint(Side::B), 0).unwrap();
    server
        .receive(player, &mut network.endpoint(Side::A), 0)
        .unwrap();
    let mut game = Arena::new(&setup, 7);
    game.tick().unwrap();
    let older = Encoder::new(game.world().save().unwrap()).unwrap();
    let older_tick = older.tick();
    // The hero runs away from where the client's game has it before any snapshot.
    for _ in 0..30 {
        game.input(&Action::Move([0.0, 1.0])).unwrap();
        game.tick().unwrap();
    }
    let newer = Encoder::new(game.world().save().unwrap()).unwrap();
    let newer_tick = newer.tick();
    assert!(newer_tick > older_tick);
    let link = &mut network.endpoint(Side::A);
    server.send_snapshot(player, link, &newer).unwrap();
    server.send_snapshot(player, link, &older).unwrap();
    let events = predictor
        .receive(&mut network.endpoint(Side::B), 0)
        .unwrap();
    assert!(
        matches!(events[..], [Event::Welcome(_), Event::Loaded { tick }] if tick == newer_tick),
        "{events:?}"
    );
    assert_eq!(predictor.confirmed(), Some(newer_tick));
    assert_eq!(predictor.wire().newest(), Some(newer_tick));
    assert_ne!(predictor.predicted(), placeholder);
    assert_eq!(predictor.correcting(), 0.0);
    assert_eq!(predictor.shown(), predictor.predicted());
}
