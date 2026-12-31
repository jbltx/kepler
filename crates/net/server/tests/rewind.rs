//! Lag compensation over `kepler-netsim` at 150 ms there and back: a client fires at a target that
//! walks past, where its screen shows it, and the host judges the shot against what it saw.

use kepler_ecs::{Resource, Schedule, World};
use kepler_netsim::{Impairments, Network, Side};
use kepler_replay::{Game, Header, play};
use kepler_server::{Body, Config, Hits, Host, Judged, Note, Player, Shot, Time};
use kepler_wire::{Client, ClientEvent};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const TICK: Time = 16_667;
/// How many ticks ahead of the server the client sends its inputs: half of 150 ms there and back,
/// and a margin.
const LEAD: u64 = 8;
/// 300 ms: a shot comes from a client that draws 2 ticks behind its newest snapshot, which is
/// 75 ms old, for a tick 8 ahead of the server.
const LIMIT: u64 = 18;
/// How many ticks behind the newest snapshot the client draws, to draw between two.
const DRAWN: u64 = 2;
/// How far the target walks each tick: twice its radius, so a shot one tick off misses.
const SPEED: f32 = 1.0;
const RADIUS: f32 = 0.5;
/// The target walks along x, this far ahead of the shooter.
const AHEAD: f32 = 10.0;
const HEADER: Header = Header {
    build: 0,
    content: 0,
    scripts: 0,
    seed: 7,
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Target {
    x: f32,
    /// The tick that the host judged each shot at, and the body it hit.
    shots: Vec<(u64, Option<u64>)>,
}

impl Resource for Target {
    const NAME: &str = "test.target";
}

/// A shot from the origin, along z, toward where the target was drawn.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Fire {
    seen: u64,
    between: f32,
    x: f32,
    /// What the host judged: the tick, and the body hit. A client sends `None`.
    judged: Option<(u64, Option<u64>)>,
}

struct Gallery {
    world: World,
}

impl Gallery {
    fn new() -> Self {
        let mut world = World::new();
        world.set_resource(Target::default());
        Gallery { world }
    }

    fn target(&self) -> Target {
        self.world.resource::<Target>().clone()
    }
}

impl Game for Gallery {
    const NAME: &'static str = "gallery";
    type Input = Fire;
    type Error = String;

    fn input(&mut self, fire: &Fire) -> Result<(), String> {
        let judged = fire.judged.ok_or("a shot that nobody judged")?;
        self.world.resource_mut::<Target>().shots.push(judged);
        Ok(())
    }

    fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
        self.world.resource_mut::<Target>().x += SPEED;
        Schedule::new().tick(&mut self.world)
    }

    fn world(&self) -> &World {
        &self.world
    }

    fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }
}

/// The gallery's one body, and its one kind of shot.
struct Shots;

impl Hits<Gallery> for Shots {
    fn bodies(&self, game: &Gallery, bodies: &mut Vec<Body>) {
        bodies.push(Body {
            id: 1,
            centre: [game.target().x, 0.0, AHEAD],
            radius: RADIUS,
        });
    }

    fn shot(&self, fire: &Fire) -> Option<Shot> {
        Some(Shot {
            seen: fire.seen,
            between: fire.between,
            from: [fire.x, 0.0, 0.0],
            toward: [0.0, 0.0, 1.0],
            range: 2.0 * AHEAD,
        })
    }

    fn judged(&self, mut fire: Fire, judged: &Judged) -> Fire {
        fire.judged = Some((judged.tick, judged.hit.map(|hit| hit.id)));
        fire
    }
}

/// A game whose inputs are none of them shots.
struct Blind;

impl Hits<Gallery> for Blind {
    fn bodies(&self, _: &Gallery, _: &mut Vec<Body>) {}

    fn shot(&self, _: &Fire) -> Option<Shot> {
        None
    }

    fn judged(&self, _: Fire, _: &Judged) -> Fire {
        unreachable!("no shot to judge")
    }
}

/// How the host judges shots.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Judging {
    Off,
    Compensated,
    /// On, with a game that says no input is a shot.
    Blind,
}

/// Without compensation the host judges the shot against the target as it is now.
fn now(game: &Gallery, fire: &Fire) -> Fire {
    let x = game.target().x;
    let hit = ((fire.x - x).abs() <= RADIUS).then_some(1);
    Fire {
        judged: Some((game.world().tick(), hit)),
        ..fire.clone()
    }
}

/// A client may not judge its own shots.
fn unjudged(_: Player, fire: &Fire) -> bool {
    fire.judged.is_none()
}

/// What the client drew: the x of each snapshot it loaded.
struct Shooter {
    network: Network,
    player: Player,
    client: Client,
    game: Gallery,
    seen: BTreeMap<u64, f32>,
}

impl Shooter {
    /// Fires each tenth tick, while it `fires`, where it draws the target, or, if `stale`, names a tick a second old.
    fn frame(&mut self, stale: bool, fires: bool) -> bool {
        let now = self.network.now();
        let link = &mut self.network.endpoint(Side::B);
        for event in self.client.receive(link, now) {
            match event {
                ClientEvent::Welcome(_) => {}
                ClientEvent::Snapshot(rebuilt) => {
                    self.game.world_mut().load(rebuilt.snapshot()).unwrap();
                    self.seen.insert(rebuilt.tick(), self.game.target().x);
                    self.client.keep(link, rebuilt).unwrap();
                }
                _ => panic!("an unexpected event"),
            }
        }
        let (Some(clock), Some((&newest, _))) = (self.client.clock(), self.seen.last_key_value())
        else {
            return false;
        };
        let ahead = clock.server_tick(now) + LEAD;
        if !fires || newest < 30 || !ahead.is_multiple_of(10) {
            return false;
        }
        let seen = newest - DRAWN;
        let between = 0.5;
        let (Some(a), Some(b)) = (self.seen.get(&seen), self.seen.get(&(seen + 1))) else {
            return false;
        };
        let fire = Fire {
            seen: if stale { seen.saturating_sub(60) } else { seen },
            between,
            x: a + (b - a) * between,
            judged: None,
        };
        self.client
            .input(ahead, serde_json::to_vec(&fire).unwrap())
            .unwrap();
        self.client.send(link, now).unwrap();
        true
    }
}

/// Plays 300 ticks with one shooter over 150 ms. Returns the host's game, its replay, how many shots
/// the client fired, and the ticks they arrived for.
fn round(judging: Judging, stale: bool) -> (Gallery, kepler_replay::Replay<Fire>, usize, Vec<u64>) {
    let host = Host::with_rules(Gallery::new(), HEADER, Config::DEFAULT, unjudged).unwrap();
    let compensate = judging == Judging::Compensated;
    let mut host = match judging {
        Judging::Off => host,
        Judging::Compensated => host.compensate(Shots, LIMIT),
        Judging::Blind => host.compensate(Blind, LIMIT),
    };
    let link = Impairments {
        delay: 75_000,
        ..Impairments::NONE
    };
    let mut network = Network::symmetric(3, link);
    let player = host.connect();
    let mut client = Client::new();
    client.join(&mut network.endpoint(Side::B), 0).unwrap();
    let mut shooter = Shooter {
        network,
        player,
        client,
        game: Gallery::new(),
        seen: BTreeMap::new(),
    };
    let mut fired = 0;
    let mut ticks = vec![];
    let mut joined = false;
    for step in 0..300 {
        let time = step * TICK;
        shooter.network.advance_to(time);
        let link = &mut shooter.network.endpoint(Side::A);
        for note in host.receive(shooter.player, link, time).unwrap() {
            match note {
                Note::Joined => joined = true,
                Note::Queued { tick, at } => {
                    assert_eq!(tick, at, "on time");
                    ticks.push(tick);
                }
                other => panic!("{other:?}"),
            }
        }
        let refused = host.tick(time).unwrap();
        assert!(compensate || refused.len() == ticks.iter().filter(|&&t| t == step).count());
        assert!(
            !compensate || refused.is_empty(),
            "every shot is judged: {refused:?}"
        );
        if joined {
            host.send(shooter.player, link).unwrap();
        }
        shooter.network.advance_to(time + TICK / 2);
        fired += usize::from(shooter.frame(stale, step < 270));
    }
    let (replay, game) = host.finish().unwrap();
    (game, replay, fired, ticks)
}

#[test]
fn a_shot_hits_the_target_where_the_shooter_saw_it() {
    let (game, replay, fired, _) = round(Judging::Compensated, false);
    let shots = game.target().shots;
    assert!(fired >= 20, "{fired} shots");
    assert_eq!(shots.len(), fired, "each shot arrived and was judged");
    assert!(
        shots.iter().all(|(_, hit)| *hit == Some(1)),
        "every shot at the drawn target hits: {shots:?}"
    );
    for (timed, (at, _)) in replay.inputs.iter().zip(&shots) {
        let back = timed.tick - at;
        assert!(
            (DRAWN + 4..=LIMIT).contains(&back),
            "judged {back} ticks back, within the limit"
        );
    }
    // The replay holds the judged shots, so it plays again without the history.
    play(&replay, Gallery::new(), Gallery::new).unwrap();

    // Against the target as it is when the shot arrives, the same shots all miss.
    let mut later = Gallery::new();
    let mut inputs = replay.inputs.iter().peekable();
    let mut missed = 0;
    while let Some(timed) = inputs.peek() {
        if timed.tick == later.world().tick() {
            missed += usize::from(now(&later, &timed.input).judged.unwrap().1.is_none());
            inputs.next();
        } else {
            later.tick().unwrap();
        }
    }
    assert_eq!(missed, fired, "without lag compensation each shot misses");
}

#[test]
fn a_shot_older_than_the_limit_is_judged_at_the_limit() {
    let (game, replay, fired, _) = round(Judging::Compensated, true);
    let shots = game.target().shots;
    assert!(fired >= 20);
    assert_eq!(shots.len(), fired);
    for (timed, (at, hit)) in replay.inputs.iter().zip(&shots) {
        assert_eq!(timed.tick - at, LIMIT, "at the limit");
        assert_eq!(*hit, None, "the target walked on since");
    }
}

#[test]
fn a_host_without_compensation_refuses_the_unjudged_shots() {
    for judging in [Judging::Off, Judging::Blind] {
        let (game, _, fired, ticks) = round(judging, false);
        assert!(fired >= 20);
        assert_eq!(ticks.len(), fired, "each one arrived");
        assert_eq!(game.target().shots, [], "the game took none");
    }
    let host = Host::new(Gallery::new(), HEADER, Config::DEFAULT).unwrap();
    assert!(host.rewind().is_none(), "no history kept");
}

#[test]
fn the_rewind_leaves_the_state_and_its_hash_alone() {
    let host = Host::new(Gallery::new(), HEADER, Config::DEFAULT).unwrap();
    let mut host = host.compensate(Shots, LIMIT);
    for step in 0..100 {
        host.tick(step * TICK).unwrap();
    }
    let rewind = host.rewind().unwrap();
    assert_eq!(rewind.limit(), LIMIT);
    assert_eq!(
        rewind.ticks().collect::<Vec<_>>(),
        (100 - LIMIT..=100).collect::<Vec<_>>(),
        "the history stays bounded"
    );
    let before = host.game().world().hash().unwrap();
    let shot = Shot {
        seen: 95,
        between: 0.0,
        from: [95.0, 0.0, 0.0],
        toward: [0.0, 0.0, 1.0],
        range: 20.0,
    };
    let judged = rewind.cast(&shot).unwrap();
    assert_eq!(judged.hit.map(|hit| hit.id), Some(1));
    assert_eq!(host.game().world().hash().unwrap(), before);
    assert_eq!(host.game().target().x, 100.0, "the target is where it is");
}

#[test]
fn a_host_with_send_parts_moves_to_another_thread() {
    // A server runs its host on a thread of its own, with or without compensation.
    fn send<T: Send>(_: &T) {}
    let off = Host::new(Gallery::new(), HEADER, Config::DEFAULT).unwrap();
    let on = Host::new(Gallery::new(), HEADER, Config::DEFAULT)
        .unwrap()
        .compensate(Shots, LIMIT);
    send(&off);
    send(&on);
    let limit = std::thread::spawn(move || on.rewind().map(|rewind| rewind.limit()))
        .join()
        .unwrap();
    assert_eq!(limit, Some(LIMIT));
}
