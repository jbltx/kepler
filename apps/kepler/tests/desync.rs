//! Two peers of a rollback session, one of which runs a system that reads a value of its own.
//! They find the desync, save their journals, and `kepler replay compare` names the system.

use std::{fs, path::PathBuf, process::Command};

use kepler_ecs::{Resource, Schedule, World};
use kepler_netsim::{Chance, Impairments, Network, Side};
use kepler_replay::Game;
use kepler_rollback::{Config, Entry, Journal, Pads, Session};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The tick from which peer B's gusts differ.
const FROM: u64 = 50;

/// Microseconds of one tick at 60 ticks a second.
const TICK: u64 = 16_667;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Line {
    position: i64,
    wind: i64,
    step: i64,
}

impl Resource for Line {
    const NAME: &str = "test.line";
}

/// A walker pushed by the wind. The system `gust` reads `gust`, which isn't in the state.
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
    type Pad = i8;

    fn pads(&mut self, pads: &[i8]) {
        self.world.resource_mut::<Line>().step = pads.iter().map(|p| i64::from(*p)).sum();
    }

    fn tick_each(
        &mut self,
        after: &mut dyn FnMut(&'static str, &World),
    ) -> Result<(), kepler_ecs::Error> {
        {
            let mut line = self.world.resource_mut::<Line>();
            line.position += line.step;
        }
        after("walk", &self.world);
        let gust = if self.world.tick() >= FROM {
            self.gust
        } else {
            1
        };
        self.world.resource_mut::<Line>().wind += gust;
        after("gust", &self.world);
        {
            let mut line = self.world.resource_mut::<Line>();
            line.position += line.wind % 3;
        }
        after("drift", &self.world);
        Schedule::new().tick(&mut self.world)
    }
}

fn kepler(args: &[&str]) -> (i32, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(args)
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.is_empty(), "{stderr}");
    (
        output.status.code().unwrap(),
        String::from_utf8(output.stdout).unwrap(),
    )
}

#[test]
fn peers_find_a_desync_within_a_second_and_compare_names_the_system() {
    let impairments = Impairments {
        delay: 40_000,
        jitter: 8_000,
        loss: Chance::percent(5),
        ..Impairments::NONE
    };
    let mut network = Network::symmetric(9, impairments);
    let config = Config {
        systems: true,
        ..Config::new(2, 0)
    };
    let mut sessions = [(0, 1), (1, 2)]
        .map(|(me, gust)| Session::new(Drift::new(gust), Config { me, ..config }).unwrap());
    let sides = [Side::A, Side::B];
    let mut found = [None, None];
    for frame in 0..600u64 {
        network.advance_to(frame * TICK);
        for me in 0..2 {
            let link = &mut network.endpoint(sides[me]);
            let session = &mut sessions[me];
            session.receive(1 - me, link);
            session.input(if (frame / 20 + me as u64).is_multiple_of(2) {
                1
            } else {
                -1
            });
            if let Some(desync) = session.advance().unwrap().desync {
                assert!(found[me].is_none(), "a desync is said once");
                found[me] = Some((frame, desync));
            }
            session.send(1 - me, link).unwrap();
        }
        if found.iter().all(Option::is_some) {
            break;
        }
    }
    for (frame, desync) in found.map(|f| f.expect("both peers find it")) {
        assert!(frame < FROM + 60, "found at frame {frame}");
        assert!(desync.tick >= FROM);
    }

    let folder =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("desync-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let paths = ["a.journal", "b.journal"].map(|name| folder.join(name));
    for (session, path) in sessions.iter().zip(&paths) {
        fs::write(path, serde_json::to_vec(session.journal()).unwrap()).unwrap();
    }
    let [a, b] = paths.each_ref().map(|p| p.to_str().unwrap());

    let (code, text) = kepler(&["replay", "compare", a, b]);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains(&format!(
            "first difference at tick {FROM}, after the system `gust`"
        )),
        "{text}"
    );
    assert!(
        text.contains("a, player 0, found a desync with player 1"),
        "{text}"
    );

    let (code, json) = kepler(&["replay", "compare", a, b, "--json"]);
    assert_eq!(code, 1);
    let json: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["differs"]["system"], "gust");
    assert_eq!(json["differs"]["tick"], FROM);
    assert_eq!(json["differs"]["pads"], false);

    let (code, text) = kepler(&["replay", "compare", a, a]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("the same"), "{text}");
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn compare_refuses_what_is_no_journal() {
    let folder =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("journal-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join("not.journal");
    fs::write(&path, b"{}").unwrap();
    let path = path.to_str().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(["replay", "compare", path, path])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("no journal of a rollback session"));
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn a_journal_that_is_a_prefix_of_the_other_is_not_the_same() {
    let entry = |tick| Entry {
        tick,
        pads: vec![Value::from(0), Value::from(0)],
        hash: tick * 7,
        systems: vec![],
    };
    let journal = |ticks: u64| Journal {
        game: "drift".to_owned(),
        players: 2,
        me: 0,
        desync: None,
        ticks: (0..ticks).map(entry).collect(),
    };
    let folder =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("prefix-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let paths = [("short.journal", 3), ("long.journal", 5)].map(|(name, ticks)| {
        let path = folder.join(name);
        fs::write(&path, serde_json::to_vec(&journal(ticks)).unwrap()).unwrap();
        path
    });
    let [a, b] = paths.each_ref().map(|p| p.to_str().unwrap());
    let (code, json) = kepler(&["replay", "compare", a, b, "--json"]);
    assert_eq!(code, 1, "{json}");
    let json: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["same"], false, "{json}");
    assert_eq!(json["ticks"], serde_json::json!([3, 5]));
    let _ = fs::remove_dir_all(&folder);
}
