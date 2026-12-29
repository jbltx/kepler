//! A server sends a client snapshot deltas against the last snapshot the client acknowledged, as
//! decision 0005 says, through 150 ms of lag at 60 ticks a second with every impairment on. The
//! client must rebuild every snapshot that reaches it, bit for bit.
//!
//! The encoding here is a stand-in for `kepler-delta` (#597), which isn't on `main` yet: the bytes
//! that differ, with their offsets. What the test checks is the loop around it: baselines that only
//! acknowledged ticks give, acknowledgements that get lost, packets that come late, twice, or out
//! of order, and snapshots too large for one datagram that go as a message instead.

use std::collections::BTreeMap;

use kepler_netsim::{Chance, Channel, Impairments, Network, Side, Transport};

/// No acknowledged snapshot this recent: send the whole snapshot.
const WINDOW: u32 = 64;
const FULL: u32 = u32::MAX;
const TICKS: u32 = 900;

/// The server's snapshot at `tick`: a clock that changes every tick, a large part that changes a
/// little now and then, and a ragdoll that appears and goes away again.
fn snapshot(tick: u32) -> Vec<u8> {
    let mut bytes = tick.to_le_bytes().to_vec();
    let mut world = vec![7u8; 1500];
    for (i, byte) in world.iter_mut().enumerate().step_by(97) {
        *byte = ((tick / 13) as usize + i) as u8;
    }
    bytes.extend(world);
    if (300..420).contains(&tick) {
        bytes.extend((0..2500).map(|i| {
            if i % 50 == 0 {
                (tick / 3) as u8
            } else {
                i as u8
            }
        }));
    }
    bytes
}

fn encode(new: &[u8], base: &[u8]) -> Vec<u8> {
    let mut out = (new.len() as u32).to_le_bytes().to_vec();
    for (i, &byte) in new.iter().enumerate() {
        if base.get(i) != Some(&byte) {
            out.extend((i as u32).to_le_bytes());
            out.push(byte);
        }
    }
    out
}

fn decode(delta: &[u8], base: &[u8]) -> Vec<u8> {
    let len = u32::from_le_bytes(delta[..4].try_into().unwrap()) as usize;
    let mut out = base.to_vec();
    out.resize(len, 0);
    for change in delta[4..].chunks(5) {
        let at = u32::from_le_bytes(change[..4].try_into().unwrap()) as usize;
        out[at] = change[4];
    }
    out
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Outcome {
    rebuilt: u32,
    as_message: u32,
    duplicates: u32,
    out_of_order: u32,
    full: u32,
    bytes: u64,
}

/// A is the server, B the client. One unit of time is one tick.
fn play(seed: u64) -> Outcome {
    // 150 ms is 9 ticks there and back.
    let lag = Impairments {
        delay: 4,
        jitter: 1,
        loss: Chance::percent(2),
        duplicate: Chance::percent(1),
        reorder: Chance::percent(1),
        reorder_hold: 3,
        ..Impairments::NONE
    };
    let mut network = Network::symmetric(seed, lag);
    let mut sent: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
    let mut acknowledged = None;
    let mut client: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
    let mut newest = 0;
    let mut outcome = Outcome::default();

    for tick in 0..TICKS + 20 {
        if tick < TICKS {
            let mut server = network.endpoint(Side::A);
            while let Some(ack) = server.receive() {
                let ack = u32_at(&ack.bytes, 0);
                acknowledged = acknowledged.max(Some(ack));
            }
            let now = snapshot(tick);
            let base = acknowledged.filter(|&a| tick - a <= WINDOW);
            let mut packet = tick.to_le_bytes().to_vec();
            packet.extend(base.unwrap_or(FULL).to_le_bytes());
            packet.extend(encode(&now, base.map_or(&[][..], |b| &sent[&b])));
            outcome.bytes += packet.len() as u64;
            let channel = if packet.len() <= server.max_datagram() {
                Channel::Datagram
            } else {
                outcome.as_message += 1;
                Channel::Message
            };
            server.send(channel, packet).unwrap();
            sent.insert(tick, now);
            sent.retain(|&t, _| tick - t <= WINDOW);
        }

        let mut ours = network.endpoint(Side::B);
        while let Some(packet) = ours.receive() {
            let (tick, base) = (u32_at(&packet.bytes, 0), u32_at(&packet.bytes, 4));
            if client.contains_key(&tick) {
                outcome.duplicates += 1;
                continue;
            }
            if tick < newest {
                outcome.out_of_order += 1;
            }
            newest = newest.max(tick);
            let base = if base == FULL {
                outcome.full += 1;
                &[][..]
            } else {
                // The server only uses what we acknowledged, and we keep all of it.
                &client[&base]
            };
            let rebuilt = decode(&packet.bytes[8..], base);
            assert_eq!(
                rebuilt,
                snapshot(tick),
                "seed {seed}: tick {tick} rebuilt wrong"
            );
            client.insert(tick, rebuilt);
            outcome.rebuilt += 1;
            ours.send(Channel::Datagram, tick.to_le_bytes().to_vec())
                .unwrap();
        }
        network.advance(1);
    }
    outcome
}

#[test]
fn deltas_rebuild_every_snapshot_through_a_bad_network() {
    let outcome = play(1);
    // About 2% of datagrams are lost, and no message.
    assert!(outcome.rebuilt > TICKS * 95 / 100, "{outcome:?}");
    assert!(outcome.rebuilt < TICKS, "{outcome:?}");
    assert!(
        outcome.as_message > 10,
        "the ragdoll's deltas don't fit a datagram: {outcome:?}"
    );
    assert!(outcome.duplicates > 0, "{outcome:?}");
    assert!(outcome.out_of_order > 0, "{outcome:?}");
    // The first ticks go whole, before any acknowledgement can return.
    assert!(outcome.full >= 9, "{outcome:?}");
    assert!(
        outcome.bytes < u64::from(TICKS) * 1500 / 4,
        "deltas are small: {outcome:?}"
    );
}

#[test]
fn the_same_seed_sends_the_same_deltas() {
    assert_eq!(play(2), play(2));
    assert_ne!(play(2), play(3));
}
