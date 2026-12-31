//! A server and its clients, through the network simulator. A is the server's end of each link, B
//! the client's. Time is in microseconds.

use kepler_delta::Encoder;
use kepler_netsim::{Chance, Channel, Impairments, Network, Side, Transport};
use kepler_wire::{
    Client, ClientEvent, Error, Event, Input, MAX_INPUT, Message, Player, Refusal, Server, Time,
    VERSION,
};

const TICK: u32 = 16_667;

/// Runs both ends until nothing is in flight, and returns the server's events.
fn settle(
    network: &mut Network,
    server: &mut Server,
    player: Player,
    client: &mut Client,
) -> (Vec<Event>, Vec<ClientEvent>) {
    let (mut events, mut client_events) = (vec![], vec![]);
    loop {
        let now = network.now();
        events.extend(
            server
                .receive(player, &mut network.endpoint(Side::A), now)
                .unwrap(),
        );
        client_events.extend(client.receive(&mut network.endpoint(Side::B), now));
        let next = [network.next_arrival(Side::A), network.next_arrival(Side::B)]
            .into_iter()
            .flatten()
            .min();
        match next {
            Some(at) => network.advance_to(at.max(now)),
            None => return (events, client_events),
        }
    }
}

fn joined() -> (Network, Server, Player, Client) {
    let mut network = Network::symmetric(
        1,
        Impairments {
            delay: 20_000,
            ..Impairments::NONE
        },
    );
    let mut server = Server::new(TICK, 4);
    let player = server.connect();
    let mut client = Client::new();
    client.join(&mut network.endpoint(Side::B), 0).unwrap();
    let (events, client_events) = settle(&mut network, &mut server, player, &mut client);
    assert_eq!(events, [Event::Joined]);
    assert!(matches!(client_events[..], [ClientEvent::Welcome(_)]));
    (network, server, player, client)
}

fn snapshot(tick: u64) -> Vec<u8> {
    let mut world = kepler_ecs::World::new();
    let schedule = kepler_ecs::Schedule::new();
    for _ in 0..tick {
        schedule.tick(&mut world).unwrap();
    }
    world.save().unwrap()
}

#[test]
fn a_client_joins_and_learns_the_servers_clock() {
    let mut network = Network::symmetric(
        1,
        Impairments {
            delay: 20_000,
            ..Impairments::NONE
        },
    );
    let mut server = Server::new(TICK, 4);
    // The server started 5 s before the client, and ran tick 300 at 5 s.
    network.advance_to(5_000_000);
    server.ticked(300, 5_000_000);
    let player = server.connect();
    assert_eq!(player, Player(0));
    let mut client = Client::new();
    assert!(client.welcome().is_none() && client.clock().is_none());
    // The client's clock reads 0 when the server's reads 5 s.
    let start = network.now();
    client.join(&mut network.endpoint(Side::B), 0).unwrap();
    let mut client_events = vec![];
    let mut events = vec![];
    while client.welcome().is_none() {
        let at = [network.next_arrival(Side::A), network.next_arrival(Side::B)]
            .into_iter()
            .flatten()
            .min()
            .unwrap();
        network.advance_to(at);
        let now = network.now();
        events.extend(
            server
                .receive(player, &mut network.endpoint(Side::A), now)
                .unwrap(),
        );
        client_events.extend(client.receive(&mut network.endpoint(Side::B), now - start));
    }
    assert_eq!(events, [Event::Joined]);
    let welcome = *client.welcome().unwrap();
    assert!(matches!(client_events[..], [ClientEvent::Welcome(w)] if w == welcome));
    assert_eq!(client.refusal(), None);
    assert_eq!(welcome.player, player);
    assert_eq!(welcome.tick, 300);
    assert_eq!(welcome.tick_micros, TICK);
    let clock = client.clock().unwrap();
    assert_eq!(clock.round_trip(), 40_000);
    assert_eq!(clock.server_time(40_000), 5_040_000);
    assert_eq!(clock.server_tick(40_000), 302);
    assert_eq!(server.players().collect::<Vec<_>>(), [player]);
}

#[test]
fn pings_keep_the_clock_on_the_server() {
    let (mut network, mut server, player, mut client) = joined();
    // The link gets faster: the shorter round trips win.
    let mut fast = Network::symmetric(
        2,
        Impairments {
            delay: 5_000,
            jitter: 2_000,
            ..Impairments::NONE
        },
    );
    fast.advance_to(network.now());
    network = fast;
    // The client pings every 250 ms.
    for _ in 0..2_000 {
        let now = network.now();
        client.send(&mut network.endpoint(Side::B), now).unwrap();
        server
            .receive(player, &mut network.endpoint(Side::A), now)
            .unwrap();
        client.receive(&mut network.endpoint(Side::B), now);
        network.advance(1_000);
    }
    let clock = client.clock().unwrap();
    assert!(clock.round_trip() <= 14_000, "{}", clock.round_trip());
    let now = network.now();
    let error = clock.server_time(now).abs_diff(now);
    assert!(error <= 2_000, "off by {error}");
}

#[test]
fn inputs_arrive_once_and_in_order_through_a_bad_network() {
    let bad = Impairments {
        delay: 40_000,
        jitter: 20_000,
        loss: Chance::percent(10),
        duplicate: Chance::percent(5),
        reorder: Chance::percent(5),
        reorder_hold: 30_000,
        ..Impairments::NONE
    };
    let mut network = Network::symmetric(9, bad);
    let mut server = Server::new(TICK, 4);
    let player = server.connect();
    let mut client = Client::new();
    client.join(&mut network.endpoint(Side::B), 0).unwrap();
    let encoder = Encoder::new(snapshot(0)).unwrap();
    let mut arrived = vec![];
    let mut sent = vec![];
    for tick in 0..600u64 {
        let now = network.now();
        for event in server
            .receive(player, &mut network.endpoint(Side::A), now)
            .unwrap()
        {
            match event {
                Event::Input(input) => arrived.push(input),
                Event::Joined => {}
                other => panic!("{other:?}"),
            }
        }
        if server.players().count() == 1 {
            server
                .send_snapshot(player, &mut network.endpoint(Side::A), &encoder)
                .unwrap();
        }
        client.receive(&mut network.endpoint(Side::B), now);
        if client.welcome().is_some() {
            if tick < 500 {
                // Two inputs some ticks, none in others.
                for n in 0..tick % 3 {
                    let input = Input {
                        tick: tick + 10,
                        bytes: vec![n as u8; (tick % 40) as usize],
                    };
                    client.input(input.tick, input.bytes.clone()).unwrap();
                    sent.push(input);
                }
            }
            client.send(&mut network.endpoint(Side::B), now).unwrap();
        }
        network.advance(u64::from(TICK));
    }
    assert!(sent.len() > 400);
    assert_eq!(arrived, sent);
    assert_eq!(client.pending(), 0, "the server acknowledged every input");
    let stats = network.stats(Side::B);
    assert!(
        stats.lost > 10 && stats.duplicated > 5 && stats.reordered > 5,
        "{stats:?}"
    );
}

#[test]
fn inputs_that_overtake_a_lost_datagram_wait_for_it() {
    let (mut network, mut server, player, mut client) = joined();
    let now = network.now();
    client.input(1, b"a".to_vec()).unwrap();
    client.input(2, b"b".to_vec()).unwrap();
    // The server gets the second datagram without the first: inputs 2 and 3 of nothing.
    let gap = Message::Inputs {
        first: 1,
        inputs: vec![Input {
            tick: 2,
            bytes: b"b".to_vec(),
        }],
    };
    network
        .endpoint(Side::B)
        .send(Channel::Datagram, gap.encode())
        .unwrap();
    network.advance(20_000);
    assert_eq!(
        server
            .receive(player, &mut network.endpoint(Side::A), now)
            .unwrap(),
        []
    );
    client.send(&mut network.endpoint(Side::B), now).unwrap();
    network.advance(20_000);
    let now = network.now();
    let events = server
        .receive(player, &mut network.endpoint(Side::A), now)
        .unwrap();
    assert_eq!(
        events,
        [
            Event::Input(Input {
                tick: 1,
                bytes: b"a".to_vec()
            }),
            Event::Input(Input {
                tick: 2,
                bytes: b"b".to_vec()
            }),
        ]
    );
}

#[test]
fn inputs_that_dont_fit_one_datagram_go_over_several() {
    let (mut network, mut server, player, mut client) = joined();
    for tick in 0..10 {
        client.input(tick, vec![tick as u8; MAX_INPUT]).unwrap();
    }
    let encoder = Encoder::new(snapshot(0)).unwrap();
    let mut arrived = vec![];
    for _ in 0..20 {
        let now = network.now();
        client.send(&mut network.endpoint(Side::B), now).unwrap();
        network.advance(20_000);
        let now = network.now();
        for event in server
            .receive(player, &mut network.endpoint(Side::A), now)
            .unwrap()
        {
            if let Event::Input(input) = event {
                arrived.push(input.tick);
            }
        }
        server
            .send_snapshot(player, &mut network.endpoint(Side::A), &encoder)
            .unwrap();
        network.advance(20_000);
        let now = network.now();
        client.receive(&mut network.endpoint(Side::B), now);
    }
    assert_eq!(arrived, (0..10).collect::<Vec<_>>());
    assert_eq!(client.pending(), 0);
    // Two inputs fit a datagram of 1200 bytes, so no message was needed.
    assert_eq!(
        network.stats(Side::B).sent,
        network.stats(Side::B).delivered
    );
}

#[test]
fn an_input_larger_than_a_datagram_goes_as_a_message() {
    let mut network = Network::symmetric(
        1,
        Impairments {
            mtu: 100,
            ..Impairments::NONE
        },
    );
    let mut server = Server::new(TICK, 4);
    let player = server.connect();
    let mut client = Client::new();
    client.join(&mut network.endpoint(Side::B), 0).unwrap();
    settle(&mut network, &mut server, player, &mut client);
    client.input(5, vec![1; 300]).unwrap();
    client.send(&mut network.endpoint(Side::B), 0).unwrap();
    let (events, _) = settle(&mut network, &mut server, player, &mut client);
    assert_eq!(
        events,
        [Event::Input(Input {
            tick: 5,
            bytes: vec![1; 300]
        })]
    );
}

/// Passes everything on, and keeps which messages went with `send_latest`.
struct Latest<T> {
    inner: T,
    latest: Vec<Message>,
}

impl<T: Transport> Transport for Latest<T> {
    fn max_datagram(&self) -> usize {
        self.inner.max_datagram()
    }
    fn send(&mut self, channel: Channel, bytes: Vec<u8>) -> Result<(), kepler_wire::SendError> {
        self.inner.send(channel, bytes)
    }
    fn send_latest(&mut self, bytes: Vec<u8>) -> Result<(), kepler_wire::SendError> {
        self.latest.push(Message::decode(&bytes).unwrap());
        self.inner.send_latest(bytes)
    }
    fn receive(&mut self) -> Option<kepler_wire::Received> {
        self.inner.receive()
    }
}

/// Only a snapshot may be replaced by a newer one. Inputs and reliable messages too large for a
/// datagram must all arrive.
#[test]
fn only_a_snapshot_too_large_for_a_datagram_goes_as_latest() {
    let mut network = Network::symmetric(
        1,
        Impairments {
            mtu: 16,
            ..Impairments::NONE
        },
    );
    let mut server = Server::new(TICK, 4);
    let player = server.connect();
    let mut client = Client::new();
    client.join(&mut network.endpoint(Side::B), 0).unwrap();
    settle(&mut network, &mut server, player, &mut client);

    let mut encoder = Encoder::new(snapshot(0)).unwrap();
    encoder.push(snapshot(1)).unwrap();
    let mut a = Latest {
        inner: network.endpoint(Side::A),
        latest: vec![],
    };
    server.send_snapshot(player, &mut a, &encoder).unwrap();
    server.send_reliable(player, &mut a, vec![2; 300]).unwrap();
    assert!(
        matches!(a.latest[..], [Message::Snapshot { .. }]),
        "{:?}",
        a.latest
    );

    let mut b = Latest {
        inner: network.endpoint(Side::B),
        latest: vec![],
    };
    client.input(5, vec![1; 300]).unwrap();
    client.send(&mut b, 0).unwrap();
    client.send_reliable(&mut b, vec![3; 300]).unwrap();
    assert_eq!(b.latest, []);

    let (events, client_events) = settle(&mut network, &mut server, player, &mut client);
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(client_events.len(), 2);
    assert!(
        client_events
            .iter()
            .any(|e| matches!(e, ClientEvent::Snapshot(_)))
    );
}

#[test]
fn snapshots_become_deltas_once_acknowledged() {
    let (mut network, mut server, player, mut client) = joined();
    let mut encoder = Encoder::new(snapshot(0)).unwrap();
    let mut world = kepler_ecs::World::new();
    // How many ticks older each delta's baseline is, 0 for none.
    let mut ages = vec![];
    for tick in 1..=6u64 {
        encoder.push(snapshot(tick)).unwrap();
        server
            .send_snapshot(player, &mut network.endpoint(Side::A), &encoder)
            .unwrap();
        ages.push(encoder.encode(server.acked(player))[16]);
        let (_, events) = settle(&mut network, &mut server, player, &mut client);
        let [ClientEvent::Snapshot(rebuilt)] = &events[..] else {
            panic!("one snapshot")
        };
        world.load(rebuilt.snapshot()).unwrap();
        assert_eq!(world.tick(), tick);
        let ClientEvent::Snapshot(rebuilt) = events.into_iter().next().unwrap() else {
            unreachable!()
        };
        assert_eq!(
            client
                .keep(&mut network.endpoint(Side::B), rebuilt)
                .unwrap(),
            tick
        );
        settle(&mut network, &mut server, player, &mut client);
        assert_eq!(server.acked(player), Some(tick));
        assert_eq!(client.newest(), Some(tick));
    }
    assert_eq!(ages, [0, 1, 1, 1, 1, 1]);
}

#[test]
fn a_late_or_doubled_snapshot_is_dropped() {
    let (mut network, mut server, player, mut client) = joined();
    let mut encoder = Encoder::new(snapshot(0)).unwrap();
    server
        .send_snapshot(player, &mut network.endpoint(Side::A), &encoder)
        .unwrap();
    encoder.push(snapshot(1)).unwrap();
    let newer = Message::Snapshot {
        inputs: 0,
        delta: encoder.encode(None),
    }
    .encode();
    network
        .endpoint(Side::A)
        .send(Channel::Datagram, newer.clone())
        .unwrap();
    let (_, events) = settle(&mut network, &mut server, player, &mut client);
    assert_eq!(events.len(), 2, "both are newer than nothing kept");
    let rebuilt = events.into_iter().find_map(|e| match e {
        ClientEvent::Snapshot(r) if r.tick() == 1 => Some(r),
        _ => None,
    });
    client
        .keep(&mut network.endpoint(Side::B), rebuilt.unwrap())
        .unwrap();
    server
        .send_snapshot(
            player,
            &mut network.endpoint(Side::A),
            &Encoder::new(snapshot(0)).unwrap(),
        )
        .unwrap();
    network
        .endpoint(Side::A)
        .send(Channel::Datagram, newer)
        .unwrap();
    let (_, events) = settle(&mut network, &mut server, player, &mut client);
    assert!(events.is_empty());
}

#[test]
fn reliable_messages_go_both_ways() {
    let (mut network, mut server, player, mut client) = joined();
    client
        .send_reliable(&mut network.endpoint(Side::B), b"hi".to_vec())
        .unwrap();
    server
        .send_reliable(
            player,
            &mut network.endpoint(Side::A),
            b"welcome to the game".to_vec(),
        )
        .unwrap();
    let (events, client_events) = settle(&mut network, &mut server, player, &mut client);
    assert_eq!(events, [Event::Reliable(b"hi".to_vec())]);
    assert!(
        matches!(&client_events[..], [ClientEvent::Reliable(b)] if b == b"welcome to the game")
    );
}

#[test]
fn another_version_is_refused() {
    let mut network = Network::symmetric(1, Impairments::NONE);
    let mut server = Server::new(TICK, 4);
    let player = server.connect();
    let hello = Message::Hello {
        version: VERSION + 1,
        sent: 0,
    };
    network
        .endpoint(Side::B)
        .send(Channel::Ordered, hello.encode())
        .unwrap();
    let events = server
        .receive(player, &mut network.endpoint(Side::A), 0)
        .unwrap();
    let refusal = Refusal::Version { server: VERSION };
    assert_eq!(events, [Event::Refused(refusal)]);
    let answer = network.endpoint(Side::B).receive().unwrap();
    assert_eq!(
        Message::decode(&answer.bytes),
        Ok(Message::Refused(refusal))
    );
    // Nothing more from it counts.
    network
        .endpoint(Side::B)
        .send(Channel::Ordered, b"\x01".to_vec())
        .unwrap();
    assert_eq!(
        server
            .receive(player, &mut network.endpoint(Side::A), 0)
            .unwrap(),
        []
    );
    assert_eq!(server.players().count(), 0);
    let encoder = Encoder::new(snapshot(0)).unwrap();
    assert_eq!(
        server.send_snapshot(player, &mut network.endpoint(Side::A), &encoder),
        Err(Error::NotJoined)
    );
}

#[test]
fn a_full_server_refuses_the_next_client() {
    let mut server = Server::new(TICK, 2);
    let mut players = vec![];
    for n in 0..3 {
        let mut network = Network::symmetric(n, Impairments::NONE);
        let player = server.connect();
        let mut client = Client::new();
        client.join(&mut network.endpoint(Side::B), 0).unwrap();
        settle(&mut network, &mut server, player, &mut client);
        players.push((player, client));
    }
    assert!(players[..2].iter().all(|(_, c)| c.welcome().is_some()));
    let client = &mut players[2].1;
    assert_eq!(client.refusal(), Some(Refusal::Full));
    assert_eq!(
        client.send(
            &mut Network::symmetric(0, Impairments::NONE).endpoint(Side::B),
            0
        ),
        Err(Error::NotJoined)
    );
    assert_eq!(server.players().count(), 2);
    // One leaves: the next one fits.
    server.disconnect(players[0].0);
    assert_eq!(server.players().count(), 1);
    let mut network = Network::symmetric(5, Impairments::NONE);
    let player = server.connect();
    let mut client = Client::new();
    client.join(&mut network.endpoint(Side::B), 0).unwrap();
    let (events, _) = settle(&mut network, &mut server, player, &mut client);
    assert_eq!(events, [Event::Joined]);
    assert_eq!(player, Player(3));
}

#[test]
fn the_server_drops_what_it_doesnt_expect() {
    let mut network = Network::symmetric(1, Impairments::NONE);
    let mut server = Server::new(TICK, 4);
    let player = server.connect();
    let mut send = |bytes: Vec<u8>| {
        network
            .endpoint(Side::B)
            .send(Channel::Datagram, bytes)
            .unwrap()
    };
    send(Message::Ack { tick: 3 }.encode());
    send(b"junk".to_vec());
    send(
        Message::Hello {
            version: VERSION,
            sent: 0,
        }
        .encode(),
    );
    send(
        Message::Hello {
            version: VERSION,
            sent: 0,
        }
        .encode(),
    );
    send(Message::Pong { sent: 0, time: 0 }.encode());
    send(Message::Ack { tick: 7 }.encode());
    send(Message::Ack { tick: 5 }.encode());
    let events = server
        .receive(player, &mut network.endpoint(Side::A), 0)
        .unwrap();
    assert_eq!(
        events,
        [
            Event::Dropped(Error::Unexpected("a message before a hello")),
            Event::Dropped(Error::Damaged("an unknown kind")),
            Event::Joined,
            Event::Dropped(Error::Unexpected("a second hello")),
            Event::Dropped(Error::Unexpected("a message that only a server sends")),
        ]
    );
    assert_eq!(server.acked(player), Some(7));
    let nobody = Player(9);
    assert_eq!(
        server.receive(nobody, &mut network.endpoint(Side::A), 0),
        Err(Error::NoPlayer(nobody))
    );
    assert_eq!(server.acked(nobody), None);
    let encoder = Encoder::new(snapshot(0)).unwrap();
    assert_eq!(
        server.send_snapshot(nobody, &mut network.endpoint(Side::A), &encoder),
        Err(Error::NoPlayer(nobody))
    );
    assert_eq!(
        server.send_reliable(nobody, &mut network.endpoint(Side::A), vec![]),
        Err(Error::NoPlayer(nobody))
    );
}

#[test]
fn the_client_drops_what_it_doesnt_expect() {
    let mut network = Network::symmetric(1, Impairments::NONE);
    let mut client = Client::new();
    let mut send = |bytes: Vec<u8>| {
        network
            .endpoint(Side::A)
            .send(Channel::Datagram, bytes)
            .unwrap()
    };
    send(Message::Pong { sent: 0, time: 0 }.encode());
    send(vec![]);
    let events = client.receive(&mut network.endpoint(Side::B), 0);
    assert!(matches!(
        &events[..],
        [
            ClientEvent::Dropped(Error::Unexpected(_)),
            ClientEvent::Dropped(Error::Damaged("empty"))
        ]
    ));
    assert_eq!(
        client.send_reliable(&mut network.endpoint(Side::B), vec![]),
        Err(Error::NotJoined)
    );

    let (mut network, mut server, player, mut client) = joined();
    // A delta against a snapshot the client never kept.
    let mut encoder = Encoder::new(snapshot(0)).unwrap();
    encoder.push(snapshot(1)).unwrap();
    let delta = encoder.encode(Some(0));
    network
        .endpoint(Side::A)
        .send(
            Channel::Datagram,
            Message::Snapshot { inputs: 0, delta }.encode(),
        )
        .unwrap();
    network
        .endpoint(Side::A)
        .send(
            Channel::Datagram,
            Message::Hello {
                version: 1,
                sent: 0,
            }
            .encode(),
        )
        .unwrap();
    let (_, events) = settle(&mut network, &mut server, player, &mut client);
    assert!(matches!(
        &events[..],
        [
            ClientEvent::Dropped(Error::Delta(kepler_delta::Error::NoBaseline { tick: 0 })),
            ClientEvent::Dropped(Error::Unexpected(_)),
        ]
    ));
}

#[test]
fn the_client_keeps_a_bounded_number_of_inputs() {
    let mut client = Client::new();
    assert_eq!(
        client.input(0, vec![0; MAX_INPUT + 1]),
        Err(Error::InputTooLong { len: MAX_INPUT + 1 })
    );
    let mut n = 0;
    let error = loop {
        match client.input(n, vec![]) {
            Ok(()) => n += 1,
            Err(e) => break e,
        }
    };
    assert_eq!(error, Error::TooManyInputs { most: 256 });
    assert_eq!(client.pending(), 256);
}

#[test]
fn a_transport_that_refuses_is_an_error() {
    struct Refuses;
    impl Transport for Refuses {
        fn max_datagram(&self) -> usize {
            0
        }
        fn send(&mut self, _: Channel, bytes: Vec<u8>) -> Result<(), kepler_wire::SendError> {
            Err(kepler_wire::SendError::TooLarge {
                len: bytes.len(),
                max: 0,
            })
        }
        fn receive(&mut self) -> Option<kepler_wire::Received> {
            None
        }
    }
    let mut client = Client::default();
    assert!(matches!(client.join(&mut Refuses, 0), Err(Error::Send(_))));
}

/// The welcome may come before the server ran a tick, and the time of a client may be anything.
#[test]
fn times_are_the_callers() {
    let (network, _, _, client) = joined();
    let clock = client.clock().unwrap();
    let now: Time = network.now();
    assert_eq!(clock.server_tick(now), 2);
}

/// A transport that hands over what a test put in, in that order, and refuses to send while told
/// to.
#[derive(Default)]
struct Scripted {
    incoming: std::collections::VecDeque<kepler_wire::Received>,
    refuse: bool,
    sent: Vec<Message>,
}

impl Scripted {
    fn put(&mut self, channel: Channel, message: &Message) {
        self.incoming.push_back(kepler_wire::Received {
            channel,
            bytes: message.encode(),
        });
    }
}

impl Transport for Scripted {
    fn max_datagram(&self) -> usize {
        1200
    }
    fn send(&mut self, _: Channel, bytes: Vec<u8>) -> Result<(), kepler_wire::SendError> {
        if self.refuse {
            return Err(kepler_wire::SendError::TooLarge {
                len: bytes.len(),
                max: 0,
            });
        }
        self.sent.push(Message::decode(&bytes).unwrap());
        Ok(())
    }
    fn receive(&mut self) -> Option<kepler_wire::Received> {
        self.incoming.pop_front()
    }
}

fn welcome_to(sent: Time) -> Message {
    Message::Welcome(kepler_wire::Welcome {
        player: Player(0),
        tick_micros: TICK,
        tick: 0,
        tick_time: 0,
        sent,
        time: 0,
    })
}

fn hello() -> Message {
    Message::Hello {
        version: VERSION,
        sent: 0,
    }
}

/// Each reliable message has a stream of its own, so one sent just after the welcome may arrive
/// first.
#[test]
fn a_reliable_message_that_overtakes_the_welcome_follows_it() {
    let mut link = Scripted::default();
    let mut client = Client::new();
    client.join(&mut link, 0).unwrap();
    link.put(Channel::Message, &Message::Reliable(b"first".to_vec()));
    link.put(Channel::Message, &Message::Reliable(b"second".to_vec()));
    assert!(client.receive(&mut link, 10).is_empty());
    link.put(Channel::Ordered, &welcome_to(0));
    let events = client.receive(&mut link, 20);
    assert!(matches!(
        &events[..],
        [
            ClientEvent::Welcome(_),
            ClientEvent::Reliable(a),
            ClientEvent::Reliable(b),
        ] if a == b"first" && b == b"second"
    ));
}

/// A snapshot is a datagram and the welcome goes on the ordered stream, so the first snapshot may
/// arrive first. It is dropped without a word, and the next one counts.
#[test]
fn a_snapshot_that_overtakes_the_welcome_is_dropped_quietly() {
    let mut link = Scripted::default();
    let mut client = Client::new();
    client.join(&mut link, 0).unwrap();
    let mut encoder = Encoder::new(snapshot(0)).unwrap();
    let early = Message::Snapshot {
        inputs: 0,
        delta: encoder.encode(None),
    };
    link.put(Channel::Datagram, &early);
    assert!(client.receive(&mut link, 10).is_empty());
    encoder.push(snapshot(1)).unwrap();
    link.put(Channel::Ordered, &welcome_to(0));
    let next = Message::Snapshot {
        inputs: 0,
        delta: encoder.encode(None),
    };
    link.put(Channel::Datagram, &next);
    let events = client.receive(&mut link, 20);
    assert!(matches!(
        &events[..],
        [ClientEvent::Welcome(_), ClientEvent::Snapshot(rebuilt)] if rebuilt.tick() == 1
    ));
}

#[test]
fn the_client_holds_a_bounded_number_of_early_messages() {
    let mut link = Scripted::default();
    let mut client = Client::new();
    client.join(&mut link, 0).unwrap();
    for _ in 0..65 {
        link.put(Channel::Message, &Message::Reliable(vec![]));
    }
    let events = client.receive(&mut link, 0);
    assert!(matches!(
        &events[..],
        [ClientEvent::Dropped(Error::Unexpected(_))]
    ));
    // A refusal forgets them.
    link.put(Channel::Ordered, &Message::Refused(Refusal::Full));
    let events = client.receive(&mut link, 0);
    assert!(matches!(&events[..], [ClientEvent::Refused(Refusal::Full)]));
}

/// A welcome to a hello sent after now gives the clock no sample. Joining with it would leave a
/// clock that panics when asked.
#[test]
fn a_welcome_from_the_future_is_dropped() {
    let mut link = Scripted::default();
    let mut client = Client::new();
    client.join(&mut link, 100).unwrap();
    link.put(Channel::Ordered, &welcome_to(500));
    let events = client.receive(&mut link, 200);
    assert!(matches!(
        &events[..],
        [ClientEvent::Dropped(Error::Unexpected(_))]
    ));
    assert!(client.clock().is_none() && client.welcome().is_none());
    link.put(Channel::Ordered, &welcome_to(100));
    client.receive(&mut link, 200);
    assert_eq!(client.clock().unwrap().round_trip(), 100);
}

/// The inputs read before a pong that can't go reach the game, or they would be acknowledged
/// without ever being played.
#[test]
fn a_pong_that_cant_go_loses_no_input() {
    let mut link = Scripted::default();
    let mut server = Server::new(TICK, 4);
    let player = server.connect();
    link.put(Channel::Ordered, &hello());
    assert_eq!(
        server.receive(player, &mut link, 0).unwrap(),
        [Event::Joined]
    );
    let input = Input {
        tick: 1,
        bytes: vec![7],
    };
    link.put(
        Channel::Datagram,
        &Message::Inputs {
            first: 0,
            inputs: vec![input.clone()],
        },
    );
    link.put(Channel::Datagram, &Message::Ping { sent: 0 });
    link.refuse = true;
    let events = server.receive(player, &mut link, 0).unwrap();
    assert!(matches!(
        &events[..],
        [Event::Input(i), Event::Dropped(Error::Send(_))] if *i == input
    ));
}

/// A welcome that can't go takes no slot, and the client's next hello joins.
#[test]
fn a_welcome_that_cant_go_leaves_the_player_unjoined() {
    let mut link = Scripted::default();
    let mut server = Server::new(TICK, 1);
    let player = server.connect();
    link.put(Channel::Ordered, &hello());
    link.refuse = true;
    let events = server.receive(player, &mut link, 0).unwrap();
    assert!(matches!(&events[..], [Event::Dropped(Error::Send(_))]));
    assert_eq!(server.players().count(), 0);
    link.refuse = false;
    link.put(Channel::Ordered, &hello());
    assert_eq!(
        server.receive(player, &mut link, 0).unwrap(),
        [Event::Joined]
    );
    assert!(matches!(link.sent[..], [Message::Welcome(_)]));
}
