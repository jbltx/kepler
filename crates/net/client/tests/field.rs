//! A project of no game over the net, through `kepler-runtime`: the neutral project in
//! `tests/field`, with UGAS, physics and a region. Player 0 controls a ball whose abilities its input
//! actions activate. Bodies fall, and some cross the region on their way down.
//!
//! The twins of these tests over the test game (`tests/round.rs` here, and those of `kepler-wire`,
//! `kepler-server` and `kepler-delta`) prove the net itself. These prove that a runtime's world goes
//! over it whole: abilities, cooldowns, region effects and moving bodies reach each client with the
//! server's hash, under lag and loss, and a predicted ability that the server refuses leaves no
//! trace.

use std::collections::BTreeMap;
use std::path::Path;

use kepler_client::{Config, Event, Predictor};
use kepler_delta::{Decoder, Encoder};
use kepler_netsim::{Chance, Impairments, Network, Side};
use kepler_physics::Physics;
use kepler_project::Project;
use kepler_replay::{Game, play};
use kepler_runtime::{Actions, Runtime, Seats, Taker};
use kepler_server::{Host, Note, Player, Refused, Rules, Time};
use kepler_ugas::{AttributeId, TagId};
use kepler_wire::{Client, ClientEvent};

const SEED: u64 = 7;
/// 60 ticks a second.
const TICK: Time = 16_667;
/// The ticks of the round: the last body lands after about 5 s.
const ROUND: u64 = 330;
/// The bodies that cross the region, each at another time.
const CROSSING: [&str; 3] = ["quick", "back", "slow"];
/// How many ticks ahead of the server a client that only sends inputs sends them: 150 ms there and
/// back is 9.
const LEAD: u64 = 12;

fn project() -> Project {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/field");
    kepler_project::load(&folder).unwrap_or_else(|problems| panic!("{problems:#?}"))
}

/// The project has no block: no script to give.
fn start(project: &Project) -> Runtime {
    Runtime::new(project, BTreeMap::new(), SEED).unwrap()
}

fn press(action: &str) -> Actions {
    Actions {
        player: 0,
        values: BTreeMap::from([(action.to_owned(), 1.0)]),
    }
}

/// The pilot's round, by the tick of the round: a press of `Zap` each second, and one more while it
/// cools down, which UGAS refuses.
fn script() -> BTreeMap<u64, Vec<Actions>> {
    let mut script: BTreeMap<u64, Vec<Actions>> = (0..5)
        .map(|second| (10 + 60 * second, vec![press("Zap")]))
        .collect();
    script.insert(80, vec![press("Zap")]);
    script
}

/// The zaps that the script's presses give: all but the one in the cooldown.
const ZAPS: f64 = 5.0;

fn lossy() -> Impairments {
    Impairments {
        delay: 75_000,
        jitter: 5_000,
        loss: Chance::percent(2),
        duplicate: Chance::percent(1),
        reorder: Chance::percent(1),
        reorder_hold: 20_000,
        ..Impairments::NONE
    }
}

fn lan() -> Impairments {
    Impairments {
        delay: 300,
        ..Impairments::NONE
    }
}

/// The project's roles, in the order the players join: the first pilots, the others watch.
struct Roles(Seats);

impl Roles {
    fn new(project: &Project, players: u32) -> Self {
        let mut seats = Seats::new(project);
        for _ in 0..players {
            seats.join(Taker::Person);
        }
        Roles(seats)
    }
}

impl Rules<Actions> for Roles {
    fn allows(&self, player: Player, input: &Actions) -> bool {
        self.0.allows(player.0, input)
    }
}

fn attribute(runtime: &Runtime, instance: &str, name: &str) -> f64 {
    let entity = runtime.entity(instance).unwrap();
    let view = kepler_ugas::view(runtime.world(), entity).unwrap();
    view.current(AttributeId::of(name)).unwrap()
}

fn cooling(runtime: &Runtime) -> bool {
    let entity = runtime.entity("ball").unwrap();
    let view = kepler_ugas::view(runtime.world(), entity).unwrap();
    view.all_tag_count(TagId::of("Cooldown.Zap")) > 0
}

fn height(runtime: &Runtime, instance: &str) -> f32 {
    let physics = runtime.world().part::<Physics>(Physics::NAME);
    let entity = runtime.entity(instance).unwrap();
    physics.transform(entity).unwrap().position.y
}

/// What the round did to the world, tick by tick: the state that must go over the net.
#[derive(Debug, Default)]
struct Seen {
    /// The ticks at which each crossing body was in the region.
    warm: BTreeMap<&'static str, usize>,
    /// The ticks at which the ball cooled down.
    cooling: usize,
}

impl Seen {
    fn see(&mut self, runtime: &Runtime) {
        for body in CROSSING {
            if attribute(runtime, body, "Speed") == 2.0 {
                *self.warm.entry(body).or_default() += 1;
            }
        }
        self.cooling += usize::from(cooling(runtime));
    }

    /// The round did what the project says, and the world at its end shows it.
    fn check(&self, end: &Runtime) {
        for body in CROSSING {
            let ticks = self.warm.get(body).copied().unwrap_or(0);
            assert!(ticks > 10, "{body} was in the region for {ticks} ticks");
            assert_eq!(attribute(end, body, "Speed"), 1.0, "{body} left it");
        }
        assert!(self.cooling > 100, "{} ticks of cooldown", self.cooling);
        assert_eq!(attribute(end, "ball", "Zaps"), ZAPS);
        assert_eq!(attribute(end, "ball", "Energy"), 100.0 - ZAPS);
        assert_eq!(attribute(end, "ball", "Boosts"), 0.0);
        // On the floor, whose top is at -80.
        let rest = height(end, "ball");
        assert!((rest + 79.5).abs() < 0.05, "the ball rests at {rest}");
    }
}

/// The round alone, after `wait` ticks with no input: the hash after each tick, from tick 1.
fn alone(project: &Project, wait: u64, end: u64) -> (Vec<u64>, Runtime) {
    let script = script();
    let mut runtime = start(project);
    let mut seen = Seen::default();
    let mut hashes = vec![];
    for tick in 0..end {
        if let Some(actions) = tick.checked_sub(wait).and_then(|t| script.get(&t)) {
            actions.iter().for_each(|a| runtime.input(a).unwrap());
        }
        runtime.tick().unwrap();
        hashes.push(runtime.world().hash().unwrap());
        seen.see(&runtime);
    }
    assert!(runtime.take_failures().is_empty());
    seen.check(&runtime);
    (hashes, runtime)
}

// --- Deltas, as `kepler-delta`'s `tests/round.rs` sends the test game's.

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

    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

/// A client of deltas: one way down and up in ticks, and the chance in percent that a message is
/// lost.
struct Receiver {
    down: u64,
    up: u64,
    loss: u64,
    runtime: Runtime,
    decoder: Decoder,
    acked: Option<u64>,
    downs: Vec<(u64, Vec<u8>)>,
    ups: Vec<(u64, u64)>,
    random: SplitMix,
    sizes: Vec<usize>,
    loaded: usize,
    mismatches: usize,
    seen: Seen,
}

impl Receiver {
    fn new(project: &Project, (down, up, loss): (u64, u64, u64), seed: u64) -> Self {
        Receiver {
            down,
            up,
            loss,
            runtime: start(project),
            decoder: Decoder::new(),
            acked: None,
            downs: vec![],
            ups: vec![],
            random: SplitMix(seed),
            sizes: vec![],
            loaded: 0,
            mismatches: 0,
            seen: Seen::default(),
        }
    }

    fn tick(&mut self, now: u64, encoder: &Encoder, hashes: &BTreeMap<u64, u64>) {
        while self.ups.first().is_some_and(|(at, _)| *at <= now) {
            let (_, ack) = self.ups.remove(0);
            self.acked = self.acked.max(Some(ack));
        }
        let packet = encoder.encode(self.acked);
        self.sizes.push(packet.len());
        if !self.random.chance(self.loss) {
            self.downs.push((now + self.down, packet));
        }
        while self.downs.first().is_some_and(|(at, _)| *at <= now) {
            let (_, packet) = self.downs.remove(0);
            let rebuilt = self.decoder.decode(&packet).expect("a packet that arrived");
            self.runtime
                .world_mut()
                .load(rebuilt.snapshot())
                .expect("the server's bytes");
            if hashes.get(&rebuilt.tick()) != Some(&self.runtime.world().hash().unwrap()) {
                self.mismatches += 1;
            }
            self.seen.see(&self.runtime);
            self.loaded += 1;
            let ack = self.decoder.keep(rebuilt);
            if !self.random.chance(self.loss) {
                self.ups.push((now + self.up, ack));
            }
        }
    }
}

#[test]
fn deltas_of_abilities_bodies_and_regions_arrive_with_the_servers_hashes() {
    let project = project();
    // The LAN, and 150 ms there and back with 2% loss.
    let links = [(0, 1, 0), (4, 5, 2)];
    let mut receivers: Vec<Receiver> = (0..)
        .zip(links)
        .map(|(seed, link)| Receiver::new(&project, link, seed))
        .collect();
    let script = script();
    let mut server = start(&project);
    let mut encoder = Encoder::new(server.world().save().unwrap()).unwrap();
    let mut hashes = BTreeMap::from([(0, server.world().hash().unwrap())]);
    let mut snapshot_bytes = 0;
    for tick in 0..ROUND {
        for action in script.get(&tick).into_iter().flatten() {
            server.input(action).unwrap();
        }
        server.tick().unwrap();
        let snapshot = server.world().save().unwrap();
        snapshot_bytes += snapshot.len();
        let at = encoder.push(snapshot).unwrap();
        hashes.insert(at, server.world().hash().unwrap());
        for receiver in &mut receivers {
            receiver.tick(at, &encoder, &hashes);
        }
    }
    let snapshot = snapshot_bytes / ROUND as usize;
    let [lan, lossy] = &receivers[..] else {
        unreachable!()
    };
    for (name, receiver) in [("LAN", lan), ("lossy", lossy)] {
        let mean = receiver.sizes.iter().sum::<usize>() / receiver.sizes.len();
        println!(
            "{name}: {} loaded of {ROUND}, a delta of {mean} bytes on average, a snapshot of \
             {snapshot}",
            receiver.loaded
        );
        assert_eq!(receiver.mismatches, 0, "{name}");
        assert!(mean * 4 < snapshot, "{name}: {mean} against {snapshot}");
        // What the client loaded went through every step of the round.
        receiver.seen.check(&receiver.runtime);
    }
    assert_eq!(lan.loaded, ROUND as usize);
    assert!(lossy.loaded * 100 > ROUND as usize * 95, "{}", lossy.loaded);
    assert!(lossy.loaded < ROUND as usize, "nothing was lost");
}

// --- A host with many clients, as `kepler-server`'s `tests/round.rs` has for the test game.

/// What a client does besides watching.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Role {
    /// Pilots the ball: sends the round's inputs.
    Plays,
    Watches,
    /// Sends bytes that aren't actions, now and then.
    Garbage,
    /// Presses `Zap`, which its role may not send.
    Forbidden,
    /// Sends an input as player 0.
    Impostor,
    /// Sends a press far too early.
    Early,
}

struct Seat {
    role: Role,
    network: Network,
    player: Player,
    client: Client,
    runtime: Runtime,
    loaded: usize,
    mismatches: usize,
    sent: u64,
}

impl Seat {
    fn new(project: &Project, host: &mut Host<Runtime, Roles>, role: Role, seed: u64) -> Self {
        let link = if role == Role::Watches {
            lan()
        } else {
            lossy()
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
            runtime: start(project),
            loaded: 0,
            mismatches: 0,
            sent: 0,
        }
    }

    /// The client's frame: snapshots in, then its inputs out.
    fn frame(&mut self, hashes: &BTreeMap<u64, u64>, script: &mut BTreeMap<u64, Vec<Actions>>) {
        let now = self.network.now();
        let link = &mut self.network.endpoint(Side::B);
        for event in self.client.receive(link, now) {
            match event {
                ClientEvent::Welcome(_) => {}
                ClientEvent::Snapshot(rebuilt) => {
                    self.runtime
                        .world_mut()
                        .load(rebuilt.snapshot())
                        .expect("the server's bytes");
                    let hash = self.runtime.world().hash().unwrap();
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
        let mine = self.player.0;
        let mut input = |bytes: Vec<u8>, tick: u64| {
            self.client.input(tick, bytes).unwrap();
            self.sent += 1;
        };
        let json = |actions: &Actions| serde_json::to_vec(actions).unwrap();
        // Once in 40 frames, during the round.
        let now_and_then = (WAIT..WAIT + ROUND).contains(&ahead) && ahead.is_multiple_of(40);
        match self.role {
            Role::Plays => {
                while let Some(entry) = script.first_entry().filter(|e| *e.key() + WAIT <= ahead) {
                    let (tick, actions) = entry.remove_entry();
                    for action in actions {
                        input(json(&action), tick + WAIT);
                    }
                }
            }
            Role::Watches => {}
            _ if !now_and_then => {}
            Role::Garbage => input(b"{\"player\":\"me\"}".to_vec(), ahead),
            Role::Forbidden => {
                let zap = Actions {
                    player: mine,
                    ..press("Zap")
                };
                input(json(&zap), ahead);
            }
            // Nothing that its role refuses: only that the input isn't its own.
            Role::Impostor => {
                let nothing = Actions {
                    player: 0,
                    values: BTreeMap::new(),
                };
                input(json(&nothing), ahead);
            }
            Role::Early => {
                let nothing = Actions {
                    player: mine,
                    values: BTreeMap::new(),
                };
                input(json(&nothing), ahead + 500);
            }
        }
        self.client.send(link, now).unwrap();
    }
}

/// Server ticks before the round starts, so that every client but the late one has joined.
const WAIT: u64 = 30;
/// When the late client connects.
const LATE: u64 = WAIT + 200;

#[test]
fn eight_clients_end_the_round_with_the_servers_abilities_bodies_and_regions() {
    let project = project();
    let end = WAIT + ROUND;
    let (expected, _) = alone(&project, WAIT, end);
    let mut script = script();
    let inputs = script.values().map(Vec::len).sum::<usize>();

    let config = kepler_server::Config {
        tick_micros: TICK as u32,
        ..kepler_server::Config::DEFAULT
    };
    let first = start(&project);
    let header = first.header();
    let mut host = Host::with_rules(first, header, config, Roles::new(&project, 8)).unwrap();
    let roles = [
        Role::Plays,
        Role::Garbage,
        Role::Forbidden,
        Role::Impostor,
        Role::Early,
        Role::Watches,
        Role::Watches,
    ];
    let mut seats: Vec<Seat> = (0..)
        .zip(roles)
        .map(|(seed, role)| Seat::new(&project, &mut host, role, seed))
        .collect();
    let mut hashes = BTreeMap::from([(0, host.game().world().hash().unwrap())]);
    let mut refused: BTreeMap<Role, Vec<Refused>> = BTreeMap::new();
    let mut late_inputs = 0;
    let mut joined = 0;
    let mut seen = Seen::default();

    for step in 0..end + 30 {
        let time = step * TICK;
        if step == LATE {
            let seed = seats.len() as u64;
            seats.push(Seat::new(&project, &mut host, Role::Watches, seed));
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
            seen.see(host.game());
        }
        let players: Vec<Player> = host.players().collect();
        for seat in seats.iter_mut().filter(|s| players.contains(&s.player)) {
            let link = &mut seat.network.endpoint(Side::A);
            host.send(seat.player, link).unwrap();
        }
        for seat in &mut seats {
            seat.network.advance_to(time + TICK / 2);
            seat.frame(&hashes, &mut script);
        }
    }

    assert_eq!(joined, 8);
    assert_eq!(late_inputs, 0, "inputs that came after their tick");
    assert!(script.is_empty(), "every input sent");
    seen.check(host.game());
    let last = host.game().world().hash().unwrap();
    for seat in &seats {
        assert_eq!(seat.mismatches, 0, "{:?}", seat.role);
        assert_eq!(
            seat.runtime.world().hash().unwrap(),
            last,
            "{:?}",
            seat.role
        );
        assert_eq!(seat.client.pending(), 0, "{:?}", seat.role);
    }
    // The late client caught up from a whole snapshot, and the LAN lost nothing.
    let late = seats.last().unwrap();
    assert!(late.loaded > 0 && late.loaded < (end - LATE) as usize + 30);
    seen.check(&late.runtime);
    assert_eq!(seats[5].loaded, end as usize - 1);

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
            Role::Impostor,
            refused[&Role::Impostor][0] == Refused::NotAllowed,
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
    let played: Vec<u64> = hashes.range(1..=end).map(|(_, hash)| *hash).collect();
    assert!(played == expected, "the host plays the round as alone");
    assert_eq!(replay.inputs.len(), inputs);
    play(&replay, start(&project), || start(&project)).unwrap();
}

// --- Prediction, as `tests/round.rs` has it for the test game.

/// When the pilot presses `Boost`, which the server refuses, in ticks of the round.
const TRIES: [u64; 3] = [100, 180, 260];
/// Ticks before the round starts, so that both clients joined and have a snapshot.
const PREDICTED_WAIT: u64 = 60;

struct Predicting {
    network: Network,
    player: Player,
    predictor: Predictor<Runtime>,
    events: Vec<Event>,
    /// The ticks at which the prediction held a boost.
    boosted: usize,
}

fn corrections(seat: &Predicting) -> usize {
    seat.events
        .iter()
        .filter(|e| matches!(e, Event::Corrected { .. }))
        .count()
}

#[test]
fn a_predicted_ability_that_the_server_refuses_leaves_no_trace() {
    let project = project();
    let wait = PREDICTED_WAIT;
    let end = wait + ROUND;
    let (alone, _) = alone(&project, wait, end);
    let mut script = script();

    let first = start(&project);
    let header = first.header();
    let config = kepler_server::Config {
        tick_micros: TICK as u32,
        ..kepler_server::Config::DEFAULT
    };
    let mut host = Host::with_rules(first, header, config, Roles::new(&project, 2)).unwrap();
    let mut seats: Vec<Predicting> = (0..2)
        .map(|seed| {
            let mut network = Network::symmetric(seed, lossy());
            let player = host.connect();
            let mut predictor = Predictor::new(start(&project), Config::DEFAULT);
            predictor
                .join(&mut network.endpoint(Side::B), 0)
                .expect("a hello");
            Predicting {
                network,
                player,
                predictor,
                events: vec![],
                boosted: 0,
            }
        })
        .collect();
    let mut hashes = BTreeMap::new();
    let mut late = 0;
    let mut refused = 0;
    let mut tries = TRIES.iter().map(|t| t + wait).peekable();

    for step in 0..end + 60 {
        let time = step * TICK;
        for seat in &mut seats {
            seat.network.advance_to(time);
            let link = &mut seat.network.endpoint(Side::A);
            for note in host.receive(seat.player, link, time).unwrap() {
                match note {
                    Note::Queued { tick, at } if at > tick => late += 1,
                    Note::Input {
                        refused: Refused::NotAllowed,
                        ..
                    } => refused += 1,
                    Note::Joined | Note::Queued { .. } => {}
                    other => panic!("{other:?}"),
                }
            }
        }
        if step < end {
            host.tick(time).unwrap();
            let world = host.game().world();
            hashes.insert(world.tick(), world.hash().unwrap());
        }
        for seat in &mut seats {
            if host.players().any(|p| p == seat.player) {
                host.send(seat.player, &mut seat.network.endpoint(Side::A))
                    .unwrap();
            }
        }

        for (i, seat) in seats.iter_mut().enumerate() {
            let now = time + TICK / 2;
            seat.network.advance_to(now);
            let link = &mut seat.network.endpoint(Side::B);
            let predictor = &mut seat.predictor;
            let ahead = predictor.tick();
            seat.events.extend(predictor.receive(link, now).unwrap());
            // A correction runs the ticks again at once: the client never goes back in time.
            if predictor.confirmed().is_some_and(|tick| tick <= ahead) {
                assert_eq!(predictor.tick(), ahead, "client {i} went back");
            }
            if i == 0 && predictor.confirmed().is_some() {
                let tick = predictor.tick();
                while let Some(entry) = script.first_entry().filter(|e| *e.key() + wait <= tick) {
                    for action in entry.remove() {
                        predictor.input(action).unwrap();
                    }
                }
                if tries.next_if(|t| *t <= tick).is_some() {
                    predictor.input(press("Boost")).unwrap();
                }
            }
            predictor.advance(now).unwrap();
            predictor.send(link, now).unwrap();
            let game = predictor.game();
            seat.boosted += usize::from(attribute(game, "ball", "Boosts") > 0.0);
        }
    }
    host.finish().unwrap();

    // The server refused every boost: it played the round as it plays alone.
    let server: Vec<u64> = hashes.range(1..=end).map(|(_, h)| *h).collect();
    assert!(server == alone, "the server plays the round as alone");
    assert_eq!(late, 0, "inputs that came after their tick");
    assert_eq!(refused, TRIES.len());

    for (i, seat) in seats.iter().enumerate() {
        let predictor = &seat.predictor;
        // Each client ends with the server's state at its last tick.
        assert_eq!(predictor.confirmed(), Some(end), "client {i}");
        assert_eq!(predictor.wire().pending(), 0, "client {i}");
        assert!(predictor.tick() > end, "client {i}");
        assert_eq!(attribute(predictor.game(), "ball", "Boosts"), 0.0);
    }
    let player = &seats[0];
    let wrong = corrections(player);
    let right = player
        .events
        .iter()
        .filter(|e| matches!(e, Event::Confirmed { .. }))
        .count();
    println!(
        "{right} confirmed, {wrong} corrected; a boost was predicted for {} ticks",
        player.boosted
    );
    // The player predicted each boost, for about the round trip, and was wrong only then.
    assert!(player.boosted >= TRIES.len() * 5, "{}", player.boosted);
    assert!(player.boosted <= TRIES.len() * 30, "{}", player.boosted);
    assert!(
        (TRIES.len()..=2 * TRIES.len()).contains(&wrong),
        "{wrong} corrections"
    );
    assert!(right > 300, "{right} snapshots confirmed");
    // The watcher can't predict the pilot's zaps, and is corrected after them.
    assert_eq!(seats[1].boosted, 0);
    assert!(corrections(&seats[1]) >= script_len());
}

/// The presses of the script.
fn script_len() -> usize {
    script().values().map(Vec::len).sum()
}
