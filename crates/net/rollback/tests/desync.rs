//! Peers that run different states find it, and their journals say where.

mod common;

use common::{Pad, Pair, Player};
use kepler_ecs::{Resource, Schedule, World};
use kepler_netsim::{Chance, Impairments, Network};
use kepler_replay::Game;
use kepler_rollback::{Config, Journal, Pads, Parting};
use serde::{Deserialize, Serialize};

/// The tick from which peer B's gusts differ.
const FROM: u64 = 37;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Line {
    position: i64,
    wind: i64,
    steps: [i64; 2],
}

impl Resource for Line {
    const NAME: &str = "test.line";
}

type System = fn(&mut Drift);

/// A walker on a line, pushed by the wind. Its system `gust` reads a value that isn't in the
/// state, and that a peer can have alone, as a clock or a setting of the machine would be.
struct Drift {
    world: World,
    gust: i64,
}

impl Drift {
    fn new(gust: i64) -> Self {
        let mut world = World::new();
        world.set_resource(Line::default());
        Drift { world, gust }
    }

    fn walk(&mut self) {
        let mut line = self.world.resource_mut::<Line>();
        line.position += line.steps[0] + line.steps[1];
    }

    fn gust(&mut self) {
        let gust = if self.world.tick() >= FROM {
            self.gust
        } else {
            1
        };
        self.world.resource_mut::<Line>().wind += gust;
    }

    fn drift(&mut self) {
        let mut line = self.world.resource_mut::<Line>();
        line.position += line.wind % 3;
    }
}

impl Game for Drift {
    const NAME: &'static str = "drift";
    type Input = ();
    type Error = String;

    fn input(&mut self, (): &()) -> Result<(), String> {
        Ok(())
    }

    fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
        self.tick_each(&mut |_, _| {})
    }

    fn world(&self) -> &World {
        &self.world
    }

    fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }
}

impl Pads for Drift {
    type Pad = Pad;

    fn pads(&mut self, pads: &[Pad]) {
        let mut line = self.world.resource_mut::<Line>();
        for (step, pad) in line.steps.iter_mut().zip(pads) {
            *step = i64::from(pad.walk[0]);
        }
    }

    fn tick_each(
        &mut self,
        after: &mut dyn FnMut(&'static str, &World),
    ) -> Result<(), kepler_ecs::Error> {
        let systems: [(&'static str, System); 3] = [
            ("walk", Self::walk),
            ("gust", Self::gust),
            ("drift", Self::drift),
        ];
        for (name, system) in systems {
            system(self);
            after(name, &self.world);
        }
        // Advances the tick.
        Schedule::new().tick(&mut self.world)
    }
}

fn pair(gusts: [i64; 2], systems: bool) -> Pair<Drift> {
    let impairments = Impairments {
        delay: 30_000,
        jitter: 10_000,
        loss: Chance::percent(10),
        ..Impairments::NONE
    };
    let config = Config {
        systems,
        ..Config::new(2, 0)
    };
    let network = Network::symmetric(5, impairments);
    Pair::new(network, gusts.map(Drift::new), config)
}

/// Runs frames until a peer finds a desync, at most `frames`. Returns the frame it was found in.
fn until_desync(pair: &mut Pair<Drift>, frames: u64) -> Option<u64> {
    let mut players = [Player::new(1), Player::new(2)];
    for frame in 0..frames {
        pair.frame([players[0].next(), players[1].next()], [false, false]);
        if pair.sessions.iter().any(|s| s.desync().is_some()) {
            return Some(frame);
        }
    }
    None
}

#[test]
fn a_desync_is_found_within_a_second_and_the_journals_name_the_system() {
    let mut pair = pair([1, 2], true);
    let found = until_desync(&mut pair, 600).expect("a desync");
    // One second of game time after the first tick that differs.
    assert!(found <= FROM + 60, "found at frame {found}");
    // The other peer finds it too, soon after.
    let mut players = [Player::new(3), Player::new(4)];
    for _ in 0..30 {
        if pair.sessions.iter().all(|s| s.desync().is_some()) {
            break;
        }
        pair.frame([players[0].next(), players[1].next()], [false, false]);
    }
    let [a, b] = &pair.sessions;
    let (desync_a, desync_b) = (a.desync().unwrap(), b.desync().unwrap());
    assert_eq!((desync_a.peer, desync_b.peer), (1, 0));
    assert_eq!(desync_a.tick, desync_b.tick);
    assert_eq!(
        (desync_a.mine, desync_a.theirs),
        (desync_b.theirs, desync_b.mine)
    );
    assert!(desync_a.tick >= FROM && desync_a.tick < FROM + 10 + 1);

    // Both journals go through JSON, as when they are saved.
    let save = |journal: &Journal| serde_json::to_vec(journal).unwrap();
    let load = |bytes: Vec<u8>| serde_json::from_slice::<Journal>(&bytes).unwrap();
    let (a, b) = (load(save(a.journal())), load(save(b.journal())));
    assert_eq!((a.me, b.me), (0, 1));
    assert_eq!(a.desync, Some(desync_a));
    assert!(a.ticks.len() as u64 > desync_a.tick);
    let parting = Parting::At {
        tick: FROM,
        pads: false,
        state: true,
        system: Some("gust".into()),
    };
    assert_eq!(a.compare(&b), parting);
    assert_eq!(b.compare(&a), parting);
    assert_eq!(a.compare(&a), Parting::Same(a.ticks.len() as u64));
}

#[test]
fn peers_that_agree_find_no_desync_and_check_often() {
    let mut pair = pair([1, 1], false);
    assert_eq!(until_desync(&mut pair, 300), None);
    pair.agree();
    for session in &pair.sessions {
        // Ticks 0, 10, … of the confirmed ones, less a few that were late or lost.
        let checked = session.stats().checked;
        assert!(checked >= 20, "{checked}");
        assert!(session.journal().ticks.iter().all(|t| t.systems.is_empty()));
    }
}

#[test]
fn without_checks_a_desync_goes_unseen_but_the_journals_still_differ() {
    let config = Config {
        check: 0,
        ..Config::new(2, 0)
    };
    let mut pair = Pair::new(
        Network::symmetric(5, Impairments::NONE),
        [1, 2].map(Drift::new),
        config,
    );
    assert_eq!(until_desync(&mut pair, 120), None);
    let [a, b] = &pair.sessions;
    let parting = a.journal().compare(b.journal());
    // The default `tick_each` isn't asked for: no system is named.
    assert_eq!(
        parting,
        Parting::At {
            tick: FROM,
            pads: false,
            state: true,
            system: None,
        }
    );
}

#[test]
fn journals_of_other_games_or_players_are_unlike() {
    let journal = |game: &str, players| Journal {
        game: game.into(),
        players,
        me: 0,
        desync: None,
        ticks: vec![],
    };
    let a = journal("drift", 2);
    assert!(matches!(
        a.compare(&journal("other", 2)),
        Parting::Unlike(_)
    ));
    assert!(matches!(
        a.compare(&journal("drift", 3)),
        Parting::Unlike(_)
    ));
    assert_eq!(a.compare(&journal("drift", 2)), Parting::Same(0));
}

/// A pair over a link that takes longer than the last hashes a datagram carries, with a check
/// every tick.
fn slow_pair(gusts: [i64; 2]) -> Pair<Drift> {
    let impairments = Impairments {
        delay: 100_000,
        ..Impairments::NONE
    };
    let config = Config {
        check: 1,
        ..Config::new(2, 0)
    };
    Pair::new(
        Network::symmetric(7, impairments),
        gusts.map(Drift::new),
        config,
    )
}

#[test]
fn hashes_that_come_late_are_still_compared() {
    let mut pair = slow_pair([1, 2]);
    let found = until_desync(&mut pair, 300).expect("a desync over a slow link");
    assert!(found <= FROM + 60, "found at frame {found}");
    let desync = pair.sessions.iter().find_map(|s| s.desync()).unwrap();
    assert_eq!(desync.tick, FROM);
}

#[test]
fn each_tick_is_counted_once_however_often_its_hash_comes() {
    for mut pair in [slow_pair([1, 1]), pair([1, 1], false)] {
        assert_eq!(until_desync(&mut pair, 300), None);
        for session in &pair.sessions {
            let checked = session.stats().checked;
            let confirmed = session.journal().ticks.len() as u64;
            let check = session.config().check;
            assert!(checked > 0);
            assert!(
                checked <= confirmed.div_ceil(check),
                "{checked} of {confirmed}"
            );
        }
    }
}
