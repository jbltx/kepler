//! Arena's two rounds, sent to clients as deltas over links that delay and lose packets. Every
//! packet that arrives must give the server's state hash.
//!
//! The bytes per tick are printed:
//!
//! ```bash
//! cargo test -p kepler-delta --test arena -- --nocapture
//! ```

use kepler_arena::{Arena, DOCUMENTS, Setup};
use kepler_delta::{Decoder, Encoder};
use kepler_replay::Game;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

#[allow(dead_code)]
#[path = "../../../../games/arena/examples/arena_digest.rs"]
mod arena_digest;
use arena_digest::{ROUND_LOST, ROUND_WON, run};

/// A seeded generator, so that a failing run can be run again.
struct SplitMix(u64);

impl SplitMix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// True with this chance in percent.
    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

/// One way in ticks, at 60 a second, and the chance in percent that a message is lost.
struct Link {
    name: &'static str,
    down: u64,
    up: u64,
    loss: u64,
}

const LINKS: [Link; 2] = [
    Link {
        name: "LAN",
        down: 0,
        up: 1,
        loss: 0,
    },
    // 4 ticks down and 5 back are 150 ms.
    Link {
        name: "150 ms, 2% loss",
        down: 4,
        up: 5,
        loss: 2,
    },
];

/// A client, and the messages on its way to and from it.
struct Client {
    link: &'static Link,
    arena: Arena,
    decoder: Decoder,
    /// The newest acknowledgement that reached the server.
    acked: Option<u64>,
    /// Packets with the tick at which each arrives.
    down: VecDeque<(u64, Vec<u8>)>,
    up: VecDeque<(u64, u64)>,
    random: SplitMix,
    sizes: Vec<usize>,
    loaded: usize,
    mismatches: usize,
}

impl Client {
    fn new(setup: &Arc<Setup>, link: &'static Link, seed: u64) -> Self {
        Self {
            link,
            arena: Arena::new(setup, 7),
            decoder: Decoder::new(),
            acked: None,
            down: VecDeque::new(),
            up: VecDeque::new(),
            random: SplitMix(seed),
            sizes: vec![],
            loaded: 0,
            mismatches: 0,
        }
    }

    /// One tick of the network, after the server's tick `now`.
    fn tick(&mut self, now: u64, encoder: &Encoder, hashes: &BTreeMap<u64, u64>) {
        while self.up.front().is_some_and(|(at, _)| *at <= now) {
            let (_, ack) = self.up.pop_front().unwrap();
            self.acked = self.acked.max(Some(ack));
        }
        let packet = encoder.encode(self.acked);
        self.sizes.push(packet.len());
        if !self.random.chance(self.link.loss) {
            self.down.push_back((now + self.link.down, packet));
        }
        while self.down.front().is_some_and(|(at, _)| *at <= now) {
            let (_, packet) = self.down.pop_front().unwrap();
            let rebuilt = self.decoder.decode(&packet).expect("a packet that arrived");
            self.arena
                .world_mut()
                .load(rebuilt.snapshot())
                .expect("the server's bytes");
            let hash = self.arena.world().hash().unwrap();
            if hashes.get(&rebuilt.tick()) != Some(&hash) {
                self.mismatches += 1;
            }
            self.loaded += 1;
            let ack = self.decoder.keep(rebuilt);
            if !self.random.chance(self.link.loss) {
                self.up.push_back((now + self.link.up, ack));
            }
        }
    }

    fn report(&self, round: &str) {
        let mut sorted = self.sizes.clone();
        sorted.sort_unstable();
        let at = |p: usize| sorted[(sorted.len() - 1) * p / 100];
        let mean = sorted.iter().sum::<usize>() / sorted.len();
        println!(
            "{round}, {}: {} ticks, {} loaded, bytes per tick: mean {mean}, p50 {}, p99 {}, max {}",
            self.link.name,
            sorted.len(),
            self.loaded,
            at(50),
            at(99),
            sorted[sorted.len() - 1],
        );
    }
}

/// Runs one round on the server, with a client on each link. Returns the clients, the server's
/// snapshot of each tick and its packet for a client that acknowledged nothing.
fn round(setup: &Arc<Setup>, script: &str) -> (Vec<Client>, BTreeMap<u64, Vec<u8>>) {
    let mut clients: Vec<Client> = (0..)
        .zip(&LINKS)
        .map(|(seed, link)| Client::new(setup, link, seed))
        .collect();
    let mut encoder: Option<Encoder> = None;
    let mut hashes = BTreeMap::new();
    let mut snapshots = BTreeMap::new();
    run(setup, script, |label, arena| {
        if label.is_some() {
            return;
        }
        let snapshot = arena.world().save().unwrap();
        let tick = match &mut encoder {
            Some(encoder) => encoder.push(snapshot.clone()).unwrap(),
            None => encoder
                .insert(Encoder::new(snapshot.clone()).unwrap())
                .tick(),
        };
        hashes.insert(tick, arena.world().hash().unwrap());
        snapshots.insert(tick, snapshot);
        let encoder = encoder.as_ref().unwrap();
        for client in &mut clients {
            client.tick(tick, encoder, &hashes);
        }
    });
    (clients, snapshots)
}

#[test]
fn both_rounds_arrive_with_the_servers_hashes() {
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    for (name, script) in [("rounds-won", ROUND_WON), ("rounds-lost", ROUND_LOST)] {
        let (clients, snapshots) = round(&setup, script);
        for client in &clients {
            client.report(name);
            assert_eq!(client.mismatches, 0, "{name}, {}", client.link.name);
        }
        let [lan, lossy] = &clients[..] else {
            unreachable!()
        };
        // Every packet arrives on the LAN, and about 98% on the other link.
        assert_eq!(lan.loaded, snapshots.len(), "{name}");
        assert!(lossy.loaded * 100 > snapshots.len() * 95, "{name}");
        assert!(lossy.loaded < snapshots.len(), "{name}: nothing was lost");
        // Deltas are much smaller than snapshots. The decision measured a mean of 271 bytes on
        // the LAN and 409 at 150 ms, against 4423 for a snapshot.
        let snapshot = snapshots.values().map(Vec::len).sum::<usize>() / snapshots.len();
        for client in &clients {
            let mean = client.sizes.iter().sum::<usize>() / client.sizes.len();
            assert!(mean * 4 < snapshot, "{name}, {}: {mean}", client.link.name);
        }
    }
}

/// A damaged byte never loads a state other than the server's: the packet is refused, `load`
/// refuses the bytes, or the damage changed nothing that the client rebuilds.
#[test]
fn a_damaged_byte_makes_load_fail() {
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    let mut snapshots = vec![];
    run(&setup, ROUND_WON, |label, arena| {
        if label.is_none() && snapshots.len() <= 100 {
            snapshots.push(arena.world().save().unwrap());
        }
    });
    let mut encoder = Encoder::new(snapshots[0].clone()).unwrap();
    for snapshot in &snapshots[1..100] {
        encoder.push(snapshot.clone()).unwrap();
    }
    let mut decoder = Decoder::new();
    let mut arena = Arena::new(&setup, 7);
    // The snapshot before is the baseline of the damaged packet.
    let baseline = decoder.keep(decoder.decode(&encoder.encode(None)).unwrap());
    encoder.push(snapshots[100].clone()).unwrap();
    let packet = encoder.encode(Some(baseline));
    assert_eq!(packet[16], 1, "a delta");
    let good = decoder.decode(&packet).unwrap();
    assert_eq!(good.snapshot(), snapshots[100]);

    // One damaged byte in the middle of the delta, as the decision's trial did.
    let mut damaged = packet.clone();
    damaged[packet.len() / 2 + 10] ^= 0x10;
    let refused = decoder.decode(&damaged).map_or(true, |rebuilt| {
        arena.world_mut().load(rebuilt.snapshot()).is_err()
    });
    assert!(refused);

    let mut failed = 0;
    for at in 0..packet.len() {
        let mut damaged = packet.clone();
        damaged[at] ^= 0x10;
        match decoder.decode(&damaged) {
            Ok(rebuilt) if rebuilt.snapshot() == good.snapshot() => {}
            Ok(rebuilt) => {
                let loaded = arena.world_mut().load(rebuilt.snapshot());
                assert!(loaded.is_err(), "byte {at} of {}", packet.len());
                failed += 1;
            }
            Err(_) => failed += 1,
        }
    }
    // Deflate ignores some bits at its end, and the rest is checked.
    assert!(failed + 2 >= packet.len(), "{failed} of {}", packet.len());
    arena.world_mut().load(good.snapshot()).unwrap();
}

/// The encoder knows how `save` starts its bytes, and the client writes the same start.
#[test]
fn any_world_is_a_snapshot() {
    let mut world = kepler_ecs::World::new();
    let encoder = Encoder::new(world.save().unwrap()).unwrap();
    let rebuilt = Decoder::new().decode(&encoder.encode(None)).unwrap();
    world.load(rebuilt.snapshot()).unwrap();
}
