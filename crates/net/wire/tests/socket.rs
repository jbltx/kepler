//! The wire over real sockets on this machine: WebTransport through wtransport, between one server
//! and two native clients.
//!
//! Nothing here sleeps: each test waits for what it needs to arrive, up to a deadline that only a
//! broken connection reaches.

#![cfg(not(target_arch = "wasm32"))]

use kepler_delta::Encoder;
use kepler_replay::Game;
use kepler_testgame::{Input as Action, SEED, Script, Step, Toy, round as steps, run};
use kepler_wire::socket::{Connection, Listener, connect};
use kepler_wire::{
    Channel, Client, ClientEvent, Event, Message, Player, SendError, Server, Time, Transport,
};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 60 ticks a second.
const TICK: u32 = 16_667;
/// Only a broken connection takes this long.
const DEADLINE: Duration = Duration::from_secs(60);
/// How long one look for something to arrive takes at most.
const LOOK: Duration = Duration::from_millis(20);

fn listen() -> (Listener, String) {
    let address: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let listener = Listener::bind(address).expect("a port on this machine");
    let port = listener.local_addr().unwrap().port();
    (listener, format!("https://127.0.0.1:{port}"))
}

/// A connection from a native client, and the server's end of it.
fn pair(listener: &mut Listener, url: &str) -> (Connection, Connection) {
    let client = connect(url, listener.certificate_hash()).expect("the server");
    let server = listener.wait_accept(DEADLINE).expect("the client");
    (client, server)
}

/// Runs `step` until it says it's done.
fn until(what: &str, mut step: impl FnMut() -> bool) {
    let start = Instant::now();
    while !step() {
        assert!(start.elapsed() < DEADLINE, "still waiting for {what}");
    }
}

/// Microseconds since the test started, the time both sides pass.
fn clock() -> impl Fn() -> Time {
    let start = Instant::now();
    move || u64::try_from(start.elapsed().as_micros()).unwrap()
}

struct Seat {
    link: Connection,
    server_link: Connection,
    player: Player,
    client: Client,
    toy: Toy,
    loaded: usize,
    mismatches: usize,
}

impl Seat {
    /// Reads what arrived for the client: loads each snapshot, checks its hash, and keeps it.
    fn frame(&mut self, now: Time, hashes: &BTreeMap<u64, u64>) -> Vec<Vec<u8>> {
        let mut reliable = vec![];
        for event in self.client.receive(&mut self.link, now) {
            match event {
                ClientEvent::Snapshot(rebuilt) => {
                    self.toy
                        .world_mut()
                        .load(rebuilt.snapshot())
                        .expect("the server's bytes");
                    let hash = self.toy.world().hash().unwrap();
                    if hashes.get(&rebuilt.tick()) != Some(&hash) {
                        self.mismatches += 1;
                    }
                    self.loaded += 1;
                    self.client.keep(&mut self.link, rebuilt).unwrap();
                }
                ClientEvent::Reliable(bytes) => reliable.push(bytes),
                ClientEvent::Welcome(_) => {}
                ClientEvent::Refused(refusal) => panic!("refused: {refusal:?}"),
                ClientEvent::Dropped(e) => panic!("{e}"),
            }
        }
        reliable
    }
}

/// The round's inputs, by the number of ticks that ran before them.
fn script() -> BTreeMap<u64, Vec<Action>> {
    let mut script: BTreeMap<u64, Vec<Action>> = BTreeMap::new();
    let mut tick = 0;
    for step in steps(Script::Won) {
        match step {
            Step::Inputs(inputs) => script.entry(tick).or_default().extend(inputs),
            Step::Ticks(ticks) => tick += ticks,
            Step::Observe(_) => {}
        }
    }
    script
}

/// One client plays toy's won round and the other watches. The player sends all of the round's
/// inputs first, so that the server plays them at their ticks whatever the network does. Then
/// every snapshot that reaches a client must give the server's state hash.
#[test]
fn the_round_reaches_two_clients_over_real_sockets_with_the_servers_hashes() {
    let mut alone = vec![];
    run(Script::Won, |label, toy| {
        if label.is_none() {
            alone.push(toy.world().hash().unwrap());
        }
    });
    let mut script = script();
    script.retain(|_, actions| !actions.is_empty());
    let inputs = script.values().map(Vec::len).sum::<usize>();
    assert!(inputs > 3, "a round with inputs");

    let now = clock();
    let (mut listener, url) = listen();
    let mut server = Server::new(TICK, 8);
    let mut seats: Vec<Seat> = (0..2)
        .map(|_| {
            let (mut link, server_link) = pair(&mut listener, &url);
            let mut client = Client::new();
            client.join(&mut link, now()).unwrap();
            Seat {
                link,
                server_link,
                player: server.connect(),
                client,
                toy: Toy::new(SEED),
                loaded: 0,
                mismatches: 0,
            }
        })
        .collect();
    assert!(seats[0].link.remote_address().port() > 0);

    // Joining, on the ordered stream.
    let mut joined = 0;
    until("both hellos", || {
        for seat in &mut seats {
            seat.server_link.wait(LOOK);
            for event in server
                .receive(seat.player, &mut seat.server_link, now())
                .unwrap()
            {
                assert_eq!(event, Event::Joined);
                joined += 1;
            }
        }
        joined == 2
    });
    until("both welcomes", || {
        for seat in &mut seats {
            seat.link.wait(LOOK);
            seat.frame(now(), &BTreeMap::new());
        }
        seats.iter().all(|seat| seat.client.welcome().is_some())
    });

    // The player's inputs, as datagrams, each sent again until the server acknowledges it.
    for (tick, actions) in &script {
        for action in actions {
            let bytes = serde_json::to_vec(action).unwrap();
            seats[0].client.input(*tick, bytes).unwrap();
        }
    }
    let mut received: BTreeMap<u64, Vec<Action>> = BTreeMap::new();
    let mut count = 0;
    let player = &mut seats[0];
    until("the round's inputs", || {
        player.client.send(&mut player.link, now()).unwrap();
        player.server_link.wait(LOOK);
        for event in server
            .receive(player.player, &mut player.server_link, now())
            .unwrap()
        {
            let Event::Input(input) = event else {
                panic!("{event:?}");
            };
            let action = serde_json::from_slice(&input.bytes).unwrap();
            received.entry(input.tick).or_default().push(action);
            count += 1;
        }
        count == inputs
    });
    assert_eq!(received, script, "each input once, at its tick");

    // The round, a snapshot to each client after each tick.
    let mut toy = Toy::new(SEED);
    let mut encoder: Option<Encoder> = None;
    let mut hashes = BTreeMap::new();
    let mut played = vec![];
    for step in 0..alone.len() as u64 {
        for action in received.remove(&step).unwrap_or_default() {
            toy.input(&action).unwrap();
        }
        toy.tick().unwrap();
        played.push(toy.world().hash().unwrap());
        let snapshot = toy.world().save().unwrap();
        match &mut encoder {
            Some(encoder) => {
                encoder.push(snapshot).unwrap();
            }
            None => encoder = Some(Encoder::new(snapshot).unwrap()),
        }
        hashes.insert(toy.world().tick(), toy.world().hash().unwrap());
        server.ticked(step, now());
        let encoder = encoder.as_ref().unwrap();
        for seat in &mut seats {
            // The acknowledgements, so that deltas get small.
            let events = server.receive(seat.player, &mut seat.server_link, now());
            assert_eq!(events.unwrap(), []);
            server
                .send_snapshot(seat.player, &mut seat.server_link, encoder)
                .unwrap();
        }
        for seat in &mut seats {
            seat.link.wait(LOOK);
            seat.frame(now(), &hashes);
        }
    }
    assert_eq!(played, alone, "the server plays the round as it does alone");

    // The last snapshot reaches both, however many datagrams were lost.
    let last = toy.world().tick();
    let encoder = encoder.unwrap();
    until("the last snapshot", || {
        for seat in &mut seats {
            if seat.client.newest() == Some(last) {
                continue;
            }
            server
                .receive(seat.player, &mut seat.server_link, now())
                .unwrap();
            server
                .send_snapshot(seat.player, &mut seat.server_link, &encoder)
                .unwrap();
            seat.link.wait(LOOK);
            seat.frame(now(), &hashes);
        }
        seats.iter().all(|seat| seat.client.newest() == Some(last))
    });
    for seat in &seats {
        assert_eq!(seat.mismatches, 0);
        assert!(seat.loaded > alone.len() / 2, "{}", seat.loaded);
    }
    assert_eq!(
        seats[0].client.pending(),
        0,
        "the server acknowledged every input"
    );

    // Reliable messages, each on a stream of its own, both ways.
    let watcher = &mut seats[1];
    server
        .send_reliable(watcher.player, &mut watcher.server_link, b"gg".to_vec())
        .unwrap();
    watcher
        .client
        .send_reliable(&mut watcher.link, b"well played".to_vec())
        .unwrap();
    let mut to_client = vec![];
    let mut to_server = vec![];
    until("the reliable messages", || {
        watcher.link.wait(LOOK);
        to_client.extend(watcher.frame(now(), &hashes));
        watcher.server_link.wait(LOOK);
        let events = server.receive(watcher.player, &mut watcher.server_link, now());
        to_server.extend(events.unwrap());
        !to_client.is_empty() && !to_server.is_empty()
    });
    assert_eq!(to_client, [b"gg".to_vec()]);
    assert_eq!(to_server, [Event::Reliable(b"well played".to_vec())]);
}

#[test]
fn each_channel_carries_its_bytes() {
    let (mut listener, url) = listen();
    assert!(listener.accept().is_none(), "nobody connected yet");
    let (mut client, mut server) = pair(&mut listener, &url);
    assert!(client.max_datagram() >= 1_000, "{}", client.max_datagram());

    // The client speaks first on the ordered stream, which opens it for the server.
    let ordered: Vec<Vec<u8>> = (0..50u8).map(|i| vec![i; usize::from(i) * 100]).collect();
    for bytes in &ordered {
        client.send(Channel::Ordered, bytes.clone()).unwrap();
    }
    let big = vec![9; 60_000];
    client.send(Channel::Message, big.clone()).unwrap();
    let mut arrived = vec![];
    until("the client's messages", || {
        server.wait(LOOK);
        arrived.extend(std::iter::from_fn(|| server.receive()));
        arrived.len() == ordered.len() + 1
    });
    let (in_order, messages): (Vec<_>, Vec<_>) = arrived
        .into_iter()
        .partition(|received| received.channel == Channel::Ordered);
    let in_order: Vec<Vec<u8>> = in_order.into_iter().map(|r| r.bytes).collect();
    assert_eq!(in_order, ordered);
    assert_eq!(messages[0].channel, Channel::Message);
    assert_eq!(messages[0].bytes, big);

    server.send(Channel::Ordered, b"back".to_vec()).unwrap();
    until("the server's answer", || client.wait(LOOK));
    // What arrived waits for `receive`, also through another wait.
    assert!(client.wait(Duration::ZERO));
    let back = client.receive().unwrap();
    assert_eq!(
        (back.channel, back.bytes),
        (Channel::Ordered, b"back".to_vec())
    );

    // Datagrams may be lost, so the client sends until one arrives.
    until("a datagram", || {
        client.send(Channel::Datagram, b"ping".to_vec()).unwrap();
        server.wait(LOOK) && server.receive().is_some_and(|r| r.bytes == b"ping")
    });
}

/// What the other side would drop: a datagram larger than the path takes, a message from a client
/// over 64 KiB, from a server over 16 MiB.
#[test]
fn what_doesnt_fit_is_refused() {
    let (mut listener, url) = listen();
    let (mut client, mut server) = pair(&mut listener, &url);
    // Larger than any UDP datagram: the most the path takes grows as QUIC learns it, so one byte
    // over it may fit by the time it is sent.
    let len = 1 << 16;
    let refused = client.send(Channel::Datagram, vec![0; len]);
    assert!(
        matches!(refused, Err(SendError::TooLarge { len: l, max }) if l == len && max < len),
        "{refused:?}"
    );
    for (link, max) in [(&mut client, 1 << 16), (&mut server, 1 << 24)] {
        for channel in [Channel::Message, Channel::Ordered] {
            assert_eq!(link.send(channel, vec![0; max]), Ok(()));
            assert_eq!(
                link.send(channel, vec![0; max + 1]),
                Err(SendError::TooLarge { len: max + 1, max })
            );
        }
        assert_eq!(
            link.send_latest(vec![0; max + 1]),
            Err(SendError::TooLarge { len: max + 1, max })
        );
    }
    // The largest ones arrive, both ways.
    let mut sizes = vec![];
    until("the client's largest messages", || {
        server.wait(LOOK);
        sizes.extend(std::iter::from_fn(|| server.receive()).map(|r| r.bytes.len()));
        sizes.len() == 2
    });
    assert_eq!(sizes, [1 << 16, 1 << 16]);
    let mut sizes = vec![];
    until("the server's largest messages", || {
        client.wait(LOOK);
        sizes.extend(std::iter::from_fn(|| client.receive()).map(|r| r.bytes.len()));
        sizes.len() == 2
    });
    assert_eq!(sizes, [1 << 24, 1 << 24]);
}

#[test]
fn another_certificate_is_refused() {
    let (listener, url) = listen();
    let mut wrong = listener.certificate_hash();
    wrong[0] ^= 1;
    assert!(connect(&url, wrong).is_err());
}

#[test]
fn the_server_sees_a_client_leave() {
    let (mut listener, url) = listen();
    let (client, mut server) = pair(&mut listener, &url);
    assert!(!server.is_closed());
    drop(client);
    until("the close", || {
        server.wait(LOOK);
        server.is_closed()
    });
    // Each task that reads ended with the connection, or soon will: nothing more arrives.
    assert!(!server.wait(LOOK));
    assert_eq!(server.receive(), None);
    // As a lost datagram: the game learns it from `is_closed`.
    for channel in [Channel::Datagram, Channel::Message, Channel::Ordered] {
        assert_eq!(server.send(channel, b"late".to_vec()), Ok(()));
    }
}

/// The ordered stream sends nothing once the other side left, even while the game sends nothing.
#[test]
fn the_ordered_stream_is_sent_once_the_other_side_left() {
    let (mut listener, url) = listen();
    let (mut client, mut server) = pair(&mut listener, &url);
    client.send(Channel::Ordered, b"hello".to_vec()).unwrap();
    until("the client's hello", || {
        server.wait(LOOK);
        server.receive().is_some()
    });
    assert!(!server.ordered_sent(), "the stream is open");

    drop(client);
    until("the close", || {
        server.wait(LOOK);
        server.is_closed()
    });
    assert!(server.ordered_sent());
}

/// A server that drops a connection right after a large message on the ordered stream loses
/// it. Once the stream is finished and sent, the whole message is the client's, also when it reads
/// only after the close.
#[test]
fn a_finished_ordered_stream_arrives_before_the_close() {
    let (mut listener, url) = listen();
    let (mut client, mut server) = pair(&mut listener, &url);
    client.send(Channel::Ordered, b"hello".to_vec()).unwrap();
    until("the client's hello", || {
        server.wait(LOOK);
        server.receive().is_some()
    });
    assert!(!server.ordered_sent(), "the stream is open");

    let big = vec![7; 8 << 20];
    server.send(Channel::Ordered, big.clone()).unwrap();
    server.finish_ordered();
    until("the client's acknowledgement", || {
        server.wait(LOOK);
        server.ordered_sent()
    });
    // Too late: the stream ended.
    server.send(Channel::Ordered, b"late".to_vec()).unwrap();
    drop(server);

    until("the close", || client.is_closed());
    let arrived: Vec<_> = std::iter::from_fn(|| client.receive()).collect();
    assert_eq!(arrived.len(), 1);
    assert_eq!(arrived[0].channel, Channel::Ordered);
    assert!(arrived[0].bytes == big, "{} bytes", arrived[0].bytes.len());
}

/// Clients that come faster than the game takes them: the listener holds only so many, and
/// closes the others at once.
#[test]
fn a_listener_holds_no_more_connections_than_it_may() {
    let address: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let mut listener = Listener::bind_waiting(address, 1).expect("a port on this machine");
    let url = format!(
        "https://127.0.0.1:{}",
        listener.local_addr().unwrap().port()
    );
    let mut first = connect(&url, listener.certificate_hash()).expect("the server");
    for _ in 0..2 {
        // Closed as soon as it is in, which the handshake may already see.
        if let Ok(mut late) = connect(&url, listener.certificate_hash()) {
            until("the close", || {
                late.wait(LOOK);
                late.is_closed()
            });
        }
    }
    assert!(!first.is_closed());
    let mut server = listener.accept().expect("the first client");
    assert!(listener.accept().is_none());
    // The one it held works.
    first.send(Channel::Ordered, b"first".to_vec()).unwrap();
    let mut arrived = None;
    until("the message", || {
        server.wait(LOOK);
        arrived = server.receive();
        arrived.is_some()
    });
    assert_eq!(arrived.map(|r| r.bytes), Some(b"first".to_vec()));
}

#[test]
fn a_connection_outlives_its_listener() {
    let (mut listener, url) = listen();
    let (mut client, mut server) = pair(&mut listener, &url);
    drop(listener);
    client
        .send(Channel::Ordered, b"still here".to_vec())
        .unwrap();
    let mut arrived = None;
    until("the message", || {
        server.wait(LOOK);
        arrived = server.receive();
        arrived.is_some() || server.is_closed()
    });
    assert_eq!(arrived.map(|r| r.bytes), Some(b"still here".to_vec()));
    assert!(!client.is_closed());
}

/// A server holds at most 1 MiB for its game. A client that sends more waits, and nothing is lost.
#[test]
fn a_client_that_sends_more_than_the_server_reads_waits() {
    const MOST: usize = 1 << 20;
    const EACH: usize = 60_000;
    const COUNT: usize = 40;
    let (mut listener, url) = listen();
    let (mut client, mut server) = pair(&mut listener, &url);
    // Each message is a number and its fill, so that each can be found again.
    let message = |i: usize| {
        let mut bytes = vec![u8::try_from(i).unwrap(); EACH];
        bytes[..8].copy_from_slice(&(i as u64).to_le_bytes());
        bytes
    };
    // About 4.6 MiB, while the server's game takes nothing.
    for i in 0..COUNT {
        client.send(Channel::Message, message(i)).unwrap();
        client.send(Channel::Ordered, message(COUNT + i)).unwrap();
    }
    until("a full queue", || {
        assert!(server.queued() <= MOST, "{} bytes queued", server.queued());
        server.queued() >= MOST - 2 * EACH
    });
    // Datagrams that don't fit are dropped, as lost ones: about 240 KB, while less than 128 KiB
    // is free.
    for _ in 0..200 {
        client
            .send(Channel::Datagram, vec![0; client.max_datagram()])
            .unwrap();
    }
    assert!(server.queued() <= MOST, "{} bytes queued", server.queued());
    let mut ordered = vec![];
    let mut messages = vec![];
    until("every message", || {
        server.wait(LOOK);
        while let Some(received) = server.receive() {
            assert!(server.queued() <= MOST, "{} bytes queued", server.queued());
            if received.channel == Channel::Datagram {
                continue;
            }
            let i = u64::from_le_bytes(received.bytes[..8].try_into().unwrap());
            let i = usize::try_from(i).unwrap();
            assert_eq!(received.bytes, message(i));
            match received.channel {
                Channel::Ordered => ordered.push(i),
                _ => messages.push(i),
            }
        }
        ordered.len() + messages.len() == 2 * COUNT
    });
    assert_eq!(ordered, (COUNT..2 * COUNT).collect::<Vec<_>>());
    messages.sort_unstable();
    assert_eq!(messages, (0..COUNT).collect::<Vec<_>>());
    // The ordered stream keeps room for its next read. Datagrams may still come, and go.
    until("an empty queue", || {
        while server.receive().is_some() {}
        server.queued() <= 16 * 1024
    });
}

/// Each message takes room in the queue, also an empty one, so that empty messages can't grow it
/// without bound while the game takes nothing.
#[test]
fn empty_messages_fill_the_queue_too() {
    const MOST: usize = 1 << 20;
    const ENTRY: usize = 4;
    const COUNT: usize = 300_000;
    let (mut listener, url) = listen();
    const PIECE: usize = 16 * 1024;
    let (mut client, mut server) = pair(&mut listener, &url);
    // Once the ordered stream brought one, its reader keeps room for the next read, and no more.
    client.send(Channel::Ordered, vec![1]).unwrap();
    until("the first ordered message", || {
        server.wait(LOOK);
        server.receive().is_some()
    });
    until("the reader waiting", || server.queued() == PIECE);
    for _ in 0..8 {
        client.send(Channel::Message, vec![]).unwrap();
    }
    until("the empty messages", || {
        server.queued() == PIECE + 8 * ENTRY
    });
    client.send(Channel::Datagram, vec![]).unwrap();
    until("the empty datagram", || {
        server.queued() == PIECE + 9 * ENTRY
    });
    // More than the queue holds, 4 bytes each, while the server's game takes nothing.
    for _ in 0..COUNT {
        client.send(Channel::Ordered, vec![]).unwrap();
    }
    until("a full queue", || {
        assert!(server.queued() <= MOST, "{} bytes queued", server.queued());
        server.queued() >= MOST - 16 * 1024
    });
    let mut count = 0;
    until("every message", || {
        server.wait(LOOK);
        while let Some(received) = server.receive() {
            assert!(received.bytes.is_empty());
            assert!(server.queued() <= MOST, "{} bytes queued", server.queued());
            count += usize::from(received.channel == Channel::Ordered);
        }
        count == COUNT
    });
}

/// Readers that wait for room in a full queue end when the game leaves, on each kind of stream.
/// Each step waits for its event, and the game takes nothing, so that no room comes back: the
/// readers wait at the same place on every run. Once a reader waits, it holds all the room that
/// is free, so the whole queue counts as taken. Each kind waits on a connection of its own, as
/// only the first reader to wait shows in the count.
#[test]
fn readers_that_wait_for_room_end_with_the_connection() {
    const MOST: usize = 1 << 20;
    const PIECE: usize = 16 * 1024;
    const FRAME: usize = 4;
    let (mut listener, url) = listen();

    // A message's reader takes room for the largest message before it reads. The ordered reader
    // keeps room for its next read and waits for bytes, so only a message's reader can wait.
    let (mut client, mut server) = pair(&mut listener, &url);
    client.send(Channel::Ordered, vec![1]).unwrap();
    until("the first ordered message", || {
        server.wait(LOOK);
        server.receive().is_some()
    });
    until("the ordered reader waiting", || server.queued() == PIECE);
    for _ in 0..20 {
        client.send(Channel::Message, vec![2; 60_000]).unwrap();
    }
    until("a message's reader waiting", || server.queued() == MOST);

    // The ordered reader keeps what it read and room for its next read. Here it read all but
    // room for one byte, and waits for bytes: the count is exact.
    let (mut ordered_client, ordered_server) = pair(&mut listener, &url);
    const LARGEST: usize = 1 << 16;
    let mut left = MOST - PIECE - 1;
    while left > 0 {
        let frame = left.min(LARGEST + FRAME);
        ordered_client
            .send(Channel::Ordered, vec![4; frame - FRAME])
            .unwrap();
        left -= frame;
    }
    until("the ordered messages", || {
        ordered_server.queued() == MOST - 1
    });
    // It reads this one, and then waits for room: no other reader could.
    ordered_client.send(Channel::Ordered, vec![5]).unwrap();
    until("the ordered reader waiting", || {
        ordered_server.queued() == MOST
    });

    drop(server);
    drop(ordered_server);
    until("the close", || {
        client.wait(LOOK);
        client.is_closed()
    });
    until("the ordered connection's close", || {
        ordered_client.wait(LOOK);
        ordered_client.is_closed()
    });
}

/// What the other side doesn't read stays counted as unsent, past what QUIC's windows hold, so
/// that a relay can tell a slow receiver. It goes back to 0 once the other side reads.
#[test]
fn what_the_other_side_doesnt_read_is_counted_as_unsent() {
    const MOST: usize = 1 << 20;
    const EACH: usize = 64_000;
    const COUNT: usize = 128;
    let (mut listener, url) = listen();
    let (mut client, mut server) = pair(&mut listener, &url);
    assert_eq!(client.unsent(), 0);
    // About 8 MiB on the ordered stream, while the server's game takes nothing. Its queue and the
    // stream's window take less than 3 MiB of it.
    for i in 0..COUNT {
        client
            .send(Channel::Ordered, vec![u8::try_from(i).unwrap(); EACH])
            .unwrap();
    }
    until("a full queue", || server.queued() >= MOST - 2 * EACH);
    assert!(
        client.unsent() > 4 << 20,
        "{} bytes unsent",
        client.unsent()
    );
    let mut count = 0;
    until("every message", || {
        server.wait(LOOK);
        while let Some(received) = server.receive() {
            assert_eq!(received.bytes, vec![u8::try_from(count).unwrap(); EACH]);
            count += 1;
        }
        count == COUNT
    });
    until("nothing unsent", || client.unsent() == 0);
    // A message on a stream of its own is counted too, until it is written.
    client.send(Channel::Message, vec![7; EACH]).unwrap();
    until("the message", || {
        server.wait(LOOK);
        server.receive().is_some()
    });
    until("nothing unsent", || client.unsent() == 0);
}

/// Snapshots too large for a datagram, faster than the client reads: at most one goes at a time,
/// and the last arrives. Messages that must arrive all do. Streams arrive in any order, so this
/// doesn't check which older snapshots came: `socket`'s own tests check the replacement.
#[test]
fn a_snapshot_that_waits_is_replaced_by_a_newer_one() {
    const COUNT: u64 = 2_000;
    const EACH: usize = 100_000;
    let (mut listener, url) = listen();
    let (mut client, mut server) = pair(&mut listener, &url);
    // About 200 MB, more than the client's queue holds, while its game takes nothing.
    for i in 0..COUNT {
        let snapshot = Message::Snapshot {
            inputs: i,
            delta: vec![7; EACH],
        };
        server.send_latest(snapshot.encode()).unwrap();
        assert!(server.sending() <= 1, "{} sending", server.sending());
    }
    let reliable = |i: u8| Message::Reliable(vec![i; EACH]).encode();
    for i in 0..3 {
        server.send(Channel::Message, reliable(i)).unwrap();
    }
    assert!(server.sending() <= 4, "{} sending", server.sending());
    let mut snapshots = vec![];
    let mut reliables = vec![];
    until("the last snapshot and every reliable message", || {
        client.wait(LOOK);
        while let Some(received) = client.receive() {
            assert_eq!(received.channel, Channel::Message);
            match Message::decode(&received.bytes).unwrap() {
                Message::Snapshot { inputs, delta } => {
                    assert_eq!(delta.len(), EACH);
                    snapshots.push(inputs);
                }
                Message::Reliable(bytes) => reliables.push(bytes),
                other => panic!("{other:?}"),
            }
        }
        snapshots.contains(&(COUNT - 1)) && reliables.len() == 3
    });
    assert!(snapshots.iter().all(|&i| i < COUNT), "{snapshots:?}");
    reliables.sort();
    assert_eq!(reliables, (0..3).map(|i| vec![i; EACH]).collect::<Vec<_>>());
    until("nothing left to send", || server.sending() == 0);
}

/// Messages of `send` all arrive, also those whose bytes are a whole snapshot: only
/// `send_latest` replaces one that waits.
#[test]
fn messages_shaped_as_snapshots_all_arrive() {
    const COUNT: u8 = 20;
    let (mut listener, url) = listen();
    let (mut client, mut server) = pair(&mut listener, &url);
    let message = |i: u8| vec![6; 9 + usize::from(i)];
    for i in 0..COUNT {
        server.send(Channel::Message, message(i)).unwrap();
    }
    let mut received = vec![];
    until("every message", || {
        client.wait(LOOK);
        while let Some(message) = client.receive() {
            assert_eq!(message.channel, Channel::Message);
            received.push(message.bytes);
        }
        received.len() == usize::from(COUNT)
    });
    received.sort();
    assert_eq!(received, (0..COUNT).map(message).collect::<Vec<_>>());
}

/// A client that isn't ours, with streams that break: one too large, one reset. The server
/// drops their messages and reads the others. An ordered stream that ends is no harm.
#[test]
fn streams_that_break_are_dropped() {
    let (mut listener, url) = listen();
    let runtime = raw_runtime();
    let (_endpoint, raw) = runtime.block_on(raw_connect(&listener, &url));
    let mut server = None;
    until("the client", || {
        server = listener.accept();
        server.is_some()
    });
    let mut server = server.unwrap();
    let mut reset = runtime.block_on(async {
        let mut reset = raw.open_uni().await.unwrap().await.unwrap();
        reset.write_all(b"half").await.unwrap();
        reset
    });
    // The server reads it now: it took room for the largest message.
    until("the server reading", || server.queued() >= 1 << 16);
    runtime.block_on(async {
        reset.reset(0u32.into()).unwrap();
        let mut large = raw.open_uni().await.unwrap().await.unwrap();
        // The server stops it, so the write may fail.
        let _ = large.write_all(&vec![1; (1 << 16) + 1]).await;
        // Before the test ends, so that the stop runs on every run.
        let stopped = tokio::time::timeout(DEADLINE, large.stopped()).await;
        let stopped = stopped.expect("the server never stops what is too large");
        assert!(
            matches!(stopped, wtransport::error::StreamWriteError::Stopped(_)),
            "{stopped:?}"
        );
        let mut fine = raw.open_uni().await.unwrap().await.unwrap();
        fine.write_all(b"fine").await.unwrap();
        fine.finish().await.unwrap();
        let (mut send, _receive) = raw.open_bi().await.unwrap().await.unwrap();
        send.write_all(&[4, 0, 0, 0]).await.unwrap();
        send.write_all(b"last").await.unwrap();
        send.finish().await.unwrap();
    });
    let mut arrived = vec![];
    until("the whole messages", || {
        if server.wait(LOOK) {
            // What arrived waits until `receive` takes it.
            assert!(server.wait(LOOK));
        }
        arrived.extend(std::iter::from_fn(|| server.receive()));
        arrived.len() == 2
    });
    arrived.sort_by_key(|r| r.channel == Channel::Ordered);
    assert_eq!(
        arrived
            .iter()
            .map(|r| (r.channel, &r.bytes[..]))
            .collect::<Vec<_>>(),
        [
            (Channel::Message, &b"fine"[..]),
            (Channel::Ordered, &b"last"[..])
        ]
    );
    // The ended ordered stream gives back its room.
    until("an empty queue", || server.queued() == 0);
    assert!(!server.is_closed());
}

fn raw_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap()
}

/// A connection made with wtransport alone, which can send what a `Connection` refuses to.
async fn raw_connect(
    listener: &Listener,
    url: &str,
) -> (
    wtransport::Endpoint<wtransport::endpoint::endpoint_side::Client>,
    wtransport::Connection,
) {
    let hash = wtransport::tls::Sha256Digest::new(listener.certificate_hash());
    let config = wtransport::ClientConfig::builder()
        .with_bind_default()
        .with_server_certificate_hashes([hash])
        .build();
    let endpoint = wtransport::Endpoint::client(config).unwrap();
    let raw = endpoint.connect(url).await.unwrap();
    (endpoint, raw)
}

/// A client that isn't ours writes a length over 64 KiB on the ordered stream. Nothing after it can
/// be read, so the server closes the connection, which its game sees.
#[test]
fn a_broken_ordered_stream_closes_the_connection() {
    let (mut listener, url) = listen();
    let runtime = raw_runtime();
    let (_endpoint, _raw, _stream) = runtime.block_on(async {
        let (endpoint, raw) = raw_connect(&listener, &url).await;
        let (mut send, receive) = raw.open_bi().await.unwrap().await.unwrap();
        send.write_all(&(1u32 << 17).to_le_bytes()).await.unwrap();
        (endpoint, raw, (send, receive))
    });
    let mut server = listener.wait_accept(DEADLINE).expect("the client");
    until("the close", || {
        server.wait(LOOK);
        server.is_closed()
    });
    assert_eq!(server.receive(), None);
}

/// wtransport 0.7 sometimes loses a frame of the handshake, and the server closes the connection
/// with `H3_FRAME_UNEXPECTED` (#736). This server does so to the first handshake: `connect` tries
/// again, and the second one passes.
#[test]
fn a_handshake_closed_on_a_lost_frame_is_tried_again() {
    use wtransport::endpoint::IncomingSessionFuture;
    use wtransport::quinn;
    const H3_FRAME_UNEXPECTED: u32 = 0x105;
    let runtime = raw_runtime();
    let identity = wtransport::Identity::self_signed(["localhost"]).unwrap();
    let hash = *identity.certificate_chain().as_slice()[0].hash().as_ref();
    let address: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let config = wtransport::ServerConfig::builder()
        .with_bind_address(address)
        .with_identity(identity)
        .build();
    let endpoint = {
        let _inside = runtime.enter();
        quinn::Endpoint::server(config.quic_config().clone(), address).unwrap()
    };
    let port = endpoint.local_addr().unwrap().port();
    let server = runtime.spawn(async move {
        let first = endpoint.accept().await.unwrap().await.unwrap();
        first.close(H3_FRAME_UNEXPECTED.into(), b"");
        let second = endpoint.accept().await.unwrap();
        let request = IncomingSessionFuture::with_quic_incoming(second)
            .await
            .unwrap();
        let connection = request.accept().await.unwrap();
        (endpoint, connection)
    });
    let client = connect(&format!("https://127.0.0.1:{port}"), hash).expect("a second handshake");
    let (_endpoint, _connection) = runtime.block_on(server).unwrap();
    assert!(!client.is_closed());
}

/// A server that closes each handshake with an HTTP/3 error that no lost frame causes, such as
/// `H3_NO_ERROR`, `H3_EXCESSIVE_LOAD` or `H3_VERSION_FALLBACK` (#739). `connect` fails after one
/// handshake and doesn't try again.
#[test]
fn a_handshake_closed_for_another_reason_is_not_tried_again() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use wtransport::quinn;
    const H3_NO_ERROR: u32 = 0x100;
    const H3_EXCESSIVE_LOAD: u32 = 0x107;
    const H3_VERSION_FALLBACK: u32 = 0x110;
    for code in [H3_NO_ERROR, H3_EXCESSIVE_LOAD, H3_VERSION_FALLBACK] {
        let runtime = raw_runtime();
        let identity = wtransport::Identity::self_signed(["localhost"]).unwrap();
        let hash = *identity.certificate_chain().as_slice()[0].hash().as_ref();
        let address: SocketAddr = "127.0.0.1:0".parse().unwrap();
        let config = wtransport::ServerConfig::builder()
            .with_bind_address(address)
            .with_identity(identity)
            .build();
        let endpoint = {
            let _inside = runtime.enter();
            quinn::Endpoint::server(config.quic_config().clone(), address).unwrap()
        };
        let port = endpoint.local_addr().unwrap().port();
        let handshakes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&handshakes);
        let _server = runtime.spawn(async move {
            while let Some(incoming) = endpoint.accept().await {
                let Ok(connection) = incoming.await else {
                    continue;
                };
                // Counted before the close, so that `connect` returns only after the count.
                counted.fetch_add(1, Ordering::SeqCst);
                connection.close(code.into(), b"");
            }
        });
        let error = connect(&format!("https://127.0.0.1:{port}"), hash)
            .err()
            .expect("a refused handshake");
        assert_ne!(error.kind(), std::io::ErrorKind::TimedOut, "code {code:#x}");
        assert_eq!(handshakes.load(Ordering::SeqCst), 1, "code {code:#x}");
    }
}

/// A client that finishes QUIC's handshake but never asks for a WebTransport session, and shows
/// it is still there twice a second, so that it never goes idle.
async fn stalled(port: u16, hash: [u8; 32]) -> Result<wtransport::quinn::Connection, String> {
    use wtransport::quinn;
    let config = wtransport::ClientConfig::builder()
        .with_bind_default()
        .with_server_certificate_hashes([wtransport::tls::Sha256Digest::new(hash)])
        .keep_alive_interval(Some(Duration::from_millis(500)))
        .build();
    let mut endpoint = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
    endpoint.set_default_client_config(config.quic_config().clone());
    let address: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let connecting = endpoint.connect(address, "localhost").unwrap();
    connecting.await.map_err(|e| e.to_string())
}

/// A handshake that never ends is closed once its time is up, so it holds nothing for long.
#[test]
fn a_handshake_that_never_ends_is_closed() {
    let address: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let listener = Listener::bind_limited(address, 1, 4, Duration::from_millis(300))
        .expect("a port on this machine");
    let port = listener.local_addr().unwrap().port();
    let runtime = raw_runtime();
    runtime.block_on(async {
        let quic = stalled(port, listener.certificate_hash())
            .await
            .expect("QUIC's handshake");
        tokio::time::timeout(DEADLINE, quic.closed())
            .await
            .expect("the listener closes it");
    });
}

/// Handshakes past the limit are refused at once. Once one that held its place ends, a client
/// gets in again.
#[test]
fn handshakes_past_the_limit_are_refused() {
    let address: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let mut listener =
        Listener::bind_limited(address, 1, 1, DEADLINE).expect("a port on this machine");
    let port = listener.local_addr().unwrap().port();
    let hash = listener.certificate_hash();
    let url = format!("https://127.0.0.1:{port}");
    let runtime = raw_runtime();
    let first = runtime
        .block_on(stalled(port, hash))
        .expect("QUIC's handshake");
    let refused = runtime.block_on(stalled(port, hash)).err();
    assert!(
        refused.as_deref().is_some_and(|e| e.contains("refused")),
        "{refused:?}"
    );
    assert!(connect(&url, hash).is_err());
    first.close(0u32.into(), b"");
    // The listener frees the place once it reads the close.
    let mut client = None;
    until("a place", || {
        client = connect(&url, hash).ok();
        client.is_some()
    });
    assert!(listener.wait_accept(DEADLINE).is_some());
}
