//! Arena's won round between one server and two clients, through the network simulator. One client
//! plays it: it sends the round's inputs over 150 ms of lag with 2% loss, ahead of the server's
//! tick by its estimate of the server's clock. The other watches over a LAN. Every snapshot that
//! reaches a client must give the server's state hash, and the server must play the round exactly
//! as it plays alone.

use kepler_arena::{Arena, DOCUMENTS, Input as Action, Setup};
use kepler_delta::Encoder;
use kepler_netsim::{Chance, Impairments, Network, Side};
use kepler_replay::Game;
use kepler_wire::{Client, ClientEvent, Event, Player, Server, Time};
use std::collections::BTreeMap;
use std::sync::Arc;

#[allow(dead_code)]
#[path = "../../../../games/arena/examples/arena_digest.rs"]
mod arena_digest;
use arena_digest::{ROUND_WON, Step, run, steps};

/// 60 ticks a second.
const TICK: Time = 16_667;
/// Server ticks before the round starts, so that both clients have joined.
const WAIT: u64 = 30;
/// How many ticks ahead of the server the player sends its inputs: 150 ms there and back is 9
/// ticks, the rest is room for a lost datagram or two.
const LEAD: u64 = 12;
/// The client's clock reads this much more than the server's.
const SKEW: Time = 3_000_000_123;

struct Seat {
    network: Network,
    player: Player,
    client: Client,
    arena: Arena,
    loaded: usize,
    mismatches: usize,
}

impl Seat {
    fn new(setup: &Arc<Setup>, server: &mut Server, seed: u64, link: Impairments) -> Self {
        let mut network = Network::symmetric(seed, link);
        let player = server.connect();
        let mut client = Client::new();
        client
            .join(&mut network.endpoint(Side::B), SKEW)
            .expect("a hello");
        Seat {
            network,
            player,
            client,
            arena: Arena::new(setup, 7),
            loaded: 0,
            mismatches: 0,
        }
    }

    /// The client's frame: snapshots in, then its inputs out.
    fn frame(&mut self, hashes: &BTreeMap<u64, u64>, script: &mut BTreeMap<u64, Vec<Action>>) {
        let now = self.network.now() + SKEW;
        let link = &mut self.network.endpoint(Side::B);
        for event in self.client.receive(link, now) {
            match event {
                ClientEvent::Welcome(_) => {}
                ClientEvent::Snapshot(rebuilt) => {
                    self.arena
                        .world_mut()
                        .load(rebuilt.snapshot())
                        .expect("the server's bytes");
                    let hash = self.arena.world().hash().unwrap();
                    if hashes.get(&rebuilt.tick()) != Some(&hash) {
                        self.mismatches += 1;
                    }
                    self.loaded += 1;
                    self.client.keep(link, rebuilt).unwrap();
                }
                _ => panic!("an unexpected event"),
            }
        }
        let Some(clock) = self.client.clock() else {
            return;
        };
        // The round's tick that the server runs `LEAD` ticks from now.
        let ahead = (clock.server_tick(now) + LEAD).saturating_sub(WAIT);
        while let Some(entry) = script.first_entry().filter(|e| *e.key() <= ahead) {
            let (tick, actions) = entry.remove_entry();
            for action in actions {
                let bytes = serde_json::to_vec(&action).unwrap();
                self.client.input(tick + WAIT, bytes).unwrap();
            }
        }
        self.client.send(link, now).unwrap();
    }
}

/// The round's inputs, by the number of ticks that ran before them.
fn script(setup: &Setup) -> BTreeMap<u64, Vec<Action>> {
    let mut script: BTreeMap<u64, Vec<Action>> = BTreeMap::new();
    let mut tick = 0;
    for step in steps(setup, ROUND_WON).unwrap() {
        match step {
            Step::Inputs(inputs) => script.entry(tick).or_default().extend(inputs),
            Step::Ticks(ticks) => tick += ticks,
            Step::Observe(_) => {}
        }
    }
    script
}

#[test]
fn the_round_reaches_both_clients_with_the_servers_hashes() {
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    let mut alone = vec![];
    run(&setup, ROUND_WON, |label, arena| {
        if label.is_none() {
            alone.push(arena.world().hash().unwrap());
        }
    });
    let mut script = script(&setup);
    let inputs = script.values().map(Vec::len).sum::<usize>();
    assert!(inputs > 3, "a round with inputs");

    let mut server = Server::new(TICK as u32, 8);
    let lossy = Impairments {
        delay: 75_000,
        jitter: 5_000,
        loss: Chance::percent(2),
        duplicate: Chance::percent(1),
        reorder: Chance::percent(1),
        reorder_hold: 20_000,
        ..Impairments::NONE
    };
    let lan = Impairments {
        delay: 300,
        ..Impairments::NONE
    };
    let mut seats = [
        Seat::new(&setup, &mut server, 1, lossy),
        Seat::new(&setup, &mut server, 2, lan),
    ];
    let mut arena = Arena::new(&setup, 7);
    let mut encoder: Option<Encoder> = None;
    let mut hashes = BTreeMap::new();
    let mut received: BTreeMap<u64, Vec<Action>> = BTreeMap::new();
    let mut late = 0;
    let mut played = vec![];
    let end = WAIT + alone.len() as u64 + 30;

    for step in 0..end {
        // The server's tick.
        let time = step * TICK;
        for seat in &mut seats {
            seat.network.advance_to(time);
            let link = &mut seat.network.endpoint(Side::A);
            for event in server.receive(seat.player, link, time).unwrap() {
                match event {
                    Event::Joined => {}
                    Event::Input(input) if input.tick < step => late += 1,
                    Event::Input(input) => {
                        let action = serde_json::from_slice(&input.bytes).unwrap();
                        received.entry(input.tick).or_default().push(action);
                    }
                    other => panic!("{other:?}"),
                }
            }
        }
        if (WAIT..WAIT + alone.len() as u64).contains(&step) {
            for action in received.remove(&step).unwrap_or_default() {
                arena.input(&action).unwrap();
            }
            arena.tick().unwrap();
            played.push(arena.world().hash().unwrap());
            let snapshot = arena.world().save().unwrap();
            match &mut encoder {
                Some(encoder) => {
                    encoder.push(snapshot).unwrap();
                }
                None => encoder = Some(Encoder::new(snapshot).unwrap()),
            }
            hashes.insert(arena.world().tick(), arena.world().hash().unwrap());
        }
        server.ticked(step, time);
        if let Some(encoder) = &encoder {
            for seat in &mut seats {
                let link = &mut seat.network.endpoint(Side::A);
                server.send_snapshot(seat.player, link, encoder).unwrap();
            }
        }

        // The clients' frames, half a tick later.
        let [player, watcher] = &mut seats;
        player.network.advance_to(time + TICK / 2);
        player.frame(&hashes, &mut script);
        watcher.network.advance_to(time + TICK / 2);
        watcher.frame(&hashes, &mut BTreeMap::new());
    }

    assert_eq!(server.players().count(), 2);
    assert_eq!(late, 0, "inputs that came after their tick");
    assert!(
        script.is_empty() && received.is_empty(),
        "every input played"
    );
    assert_eq!(played, alone, "the server plays the round as it does alone");
    let [player, watcher] = &seats;
    assert_eq!(player.client.pending(), 0);
    for seat in &seats {
        assert_eq!(seat.mismatches, 0);
    }
    // Every snapshot reaches the LAN, and about 98% the other link.
    assert_eq!(watcher.loaded, alone.len());
    assert!(player.loaded * 100 > alone.len() * 95, "{}", player.loaded);
    assert!(player.loaded < alone.len(), "nothing was lost");
    let rtt = player.client.clock().unwrap().round_trip();
    // The server answers at its tick and the client reads at its frame, which adds up to two
    // ticks, and each way has up to 5 ms of jitter.
    assert!((150_000..=160_000 + 2 * TICK).contains(&rtt), "{rtt}");
}
