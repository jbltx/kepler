//! The relay over connections in memory: rooms, forwarding, refusals and limits.

use kepler_relay::{
    ALL, Channel, HEADER, Limits, Peer, PeerId, Received, Refusal, Relay, SendError, Stats, Status,
    Transport,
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
    let mut peer = Peer::join(mine, room, me).unwrap();
    relay.pump(0);
    assert_eq!(peer.receive_from(), None);
    peer
}

fn all(peer: &mut Peer<Memory>) -> Vec<(PeerId, Received)> {
    std::iter::from_fn(|| peer.receive_from()).collect()
}

fn got(from: PeerId, channel: Channel, bytes: &[u8]) -> (PeerId, Received) {
    let bytes = bytes.to_vec();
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
    let mut raw = Peer::join(raw, 7, 2).unwrap().into_inner();
    relay.pump(0);
    assert_eq!(raw.receive().unwrap().bytes, b"W");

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
    assert_eq!(seen, [b"W".to_vec()]);
}

#[test]
fn a_peer_drops_what_isnt_from_the_relay() {
    let (mine, mut relays) = pair(1200);
    let mut peer = Peer::join(mine, 1, 1).unwrap();
    for bytes in [&b"?"[..], b"R\x09", b"D\x01", b"W"] {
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
    let mut b = Peer::join(small, 1, 2).unwrap();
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

fn data_frame(to: PeerId, payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![b'D'];
    bytes.extend_from_slice(&to.to_le_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

/// A message on a stream of its own can arrive before the join, which comes on the ordered one.
#[test]
fn reliable_data_that_overtakes_the_join_waits_for_it() {
    let mut relay = Relay::new(Limits::DEFAULT);
    let mut a = peer(&mut relay, 1, 1);
    let (mut raw, relays) = pair(1200);
    relay.add(relays, 0).unwrap();
    raw.send(Channel::Message, data_frame(1, b"chat")).unwrap();
    raw.send(Channel::Message, data_frame(ALL, b"snapshot"))
        .unwrap();
    raw.send(Channel::Datagram, data_frame(1, b"input"))
        .unwrap();
    relay.pump(0);
    assert_eq!(all(&mut a), []);
    raw.send(Channel::Ordered, join_frame(1, 2)).unwrap();
    relay.pump(0);
    // Datagrams before the join are dropped, as the network may drop one.
    assert_eq!(
        all(&mut a),
        [
            got(2, Channel::Message, b"chat"),
            got(2, Channel::Message, b"snapshot"),
        ]
    );
    assert_eq!(relay.stats().dropped, 1);
    assert_eq!(raw.receive().unwrap().bytes, b"W");

    // A refused join drops what waited for it.
    let (mut taken, relays) = pair(1200);
    relay.add(relays, 0).unwrap();
    taken
        .send(Channel::Message, data_frame(1, b"lost"))
        .unwrap();
    taken.send(Channel::Ordered, join_frame(1, 2)).unwrap();
    relay.pump(0);
    assert_eq!(all(&mut a), []);
    assert_eq!(taken.receive().unwrap().bytes, b"R\x01");
    assert_eq!(relay.stats().dropped, 2);
}

#[test]
fn what_waits_for_a_join_holds_at_most_the_burst() {
    let limits = Limits {
        burst: 100,
        ..Limits::DEFAULT
    };
    let mut relay = Relay::new(limits);
    let mut a = peer(&mut relay, 1, 1);
    let (mut raw, relays) = pair(1200);
    relay.add(relays, 0).unwrap();
    // One message larger than the burst still waits, alone.
    raw.send(Channel::Message, data_frame(1, &[1; 200]))
        .unwrap();
    raw.send(Channel::Message, data_frame(1, &[2; 10])).unwrap();
    relay.pump(0);
    assert_eq!(relay.stats().dropped, 1);
    raw.send(Channel::Ordered, join_frame(1, 2)).unwrap();
    // The budget fills enough to read the join.
    relay.pump(1_000);
    assert_eq!(all(&mut a), [got(2, Channel::Message, &[1; 200])]);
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
    let mut refused = Peer::join(mine, 1, 1).unwrap();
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
