//! The relay over connections in memory: rooms, forwarding, refusals and limits.

use kepler_relay::{
    ALL, Channel, HEADER, Limits, MOST_MESSAGE, Peer, PeerId, Received, Refusal, Relay, SendError,
    Stats, Status, Transport,
};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

type Queue = Rc<RefCell<VecDeque<Received>>>;

/// One end of a lossless connection in memory.
struct Memory {
    out: Queue,
    inbox: Queue,
    max_datagram: usize,
}

impl Transport for Memory {
    fn max_datagram(&self) -> usize {
        self.max_datagram
    }

    fn send(&mut self, channel: Channel, bytes: Vec<u8>) -> Result<(), SendError> {
        if channel == Channel::Datagram && bytes.len() > self.max_datagram {
            return Err(SendError::TooLarge {
                len: bytes.len(),
                max: self.max_datagram,
            });
        }
        self.out.borrow_mut().push_back(Received { channel, bytes });
        Ok(())
    }

    fn receive(&mut self) -> Option<Received> {
        self.inbox.borrow_mut().pop_front()
    }
}

fn pair(max_datagram: usize) -> (Memory, Memory) {
    let (a, b) = (Queue::default(), Queue::default());
    (
        Memory {
            out: a.clone(),
            inbox: b.clone(),
            max_datagram,
        },
        Memory {
            out: b,
            inbox: a,
            max_datagram,
        },
    )
}

/// A peer that joined `room` as `me`, through `relay`.
fn peer(relay: &mut Relay<Memory>, room: u64, me: PeerId) -> Peer<Memory> {
    let (mine, relays) = pair(1200);
    relay.add(relays, 0).unwrap();
    let mut peer = Peer::join(mine, room, me, unsent).unwrap();
    relay.pump(0);
    assert_eq!(peer.receive_from(), None);
    peer
}

fn all(peer: &mut Peer<Memory>) -> Vec<(PeerId, Received)> {
    std::iter::from_fn(|| peer.receive_from()).collect()
}

fn got(from: PeerId, channel: Channel, bytes: &[u8]) -> (PeerId, Received) {
    got_owned(from, channel, bytes.to_vec())
}

fn got_owned(from: PeerId, channel: Channel, bytes: Vec<u8>) -> (PeerId, Received) {
    (from, Received { channel, bytes })
}

#[test]
fn two_peers_exchange_datagrams_and_messages() {
    let mut relay = Relay::new(Limits::DEFAULT);
    let mut a = peer(&mut relay, 7, 1);
    let mut b = peer(&mut relay, 7, 2);
    assert_eq!((a.status(), b.status()), (Status::Joined, Status::Joined));
    assert_eq!(relay.peers(7), [1, 2]);

    a.send_to(2, Channel::Datagram, b"input".to_vec()).unwrap();
    a.send_to(2, Channel::Message, b"chat".to_vec()).unwrap();
    a.send_to(ALL, Channel::Ordered, b"first".to_vec()).unwrap();
    a.send_to(ALL, Channel::Ordered, b"second".to_vec())
        .unwrap();
    b.send(Channel::Datagram, b"snapshot".to_vec()).unwrap();
    b.send_latest(b"big snapshot".to_vec()).unwrap();
    relay.pump(1);

    assert_eq!(
        all(&mut b),
        [
            got(1, Channel::Datagram, b"input"),
            got(1, Channel::Message, b"chat"),
            got(1, Channel::Ordered, b"first"),
            got(1, Channel::Ordered, b"second"),
        ]
    );
    assert_eq!(
        all(&mut a),
        [
            got(2, Channel::Datagram, b"snapshot"),
            got(2, Channel::Message, b"big snapshot"),
        ]
    );
    assert_eq!(relay.stats().forwarded, 6);
}

#[test]
fn rooms_and_receivers_are_kept_apart() {
    let mut relay = Relay::new(Limits::DEFAULT);
    let mut a = peer(&mut relay, 1, 1);
    let mut b = peer(&mut relay, 1, 2);
    let mut c = peer(&mut relay, 1, 3);
    let mut other = peer(&mut relay, 2, 2);

    a.talk_to(3);
    a.send(Channel::Message, b"to three".to_vec()).unwrap();
    a.talk_to(ALL);
    a.send(Channel::Message, b"to all".to_vec()).unwrap();
    a.send_to(9, Channel::Message, b"to nobody".to_vec())
        .unwrap();
    relay.pump(0);

    assert_eq!(all(&mut b), [got(1, Channel::Message, b"to all")]);
    assert_eq!(
        all(&mut c),
        [
            got(1, Channel::Message, b"to three"),
            got(1, Channel::Message, b"to all"),
        ]
    );
    assert_eq!(all(&mut a), []);
    assert_eq!(all(&mut other), []);
    assert_eq!(relay.stats().dropped, 1);
}

#[test]
fn bytes_it_cant_parse_arrive_unchanged_and_are_never_read() {
    let mut relay = Relay::new(Limits::DEFAULT);
    let mut a = peer(&mut relay, 7, 1);
    let mut b = peer(&mut relay, 7, 2);

    // Every byte value, and payloads that are frames of the relay itself: a join into another
    // room, a welcome, a refusal and data to someone else. The relay must not act on any.
    let mut join = vec![b'J'];
    join.extend_from_slice(&8u64.to_le_bytes());
    join.extend_from_slice(&3u32.to_le_bytes());
    let mut data = vec![b'D'];
    data.extend_from_slice(&1u32.to_le_bytes());
    data.extend_from_slice(b"inner");
    let every: Vec<u8> = (0..=255).collect();
    let payloads = [every, join, b"W".to_vec(), b"R\x01".to_vec(), data, vec![]];
    for channel in [Channel::Ordered, Channel::Message, Channel::Datagram] {
        for payload in &payloads {
            a.send_to(2, channel, payload.clone()).unwrap();
        }
    }
    relay.pump(0);

    let expected: Vec<_> = [Channel::Ordered, Channel::Message, Channel::Datagram]
        .into_iter()
        .flat_map(|channel| payloads.iter().map(move |p| got(1, channel, p)))
        .collect();
    assert_eq!(all(&mut b), expected);
    assert_eq!(all(&mut a), []);
    assert_eq!((a.status(), b.status()), (Status::Joined, Status::Joined));
    assert_eq!(relay.peers(7), [1, 2]);
    assert_eq!(relay.peers(8), Vec::<PeerId>::new());
    assert_eq!(
        relay.stats(),
        Stats {
            forwarded: 18,
            ..Stats::default()
        }
    );
}

#[test]
fn the_relay_changes_only_the_header() {
    // What the relay sends, as the receiver's connection sees it, before `Peer` takes it apart.
    let mut relay = Relay::new(Limits::DEFAULT);
    let mut a = peer(&mut relay, 7, 1);
    let (raw, relays) = pair(1200);
    relay.add(relays, 0).unwrap();
    let mut raw = Peer::join(raw, 7, 2, unsent).unwrap().into_inner();
    relay.pump(0);
    assert_eq!(raw.receive().unwrap().bytes, welcome(16));

    let payload: Vec<u8> = (0..=255).rev().collect();
    a.send_to(2, Channel::Message, payload.clone()).unwrap();
    relay.pump(0);
    let arrived = raw.receive().unwrap().bytes;
    assert_eq!(arrived[..HEADER], [b'D', 1, 0, 0, 0]);
    assert_eq!(arrived[HEADER..], payload);
}

#[test]
fn joins_are_refused_with_a_reason() {
    let limits = Limits {
        rooms: 1,
        peers_per_room: 2,
        ..Limits::DEFAULT
    };
    let mut relay = Relay::new(limits);
    let mut a = peer(&mut relay, 1, 1);
    let refused = |relay: &mut Relay<Memory>, room, me| {
        let mut peer = peer(relay, room, me);
        assert_eq!(peer.receive_from(), None);
        peer.status()
    };
    assert_eq!(refused(&mut relay, 1, 1), Status::Refused(Refusal::Taken));
    assert_eq!(
        refused(&mut relay, 1, ALL),
        Status::Refused(Refusal::Reserved)
    );
    assert_eq!(refused(&mut relay, 2, 1), Status::Refused(Refusal::Full));
    assert_eq!(refused(&mut relay, 1, 2), Status::Joined);
    assert_eq!(
        refused(&mut relay, 1, 3),
        Status::Refused(Refusal::RoomFull)
    );
    assert_eq!(relay.stats().refused, 4);
    assert_eq!(a.status(), Status::Joined);
    assert_eq!(all(&mut a), []);

    let texts: Vec<String> = [
        Refusal::Taken,
        Refusal::RoomFull,
        Refusal::Full,
        Refusal::Reserved,
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    assert_eq!(
        texts,
        [
            "another peer of the room has this id",
            "the room is full",
            "the relay has no room for another room",
            "the id is reserved for sending to all",
        ]
    );
}

#[test]
fn a_room_of_no_peers_refuses_each_join() {
    let limits = Limits {
        peers_per_room: 0,
        ..Limits::DEFAULT
    };
    let mut relay = Relay::new(limits);
    let mut a = peer(&mut relay, 1, 1);
    a.receive_from();
    assert_eq!(a.status(), Status::Refused(Refusal::RoomFull));
}

#[test]
fn a_peer_that_left_frees_its_id_and_hears_nothing_more() {
    let mut relay = Relay::new(Limits::DEFAULT);
    let mut a = peer(&mut relay, 1, 1);
    let b = peer(&mut relay, 1, 2);
    assert_eq!(relay.connections(), 2);
    relay.retain(|connection| !Rc::ptr_eq(&connection.out, &b.get_ref().inbox));
    assert_eq!(relay.connections(), 1);
    assert_eq!(relay.peers(1), [1]);
    a.send_to(2, Channel::Message, b"hello?".to_vec()).unwrap();
    relay.pump(0);
    assert_eq!(relay.stats().dropped, 1);

    let mut again = peer(&mut relay, 1, 2);
    assert_eq!(again.status(), Status::Joined);
    // The last peer of a room leaves: the room goes, and frees its place.
    let links = relay.connections();
    relay.retain(|_| false);
    assert_eq!((links, relay.connections()), (2, 0));
    assert_eq!(relay.peers(1), Vec::<PeerId>::new());
    assert_eq!(all(&mut again), []);
}

#[test]
fn data_before_a_join_and_damaged_frames_go_nowhere() {
    let mut relay = Relay::new(Limits::DEFAULT);
    let mut a = peer(&mut relay, 1, 1);
    let (mut raw, relays) = pair(1200);
    relay.add(relays, 0).unwrap();
    raw.send(Channel::Datagram, b"D\x01\x00\x00\x00early".to_vec())
        .unwrap();
    raw.send(Channel::Message, b"J short".to_vec()).unwrap();
    raw.send(Channel::Message, b"?".to_vec()).unwrap();
    raw.send(Channel::Message, vec![]).unwrap();
    relay.pump(0);
    // A join on a channel that isn't ordered is refused as damaged.
    let mut join = vec![b'J'];
    join.extend_from_slice(&1u64.to_le_bytes());
    join.extend_from_slice(&2u32.to_le_bytes());
    raw.send(Channel::Message, join.clone()).unwrap();
    relay.pump(0);
    assert_eq!(relay.peers(1), [1]);
    // A second join of a peer that joined is damaged too.
    raw.send(Channel::Ordered, join.clone()).unwrap();
    raw.send(Channel::Ordered, join).unwrap();
    // Data that is too short for its header.
    raw.send(Channel::Message, b"D\x01".to_vec()).unwrap();
    relay.pump(0);
    assert_eq!(relay.peers(1), [1, 2]);
    assert_eq!(all(&mut a), []);
    assert_eq!(
        relay.stats(),
        Stats {
            dropped: 1,
            damaged: 6,
            ..Stats::default()
        }
    );
    // The peer ignores what no relay of this version sends.
    let mut seen = vec![];
    while let Some(r) = raw.receive() {
        seen.push(r.bytes);
    }
    assert_eq!(seen, [welcome(16)]);
}

#[test]
fn a_peer_drops_what_isnt_from_the_relay() {
    let (mine, mut relays) = pair(1200);
    let mut peer = Peer::join(mine, 1, 1, unsent).unwrap();
    for bytes in [&b"?"[..], b"R\x09", b"D\x01", b"W", &welcome(16)] {
        relays.send(Channel::Ordered, bytes.to_vec()).unwrap();
    }
    assert_eq!(peer.receive(), None);
    assert_eq!(peer.status(), Status::Joined);
}

#[test]
fn a_datagram_keeps_room_for_the_header() {
    let mut relay = Relay::new(Limits::DEFAULT);
    let mut a = peer(&mut relay, 1, 1);
    let (small, relays) = pair(100);
    relay.add(relays, 0).unwrap();
    let mut b = Peer::join(small, 1, 2, unsent).unwrap();
    relay.pump(0);
    assert_eq!(a.max_datagram(), 1200 - HEADER);
    assert_eq!(b.max_datagram(), 100 - HEADER);
    assert_eq!(
        b.send(Channel::Datagram, vec![0; 96]),
        Err(SendError::TooLarge { len: 96, max: 95 })
    );
    b.send(Channel::Datagram, vec![0; 95]).unwrap();
    // Too large for the receiver's connection: dropped, as the network may drop a datagram.
    a.send_to(2, Channel::Datagram, vec![0; 200]).unwrap();
    a.send_to(2, Channel::Message, vec![0; 200]).unwrap();
    relay.pump(0);
    assert_eq!(all(&mut a), [got(2, Channel::Datagram, &[0; 95])]);
    assert_eq!(all(&mut b), [got(1, Channel::Message, &[0; 200])]);
    assert_eq!(relay.stats().dropped, 1);
}

#[test]
fn a_peer_that_floods_waits_and_the_others_go_on() {
    let limits = Limits {
        bytes_per_second: 10_000,
        burst: 1_000,
        ..Limits::DEFAULT
    };
    let mut relay = Relay::new(limits);
    let mut flood = peer(&mut relay, 1, 1);
    let mut b = peer(&mut relay, 1, 2);
    let mut c = peer(&mut relay, 1, 3);
    // 20 messages of 105 bytes to two peers: 4200 bytes, with a burst of 1000.
    for i in 0..20u8 {
        flood.send_to(ALL, Channel::Ordered, vec![i; 100]).unwrap();
    }
    b.send_to(3, Channel::Ordered, b"still here".to_vec())
        .unwrap();
    relay.pump(0);

    // 5 copies of 105 bytes fit in the burst, the 5th puts it in debt.
    let first = all(&mut c);
    assert_eq!(first.len(), 6);
    assert_eq!(first[5], got(2, Channel::Ordered, b"still here"));
    assert_eq!(all(&mut b).len(), 5);

    // Nothing is lost: the rest comes as the budget fills, 10 bytes a millisecond, in order.
    relay.pump(1_000);
    assert_eq!(all(&mut c), []);
    let mut arrived: Vec<u8> = first[..5].iter().map(|(_, r)| r.bytes[0]).collect();
    let mut now = 0;
    while arrived.len() < 20 {
        now += 10_000;
        relay.pump(now);
        arrived.extend(all(&mut c).iter().map(|(_, r)| r.bytes[0]));
        assert!(now < 1_000_000, "the flood never drained");
    }
    assert_eq!(arrived, (0..20).collect::<Vec<u8>>());
    assert_eq!(all(&mut b).len(), 15);
    // 4200 bytes at 10 a millisecond, less the burst.
    assert!((300_000..=420_000).contains(&now), "{now}");
}

#[test]
fn a_budget_holds_no_more_than_the_burst() {
    let limits = Limits {
        bytes_per_second: 1_000,
        burst: 210,
        ..Limits::DEFAULT
    };
    let mut relay = Relay::new(limits);
    let mut a = peer(&mut relay, 1, 1);
    let mut b = peer(&mut relay, 1, 2);
    // A long quiet time doesn't save up more than the burst.
    let later = 3_600_000_000;
    for _ in 0..4 {
        a.send_to(2, Channel::Message, vec![0; 100]).unwrap();
    }
    relay.pump(later);
    // 105, 210, then 315 is in debt: three go, the fourth waits.
    assert_eq!(all(&mut b).len(), 3);
    relay.pump(later);
    assert_eq!(all(&mut b).len(), 0);
}

fn join_frame(room: u64, me: PeerId) -> Vec<u8> {
    let mut join = vec![b'J'];
    join.extend_from_slice(&room.to_le_bytes());
    join.extend_from_slice(&me.to_le_bytes());
    join
}

/// What a relay whose rooms hold `peers` peers welcomes with.
fn welcome(peers: u32) -> Vec<u8> {
    let mut bytes = vec![b'W'];
    bytes.extend_from_slice(&peers.to_le_bytes());
    bytes
}

fn data_frame(to: PeerId, payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![b'D'];
    bytes.extend_from_slice(&to.to_le_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

/// The relay drops data before a join: a message on a stream of its own could overtake the join.
#[test]
fn the_relay_drops_reliable_data_that_comes_before_the_join() {
    let mut relay = Relay::new(Limits::DEFAULT);
    let mut a = peer(&mut relay, 1, 1);
    let (mut raw, relays) = pair(1200);
    relay.add(relays, 0).unwrap();
    raw.send(Channel::Message, data_frame(1, b"chat")).unwrap();
    raw.send(Channel::Ordered, b"P\x01\x00\x00\x00piece".to_vec())
        .unwrap();
    raw.send(Channel::Ordered, join_frame(1, 2)).unwrap();
    relay.pump(0);
    assert_eq!(relay.peers(1), [1, 2]);
    assert_eq!(all(&mut a), []);
    assert_eq!(relay.stats().dropped, 2);
    assert_eq!(raw.receive().unwrap().bytes, welcome(16));
}

/// So a peer holds its reliable sends until the relay welcomed it, however many there are.
#[test]
fn a_peer_holds_its_reliable_sends_until_the_welcome() {
    let mut relay = Relay::new(Limits::DEFAULT);
    let mut a = peer(&mut relay, 1, 1);
    let (mine, relays) = pair(1200);
    let to_relay = relays.inbox.clone();
    relay.add(relays, 0).unwrap();
    let mut b = Peer::join(mine, 1, 2, unsent).unwrap();
    // More than the burst of 256 KiB, in messages of 60 KiB.
    for i in 0..5 {
        b.send_to(1, Channel::Message, vec![i; 60 << 10]).unwrap();
    }
    b.send_latest(b"old snapshot".to_vec()).unwrap();
    b.send_latest(b"new snapshot".to_vec()).unwrap();
    b.send_to(1, Channel::Datagram, b"input".to_vec()).unwrap();
    // Only the join and the datagram went: nothing reliable can overtake the join.
    let sent: Vec<u8> = to_relay.borrow().iter().map(|r| r.bytes[0]).collect();
    assert_eq!(sent, b"JD");
    relay.pump(0);
    assert_eq!(b.status(), Status::Joining);
    // A send sees the welcome, and what waited goes, through the budget as any other data.
    b.send_to(1, Channel::Ordered, b"after".to_vec()).unwrap();
    assert_eq!(b.status(), Status::Joined);
    for second in 1..=3 {
        relay.pump(second * 1_000_000);
    }
    let mut came = all(&mut a);
    came.sort_by(|x, y| x.1.bytes.cmp(&y.1.bytes));
    let mut want: Vec<_> = (0..5)
        .map(|i| got_owned(2, Channel::Message, vec![i; 60 << 10]))
        .collect();
    want.push(got(2, Channel::Ordered, b"after"));
    want.push(got(2, Channel::Message, b"new snapshot"));
    // In memory the datagram comes after the join, so it goes through too.
    want.push(got(2, Channel::Datagram, b"input"));
    want.sort_by(|x, y| x.1.bytes.cmp(&y.1.bytes));
    assert_eq!(came, want);
    assert_eq!(relay.stats().dropped, 0);

    // A refusal drops what waited.
    let (mine, relays) = pair(1200);
    let to_relay = relays.inbox.clone();
    relay.add(relays, 3_000_000).unwrap();
    let mut taken = Peer::join(mine, 1, 2, unsent).unwrap();
    taken
        .send_to(1, Channel::Message, b"lost".to_vec())
        .unwrap();
    taken.send_latest(b"lost too".to_vec()).unwrap();
    relay.pump(3_000_000);
    assert_eq!(taken.receive_from(), None);
    assert_eq!(taken.status(), Status::Refused(Refusal::Taken));
    taken
        .send_to(1, Channel::Message, b"late".to_vec())
        .unwrap();
    let sent: Vec<u8> = to_relay.borrow().iter().map(|r| r.bytes[0]).collect();
    assert_eq!(sent, b"D");
}

/// A server sends snapshots of up to 16 MiB, and a client of the socket at most 64 KiB.
#[test]
fn a_large_reliable_send_goes_in_pieces_and_arrives_whole() {
    let limits = Limits {
        burst: 1 << 24,
        ..Limits::DEFAULT
    };
    let mut relay = Relay::new(limits);
    let mut a = peer(&mut relay, 1, 1);
    let (mine, relays) = pair(1200);
    let to_relay = relays.inbox.clone();
    relay.add(relays, 0).unwrap();
    let mut b = Peer::join(mine, 1, 2, unsent).unwrap();
    relay.pump(0);
    assert_eq!(b.receive_from(), None);
    let snapshot: Vec<u8> = (0..200_000u32).map(|i| i as u8).collect();
    b.send_latest(snapshot.clone()).unwrap();
    b.send_to(1, Channel::Message, vec![9; 1 << 16]).unwrap();
    assert_eq!(
        b.send_to(1, Channel::Message, vec![0; MOST_MESSAGE + 1]),
        Err(SendError::TooLarge {
            len: MOST_MESSAGE + 1,
            max: MOST_MESSAGE
        })
    );
    let frames: Vec<(Channel, u8, usize)> = to_relay
        .borrow()
        .iter()
        .map(|r| (r.channel, r.bytes[0], r.bytes.len()))
        .collect();
    let piece = (1 << 16) - HEADER;
    assert_eq!(
        frames,
        [
            (Channel::Ordered, b'S', 1 << 16),
            (Channel::Ordered, b'P', 1 << 16),
            (Channel::Ordered, b'P', 1 << 16),
            (Channel::Ordered, b'E', HEADER + 200_000 - 3 * piece),
            (Channel::Ordered, b'S', 1 << 16),
            (Channel::Ordered, b'E', HEADER + HEADER),
        ]
    );
    relay.pump(0);
    assert_eq!(
        all(&mut a),
        [
            got_owned(2, Channel::Ordered, snapshot),
            got_owned(2, Channel::Ordered, vec![9; 1 << 16]),
        ]
    );
}

/// What arrives in pieces, from the relay's side.
#[test]
fn a_peer_puts_pieces_together_for_each_sender() {
    let (mine, mut relays) = pair(1200);
    let mut peer = Peer::join(mine, 1, 1, unsent).unwrap();
    let marked = |kind: u8| {
        move |from: PeerId, bytes: &[u8]| {
            let mut frame = data_frame(from, bytes);
            frame[0] = kind;
            frame
        }
    };
    let (start, piece, end) = (marked(b'S'), marked(b'P'), marked(b'E'));
    // Data that comes before the welcome waits for the next receive.
    relays
        .send(Channel::Message, data_frame(7, b"early"))
        .unwrap();
    relays.send(Channel::Ordered, welcome(16)).unwrap();
    for (channel, bytes) in [
        (Channel::Ordered, start(2, b"from ")),
        (Channel::Ordered, start(3, b"other ")),
        (Channel::Ordered, piece(2, b"peer ")),
        (Channel::Ordered, end(2, b"two")),
        (Channel::Ordered, end(3, b"three")),
        // Pieces come only on the ordered channel.
        (Channel::Message, start(2, b"lost")),
        (Channel::Datagram, data_frame(2, b"quick")),
        // Too large: dropped until it ends, and the next one is whole again.
        (Channel::Ordered, start(4, &vec![0; MOST_MESSAGE])),
        (Channel::Ordered, piece(4, b"x")),
        (Channel::Ordered, end(4, b"end")),
        (Channel::Ordered, data_frame(4, b"next")),
        // Pieces without a start are dropped, and so is an end that came twice.
        (Channel::Ordered, piece(5, b"middle")),
        (Channel::Ordered, end(5, b"end")),
        (Channel::Ordered, end(2, b"again")),
        // A start, or whole data, of the same sender drops what it didn't end.
        (Channel::Ordered, start(6, b"lost ")),
        (Channel::Ordered, start(6, b"kept ")),
        (Channel::Ordered, end(6, b"six")),
        (Channel::Ordered, start(6, b"lost")),
        (Channel::Ordered, data_frame(6, b"whole")),
        (Channel::Ordered, end(6, b"lost")),
    ] {
        relays.send(channel, bytes).unwrap();
    }
    peer.send_to(7, Channel::Message, b"hi".to_vec()).unwrap();
    assert_eq!(peer.status(), Status::Joined);
    assert_eq!(
        all(&mut peer),
        [
            got(7, Channel::Message, b"early"),
            got(2, Channel::Ordered, b"from peer two"),
            got(3, Channel::Ordered, b"other three"),
            got(2, Channel::Datagram, b"quick"),
            got(4, Channel::Ordered, b"next"),
            got(6, Channel::Ordered, b"kept six"),
            got(6, Channel::Ordered, b"whole"),
        ]
    );
    assert_eq!(peer.unfinished(), 0);
}

/// Each sender may send up to 16 MiB, and a room of 4 holds 4 senders, the peer itself
/// included: a relay that sends pieces of a fifth, which a relay of this version never does,
/// can't make the peer hold more.
#[test]
fn a_peer_holds_no_more_than_its_bound_of_unfinished_messages() {
    let (mine, mut relays) = pair(1200);
    let mut peer = Peer::join(mine, 1, 1, unsent).unwrap();
    assert_eq!(peer.most_unfinished(), 0);
    relays.send(Channel::Ordered, welcome(4)).unwrap();
    let frame = |kind: u8, from: PeerId, bytes: &[u8]| {
        let mut frame = data_frame(from, bytes);
        frame[0] = kind;
        frame
    };
    let part = vec![1; MOST_MESSAGE - 1];
    for from in 2..6 {
        relays
            .send(Channel::Ordered, frame(b'S', from, &part))
            .unwrap();
    }
    // The fifth sender's start goes past the bound: its message is dropped, the others go on.
    relays
        .send(Channel::Ordered, frame(b'S', 6, &part))
        .unwrap();
    for from in 2..7 {
        relays
            .send(Channel::Ordered, frame(b'E', from, b"!"))
            .unwrap();
    }
    let came: Vec<(PeerId, usize)> = all(&mut peer)
        .into_iter()
        .map(|(from, r)| (from, r.bytes.len()))
        .collect();
    assert_eq!(came, [2, 3, 4, 5].map(|from| (from, MOST_MESSAGE)).to_vec());
    assert_eq!(
        (peer.unfinished(), peer.most_unfinished()),
        (0, 4 * MOST_MESSAGE)
    );
}

/// The relay forwards a send to the sender's own id, so in a room of one a message in pieces to
/// itself arrives, and so does one sent while the others of a full room send theirs.
#[test]
fn a_message_in_pieces_to_itself_arrives() {
    let limits = Limits {
        peers_per_room: 1,
        ..Limits::DEFAULT
    };
    let mut relay = Relay::new(limits);
    let mut alone = peer(&mut relay, 1, 1);
    assert_eq!(alone.most_unfinished(), MOST_MESSAGE);
    alone
        .send_to(1, Channel::Ordered, vec![7; MOST_MESSAGE])
        .unwrap();
    let mut came = vec![];
    for second in 1..100 {
        relay.pump(second * 1_000_000);
        came.extend(all(&mut alone).into_iter().map(|(from, r)| {
            assert!(r.bytes.iter().all(|&b| b == 7));
            (from, r.bytes.len())
        }));
    }
    assert_eq!(came, [(1, MOST_MESSAGE)]);
    assert_eq!(alone.unfinished(), 0);
}

/// Five senders of a room of 16 each send the largest message to one peer at once. Their pieces
/// come mixed, and the peer holds all five unfinished: every one arrives.
#[test]
fn the_largest_messages_of_many_senders_at_once_all_arrive() {
    let mut relay = Relay::new(Limits::DEFAULT);
    let mut to = peer(&mut relay, 1, 1);
    assert_eq!(to.most_unfinished(), 16 * MOST_MESSAGE);
    let mut senders: Vec<Peer<Memory>> = (2..7).map(|me| peer(&mut relay, 1, me)).collect();
    for (me, sender) in (2u8..).zip(&mut senders) {
        sender
            .send_to(1, Channel::Ordered, vec![me; MOST_MESSAGE])
            .unwrap();
    }
    let mut came = vec![];
    let mut most = 0;
    for second in 1..100 {
        relay.pump(second * 1_000_000);
        // Each sender's budget lets a few pieces through in each pump: they come mixed.
        came.extend(all(&mut to).into_iter().map(|(from, r)| {
            assert!(r.bytes.iter().all(|&b| u32::from(b) == from));
            (from, r.bytes.len())
        }));
        most = most.max(to.unfinished());
    }
    assert!(most > 4 * MOST_MESSAGE, "the transfers didn't overlap");
    assert_eq!(
        came,
        (2..7).map(|from| (from, MOST_MESSAGE)).collect::<Vec<_>>()
    );
    assert_eq!(to.unfinished(), 0);
}

/// 640 KiB to all, of which a budget of 256 KiB lets the relay forward a part in one pump.
fn start_a_transfer(relay: &mut Relay<Memory>, a: &mut Peer<Memory>) -> Vec<u8> {
    let message: Vec<u8> = (0..640u32 << 10).map(|i| (i % 251) as u8).collect();
    a.send_to(ALL, Channel::Ordered, message.clone()).unwrap();
    relay.pump(0);
    message
}

#[test]
fn a_peer_that_joins_in_the_middle_of_a_transfer_drops_its_pieces() {
    let mut relay = Relay::new(Limits::DEFAULT);
    let mut a = peer(&mut relay, 1, 1);
    let mut b = peer(&mut relay, 1, 2);
    let message = start_a_transfer(&mut relay, &mut a);
    assert_eq!(all(&mut b), []);
    assert!(b.unfinished() > 0);
    let mut c = peer(&mut relay, 1, 3);
    for second in 1..=3 {
        relay.pump(second * 1_000_000);
    }
    a.send_to(ALL, Channel::Ordered, b"next".to_vec()).unwrap();
    relay.pump(4_000_000);
    assert_eq!(
        all(&mut b),
        [
            got_owned(1, Channel::Ordered, message),
            got(1, Channel::Ordered, b"next"),
        ]
    );
    assert_eq!(all(&mut c), [got(1, Channel::Ordered, b"next")]);
    assert_eq!((b.unfinished(), c.unfinished()), (0, 0));
}

#[test]
fn a_sender_that_leaves_in_the_middle_of_a_transfer_leaves_nothing_behind() {
    let mut relay = Relay::new(Limits::DEFAULT);
    let mut b = peer(&mut relay, 1, 2);
    for round in 0..3 {
        // A new id each round, and then the id of the last one again.
        let id = 10 + round.min(1);
        let mut a = peer(&mut relay, 1, id);
        start_a_transfer(&mut relay, &mut a);
        assert_eq!(all(&mut b), []);
        assert!(b.unfinished() > 0);
        relay.retain(|connection| !Rc::ptr_eq(&connection.out, &a.get_ref().inbox));
        assert_eq!(all(&mut b), []);
        assert_eq!(b.unfinished(), 0);
    }
    // The id comes back, and its first message is whole, not the end of the old one.
    let mut again = peer(&mut relay, 1, 11);
    again
        .send_to(2, Channel::Ordered, b"hello".to_vec())
        .unwrap();
    relay.pump(10_000_000);
    assert_eq!(all(&mut b), [got(11, Channel::Ordered, b"hello")]);
}

fn unsent(memory: &Memory) -> usize {
    memory.out.borrow().iter().map(|r| r.bytes.len()).sum()
}

/// What goes from `peer` to the relay: the kind and the length of each frame.
fn frames(to_relay: &Queue) -> Vec<(u8, usize)> {
    to_relay
        .borrow()
        .iter()
        .map(|r| (r.bytes[0], r.bytes.len()))
        .collect()
}

#[test]
fn only_the_newest_snapshot_waits_whatever_its_size() {
    let limits = Limits {
        burst: 1 << 24,
        ..Limits::DEFAULT
    };
    let mut relay = Relay::new(limits);
    let mut a = peer(&mut relay, 1, 1);
    let (mine, relays) = pair(1200);
    let to_relay = relays.inbox.clone();
    relay.add(relays, 0).unwrap();
    let mut b = Peer::join(mine, 1, 2, unsent).unwrap();
    let big = |n: u8| vec![n; 100_000];
    // Before the welcome: a small one, then large ones. Only the newest goes.
    b.send_latest(b"small".to_vec()).unwrap();
    b.send_latest(big(1)).unwrap();
    b.send_latest(big(2)).unwrap();
    assert_eq!(frames(&to_relay), [(b'J', 13)]);
    relay.pump(0);
    assert_eq!(b.receive_from(), None);
    assert_eq!(
        frames(&to_relay),
        [(b'S', 1 << 16), (b'E', 100_000 - (1 << 16) + 2 * HEADER)]
    );

    // The relay hasn't read them yet: newer ones wait, and replace each other.
    b.send_latest(big(3)).unwrap();
    b.send_latest(b"small again".to_vec()).unwrap();
    b.send_latest(big(4)).unwrap();
    assert_eq!(frames(&to_relay).len(), 2);
    relay.pump(0);
    assert_eq!(b.receive_from(), None);
    assert_eq!(frames(&to_relay).len(), 2);
    relay.pump(0);
    assert_eq!(
        all(&mut a),
        [
            got_owned(2, Channel::Ordered, big(2)),
            got_owned(2, Channel::Ordered, big(4)),
        ]
    );
    // A small one goes at once once the last transfer went.
    assert_eq!(b.receive_from(), None);
    b.send_latest(b"small".to_vec()).unwrap();
    relay.pump(0);
    assert_eq!(all(&mut a), [got(2, Channel::Message, b"small")]);
}

/// A connection that keeps one snapshot of `send_latest`, of any peer, as the socket does,
/// until `flush` sends it.
struct Slot {
    inner: Memory,
    slot: Option<Vec<u8>>,
}

impl Slot {
    fn flush(&mut self) {
        if let Some(bytes) = self.slot.take() {
            self.inner.send(Channel::Message, bytes).unwrap();
        }
    }
}

impl Transport for Slot {
    fn max_datagram(&self) -> usize {
        self.inner.max_datagram()
    }

    fn send(&mut self, channel: Channel, bytes: Vec<u8>) -> Result<(), SendError> {
        self.inner.send(channel, bytes)
    }

    fn send_latest(&mut self, bytes: Vec<u8>) -> Result<(), SendError> {
        self.slot = Some(bytes);
        Ok(())
    }

    fn receive(&mut self) -> Option<Received> {
        self.inner.receive()
    }
}

/// A server sends each client its own snapshot: none replaces that of another client.
#[test]
fn snapshots_for_different_peers_never_replace_each_other() {
    let limits = Limits {
        burst: 1 << 24,
        ..Limits::DEFAULT
    };
    let mut relay = Relay::new(limits);
    let mut a = peer(&mut relay, 1, 1);
    let mut c = peer(&mut relay, 1, 3);
    let (mine, relays) = pair(1200);
    relay.add(relays, 0).unwrap();
    let mine = Slot {
        inner: mine,
        slot: None,
    };
    let mut b = Peer::join(mine, 1, 2, |slot: &Slot| unsent(&slot.inner)).unwrap();
    let send = |b: &mut Peer<Slot>, to: PeerId, bytes: &[u8]| {
        b.talk_to(to);
        b.send_latest(bytes.to_vec()).unwrap();
    };
    let deliver = |relay: &mut Relay<Memory>, b: &mut Peer<Slot>| {
        assert_eq!(b.receive_from(), None);
        b.get_mut().flush();
        relay.pump(0);
    };

    // Before the welcome: the newest for each.
    send(&mut b, 1, b"old for 1");
    send(&mut b, 1, b"for 1");
    send(&mut b, 3, b"for 3");
    relay.pump(0);
    deliver(&mut relay, &mut b);
    assert_eq!(all(&mut a), [got(2, Channel::Message, b"for 1")]);
    assert_eq!(all(&mut c), [got(2, Channel::Message, b"for 3")]);

    // After it: the transport keeps one snapshot, which only 1 uses.
    send(&mut b, 1, b"next for 1");
    send(&mut b, 3, b"next for 3");
    deliver(&mut relay, &mut b);
    assert_eq!(all(&mut a), [got(2, Channel::Message, b"next for 1")]);
    assert_eq!(all(&mut c), [got(2, Channel::Message, b"next for 3")]);

    // While the transport owes a large one, those that wait replace only their own.
    let big = vec![7; 100_000];
    send(&mut b, 3, &big);
    send(&mut b, 1, b"old for 1 again");
    send(&mut b, 3, b"old for 3 again");
    send(&mut b, 1, b"for 1 again");
    send(&mut b, 3, b"for 3 again");
    relay.pump(0);
    deliver(&mut relay, &mut b);
    relay.pump(0);
    assert_eq!(all(&mut a), [got(2, Channel::Message, b"for 1 again")]);
    assert_eq!(
        all(&mut c),
        [
            got_owned(2, Channel::Ordered, big),
            got(2, Channel::Message, b"for 3 again"),
        ]
    );
}

#[test]
fn connections_that_dont_join_in_time_are_let_go() {
    let limits = Limits {
        pending: 2,
        join_within: 1_000,
        ..Limits::DEFAULT
    };
    let mut relay = Relay::new(limits);
    let mut a = peer(&mut relay, 1, 1);
    let (_quiet, relays) = pair(1200);
    relay.add(relays, 0).unwrap();
    let (_other, relays) = pair(1200);
    relay.add(relays, 500).unwrap();
    let (_third, relays) = pair(1200);
    assert!(relay.add(relays, 500).is_none());
    assert_eq!((relay.pending(), relay.connections()), (2, 3));
    relay.pump(1_000);
    assert_eq!(relay.pending(), 2);
    // The first waited too long, the second not yet. A peer in a room stays.
    relay.pump(1_001);
    assert_eq!((relay.pending(), relay.connections()), (1, 2));
    // Its seat freed, another may wait.
    let (_fourth, relays) = pair(1200);
    relay.add(relays, 1_001).unwrap();
    relay.pump(1_501);
    assert_eq!((relay.pending(), relay.connections()), (1, 2));
    assert_eq!(relay.stats().let_go, 3);
    assert_eq!(relay.peers(1), [1]);
    assert_eq!(all(&mut a), []);

    // A refused peer has no seat either: it goes too.
    let (mine, relays) = pair(1200);
    relay.add(relays, 2_000).unwrap();
    let mut refused = Peer::join(mine, 1, 1, unsent).unwrap();
    relay.pump(2_000);
    assert_eq!(refused.receive_from(), None);
    assert_eq!(refused.status(), Status::Refused(Refusal::Taken));
    relay.pump(3_001);
    assert_eq!(relay.pending(), 0);
}

/// A receiver that stays connected but stops reading.
#[test]
fn a_receiver_that_falls_behind_is_let_go() {
    let limits = Limits {
        backlog: 1_000,
        ..Limits::DEFAULT
    };
    let mut relay = Relay::new(limits);
    let mut a = peer(&mut relay, 1, 1);
    let mut slow = peer(&mut relay, 1, 2);
    let mut c = peer(&mut relay, 1, 3);
    // What the relay sent that its receiver hasn't taken.
    let unsent = |m: &Memory| m.out.borrow().iter().map(|r| r.bytes.len()).sum::<usize>();
    for _ in 0..9 {
        a.send_to(ALL, Channel::Message, vec![0; 100]).unwrap();
    }
    relay.pump(0);
    // 945 bytes owed to each: not yet.
    assert_eq!(relay.let_go_slow(unsent), 0);
    assert_eq!(all(&mut c).len(), 9);
    a.send_to(ALL, Channel::Message, vec![0; 100]).unwrap();
    relay.pump(0);
    assert_eq!(relay.let_go_slow(unsent), 1);
    assert_eq!(relay.peers(1), [1, 3]);
    assert_eq!(relay.stats().let_go, 1);
    assert_eq!(all(&mut c).len(), 1);
    assert_eq!(all(&mut slow).len(), 10);
}
