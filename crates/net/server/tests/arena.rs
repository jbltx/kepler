//! Arena's won round on a host with 8 clients, each on its own simulated network. One plays the
//! round over 150 ms of lag with 2% loss. Five others try what a client must not do: bytes that
//! aren't an input, an input the rules don't allow, one the game refuses, one far too early. One
//! watches over a LAN, and the last joins in the middle of the round. The host must play the round
//! exactly as it plays alone, every client must end with the server's state, and the server's
//! replay must give its hashes again.

use kepler_arena::{Arena, DOCUMENTS, Input as Action, Setup};
use kepler_netsim::{Chance, Impairments, Network, Side};
use kepler_replay::{Game, Header, play};
use kepler_server::{Config, Host, Note, Player, Refused, Time};
use kepler_wire::{Client, ClientEvent};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[allow(dead_code)]
#[path = "../../../../games/arena/examples/arena_digest.rs"]
mod arena_digest;
use arena_digest::{ROUND_WON, Step, steps};

const TICK: Time = 16_667;
/// Ticks before the round starts, so that every client but the late one has joined.
const WAIT: u64 = 30;
/// How many ticks ahead of the server the player sends its inputs: 150 ms there and back is 9.
const LEAD: u64 = 12;
/// When the late client connects.
const LATE: u64 = WAIT + 200;
const HEADER: Header = Header {
    build: 0,
    content: 0,
    scripts: 0,
    seed: 7,
};

/// What a client does besides watching.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Role {
    /// Sends the round's inputs.
    Plays,
    Watches,
    /// Sends something that the host must refuse, now and then.
    Garbage,
    Forbidden,
    Unknown,
    Early,
}

struct Seat {
    role: Role,
    network: Network,
    player: Player,
    client: Client,
    arena: Arena,
    loaded: usize,
    mismatches: usize,
    sent: u64,
}

impl Seat {
    fn new(setup: &Arc<Setup>, host: &mut Host<Arena, Only>, role: Role, seed: u64) -> Self {
        let link = if role == Role::Watches {
            Impairments {
                delay: 300,
                ..Impairments::NONE
            }
        } else {
            Impairments {
                delay: 75_000,
                jitter: 5_000,
                loss: Chance::percent(2),
                duplicate: Chance::percent(1),
                reorder: Chance::percent(1),
                reorder_hold: 20_000,
                ..Impairments::NONE
            }
        };
        let mut network = Network::symmetric(seed, link);
        let player = host.connect();
        let mut client = Client::new();
        client
            .join(&mut network.endpoint(Side::B), 0)
            .expect("a hello");
        Seat {
            role,
            network,
            player,
            client,
            arena: Arena::new(setup, 7),
            loaded: 0,
            mismatches: 0,
            sent: 0,
        }
    }

    /// The client's frame: snapshots in, then its inputs out.
    fn frame(&mut self, hashes: &BTreeMap<u64, u64>, script: &mut BTreeMap<u64, Vec<Action>>) {
        let now = self.network.now();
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
        let ahead = clock.server_tick(now) + LEAD;
        let mut input = |bytes: Vec<u8>, tick: u64| {
            self.client.input(tick, bytes).unwrap();
            self.sent += 1;
        };
        // Once in 40 frames, during the round.
        let now_and_then = (WAIT..WAIT + 400).contains(&ahead) && ahead.is_multiple_of(40);
        match self.role {
            Role::Plays => {
                while let Some(entry) = script.first_entry().filter(|e| *e.key() + WAIT <= ahead) {
                    let (tick, actions) = entry.remove_entry();
                    for action in actions {
                        input(serde_json::to_vec(&action).unwrap(), tick + WAIT);
                    }
                }
            }
            Role::Watches => {}
            _ if !now_and_then => {}
            Role::Garbage => input(b"{\"Teleport\":[0,0]}".to_vec(), ahead),
            Role::Forbidden => input(serde_json::to_vec(&Action::Restart).unwrap(), ahead),
            Role::Unknown => {
                input(
                    serde_json::to_vec(&Action::Press("Dance".into())).unwrap(),
                    ahead,
                );
            }
            Role::Early => input(serde_json::to_vec(&Action::Restart).unwrap(), ahead + 500),
        }
        self.client.send(link, now).unwrap();
    }
}

/// Only player 0 drives the hero. The others may press, which the game then checks.
type Only = fn(Player, &Action) -> bool;

fn only(player: Player, input: &Action) -> bool {
    player == Player(0) || matches!(input, Action::Press(_))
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
fn eight_clients_end_the_round_with_the_servers_state() {
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    // The round alone, after `WAIT` ticks with no input.
    let mut alone = Arena::new(&setup, 7);
    let mut expected = vec![];
    let mut script = script(&setup);
    let round = script.keys().last().copied().unwrap() + 120;
    {
        let mut script = script.clone();
        for tick in 0..WAIT + round {
            if let Some(actions) = tick.checked_sub(WAIT).and_then(|t| script.remove(&t)) {
                actions.iter().for_each(|a| alone.input(a).unwrap());
            }
            alone.tick().unwrap();
            expected.push(alone.world().hash().unwrap());
        }
    }
    let inputs = script.values().map(Vec::len).sum::<usize>();
    assert!(inputs > 3, "a round with inputs");

    let config = Config {
        tick_micros: TICK as u32,
        ..Config::DEFAULT
    };
    let mut host = Host::with_rules(Arena::new(&setup, 7), HEADER, config, only as Only).unwrap();
    let roles = [
        Role::Plays,
        Role::Garbage,
        Role::Forbidden,
        Role::Unknown,
        Role::Early,
        Role::Watches,
        Role::Watches,
    ];
    let mut seats: Vec<Seat> = (0..)
        .zip(roles)
        .map(|(seed, role)| Seat::new(&setup, &mut host, role, seed))
        .collect();
    let mut hashes = BTreeMap::from([(0, host.game().world().hash().unwrap())]);
    let mut refused: BTreeMap<Role, Vec<Refused>> = BTreeMap::new();
    let mut late_inputs = 0;
    let mut joined = 0;
    let end = WAIT + round;
    // The host's own work at each tick, without the clients'.
    let mut busy = Duration::ZERO;
    let mut slowest = Duration::ZERO;

    for step in 0..end + 30 {
        let time = step * TICK;
        let started = Instant::now();
        if step == LATE {
            let seed = seats.len() as u64;
            seats.push(Seat::new(&setup, &mut host, Role::Watches, seed));
        }
        for seat in &mut seats {
            seat.network.advance_to(time);
            let link = &mut seat.network.endpoint(Side::A);
            for note in host.receive(seat.player, link, time).unwrap() {
                match note {
                    Note::Joined => joined += 1,
                    Note::Queued { tick, at } if at > tick => late_inputs += 1,
                    Note::Queued { .. } => {}
                    Note::Input { refused: why, .. } => {
                        refused.entry(seat.role).or_default().push(why);
                    }
                    other => panic!("{other:?}"),
                }
            }
        }
        if step < end {
            for (player, note) in host.tick(time).unwrap() {
                let Note::Input { refused: why, .. } = note else {
                    panic!("{note:?}")
                };
                let seat = seats.iter().find(|s| s.player == player).unwrap();
                refused.entry(seat.role).or_default().push(why);
            }
            let world = host.game().world();
            hashes.insert(world.tick(), world.hash().unwrap());
        }
        let players: Vec<Player> = host.players().collect();
        for seat in seats.iter_mut().filter(|s| players.contains(&s.player)) {
            let link = &mut seat.network.endpoint(Side::A);
            host.send(seat.player, link).unwrap();
        }
        let spent = started.elapsed();
        if step < end {
            busy += spent;
            slowest = slowest.max(spent);
        }
        for seat in &mut seats {
            seat.network.advance_to(time + TICK / 2);
            seat.frame(&hashes, &mut script);
        }
    }

    let average = busy / end as u32;
    println!("the host's tick: {average:?} on average, {slowest:?} at most");
    // A busy machine makes one tick slow, not the average.
    assert!(average < Duration::from_micros(TICK), "{average:?}");
    assert_eq!(joined, 8);
    assert_eq!(host.players().count(), 8);
    assert_eq!(late_inputs, 0, "inputs that came after their tick");
    assert!(script.is_empty(), "every input sent");
    let last = host.game().world().hash().unwrap();
    for seat in &seats {
        assert_eq!(seat.mismatches, 0, "{:?}", seat.role);
        assert_eq!(seat.arena.world().hash().unwrap(), last, "{:?}", seat.role);
        assert_eq!(seat.client.pending(), 0, "{:?}", seat.role);
    }
    // The late client caught up from a whole snapshot, and the LAN lost nothing.
    let late = seats.last().unwrap();
    assert!(late.loaded > 0 && late.loaded < (end - LATE) as usize + 30);
    // It joins at tick 1, so its first snapshot is that of tick 2.
    assert_eq!(seats[5].loaded, end as usize - 1);

    // Each client that misbehaves got what it sent refused, for the reason that fits.
    for (role, fits) in [
        (
            Role::Garbage,
            matches!(refused[&Role::Garbage][0], Refused::NotAnInput(_)),
        ),
        (
            Role::Forbidden,
            refused[&Role::Forbidden][0] == Refused::NotAllowed,
        ),
        (
            Role::Unknown,
            matches!(&refused[&Role::Unknown][0], Refused::Game(why) if why.contains("Dance")),
        ),
        (
            Role::Early,
            matches!(refused[&Role::Early][0], Refused::TooEarly { .. }),
        ),
    ] {
        let seat = seats.iter().find(|s| s.role == role).unwrap();
        assert!(fits, "{role:?}: {:?}", refused[&role]);
        assert_eq!(refused[&role].len() as u64, seat.sent, "{role:?}");
        assert!(seat.sent >= 8, "{role:?} sent {}", seat.sent);
    }
    assert_eq!(refused.len(), 4, "{refused:?}");

    // The host played the round as it plays alone, and its replay gives the same hashes.
    let (replay, _) = host.finish().unwrap();

    let played: Vec<u64> = hashes.range(1..).map(|(_, hash)| *hash).collect();
    assert!(
        played == expected,
        "the host plays the round as it does alone"
    );
    assert_eq!(replay.hashes.len(), expected.len() + 1);
    assert_eq!(replay.inputs.len(), inputs);
    play(&replay, Arena::new(&setup, 7), || Arena::new(&setup, 7)).unwrap();
}
