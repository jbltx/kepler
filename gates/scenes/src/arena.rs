//! Arena as a project, run by `kepler-runtime` with the code of its blocks: its 9 playtests one
//! after another, each in a new runtime. After each, the goblins' minds decide, and the hero asks
//! for the next round. So the hero walks, casts and burns, two goblins see, chase, claw and are
//! driven, units go down and stand up, rounds end and start again.
//!
//! A wasm module can't read files, so the project's files are embedded. Its looks are left out:
//! nothing of them runs. A test checks that the project gives the bits of the one that
//! `kepler_project::load` reads from `games/arena`.

use std::collections::BTreeMap;
use std::path::Path;

use kepler_content::Memory;
use kepler_ecs::{Error, World};
use kepler_project::Project;
use kepler_protocol::InputValue;
use kepler_protocol::playtest::{Script as Playtest, Step};
use kepler_replay::Game;
use kepler_runtime::{Actions, Runtime};
use kepler_script::Script;

use crate::{Play, mix};

/// The systems of arena's blocks. A crate's `kepler_sdk::script!` can't go into a module with
/// `std` in wasm, so the scene names them itself, as its crate does.
#[path = "../../../games/arena/blocks/chase/systems/chase/src/chase.rs"]
mod chase;
#[path = "../../../games/arena/blocks/minds/systems/minds/src/mind.rs"]
mod mind;
#[path = "../../../games/arena/blocks/perception/systems/perception/src/perception.rs"]
mod perception;
#[path = "../../../games/arena/blocks/reach/systems/reach/src/reach.rs"]
mod reach;
#[path = "../../../games/arena/blocks/rounds/systems/rounds/src/rounds.rs"]
mod rounds;
#[path = "../../../games/arena/blocks/walk/systems/walk/src/walk.rs"]
mod walk;

use kepler_sdk::abi::Entry;

/// The systems of each block that has some, as `project.toml` names them.
const BLOCKS: [(&str, kepler_sdk::Script); 6] = [
    (
        "chase",
        kepler_sdk::Script {
            entries: &[Entry::system::<chase::Chase>("Chase")],
        },
    ),
    (
        "minds",
        kepler_sdk::Script {
            entries: &[Entry::system::<mind::Mind>("Mind")],
        },
    ),
    (
        "perception",
        kepler_sdk::Script {
            entries: &[Entry::system::<perception::Perception>("Perception")],
        },
    ),
    (
        "reach",
        kepler_sdk::Script {
            entries: &[Entry::system::<reach::Reach>("Reach")],
        },
    ),
    (
        "rounds",
        kepler_sdk::Script {
            entries: &[Entry::system::<rounds::Rounds>("Rounds")],
        },
    ),
    (
        "walk",
        kepler_sdk::Script {
            entries: &[Entry::system::<walk::Walk>("Walk")],
        },
    ),
];

/// Embeds files of `games/arena`, by their paths there.
macro_rules! files {
    ($($path:literal),* $(,)?) => {
        [$(($path, include_bytes!(concat!("../../../games/arena/", $path)).as_slice())),*]
    };
}

/// What `kepler_project::load` reads of `games/arena`, but for the looks, and the playtests. A test
/// checks that no file is missing.
const FILES: [(&str, &[u8]); 51] = files![
    "project.toml",
    "blocks/chase/block.toml",
    "blocks/chase/entities/chase_attribute_set.yaml",
    "blocks/chase/entities/chase_tags.yaml",
    "blocks/chase/systems/chase/Cargo.toml",
    "blocks/fireball/block.toml",
    "blocks/fireball/entities/damage_by_level_curve.yaml",
    "blocks/fireball/entities/damage_effect.yaml",
    "blocks/fireball/entities/fireball_ability.yaml",
    "blocks/fireball/entities/fireball_cooldown_effect.yaml",
    "blocks/fireball/entities/fireball_tags.yaml",
    "blocks/fireball/entities/mana_cost_effect.yaml",
    "blocks/fireball/entities/spellcasting_attribute_set.yaml",
    "blocks/lava/block.toml",
    "blocks/lava/entities/lava_burn_effect.yaml",
    "blocks/lava/entities/lava_tags.yaml",
    "blocks/minds/block.toml",
    "blocks/minds/entities/mind_actions.yaml",
    "blocks/minds/entities/mind_attribute_set.yaml",
    "blocks/minds/systems/minds/Cargo.toml",
    "blocks/perception/block.toml",
    "blocks/perception/entities/perception_attribute_set.yaml",
    "blocks/perception/entities/perception_effect.yaml",
    "blocks/perception/systems/perception/Cargo.toml",
    "blocks/reach/block.toml",
    "blocks/reach/entities/reach_ability.yaml",
    "blocks/reach/systems/reach/Cargo.toml",
    "blocks/rounds/block.toml",
    "blocks/rounds/entities/rounds_actions.yaml",
    "blocks/rounds/entities/rounds_effects.yaml",
    "blocks/rounds/systems/rounds/Cargo.toml",
    "blocks/walk/block.toml",
    "blocks/walk/entities/walk_actions.yaml",
    "blocks/walk/entities/walk_attribute_set.yaml",
    "blocks/walk/systems/walk/Cargo.toml",
    "entities/arena_scene.yaml",
    "entities/claw_damage.yaml",
    "entities/controllers.yaml",
    "entities/tags.yaml",
    "entities/vital_stats_attribute_set.yaml",
    "input/actions.yaml",
    "input/keys.yaml",
    "playtests/cast-fireball.json",
    "playtests/goblin-hits-you.json",
    "playtests/goblin-sees-you.json",
    "playtests/move-right.json",
    "playtests/rounds-goblin-goes-down.json",
    "playtests/rounds-hero-respawns.json",
    "playtests/rounds-lost.json",
    "playtests/rounds-won.json",
    "playtests/walk-into-lava.json",
];

/// As `games/arena/tests/project.rs`.
const SEED: u64 = 7;
/// After a playtest: how long nobody sends anything before the goblins' minds decide and the hero
/// asks for the next round, half a second, and how long it goes on then, two seconds.
const PAUSE: u64 = 30;
const AFTER: u64 = 120;

/// `project.toml` without its table `[presentation]` and the camera of each role: the looks need
/// models that the scene doesn't embed, and the cameras are among them.
fn without_looks(toml: &str) -> String {
    let mut kept = String::new();
    let mut looks = false;
    for line in toml.lines() {
        if line.starts_with('[') {
            looks = line.trim() == "[presentation]";
        }
        if !looks && !line.starts_with("camera = ") {
            kept.push_str(line);
            kept.push('\n');
        }
    }
    kept
}

/// The embedded project, as `kepler_project::load` reads it.
pub fn project() -> Project {
    let files = FILES.iter().map(|(path, bytes)| {
        let bytes = if *path == "project.toml" {
            let text = std::str::from_utf8(bytes).expect("project.toml is text");
            without_looks(text).into_bytes()
        } else {
            bytes.to_vec()
        };
        ((*path).to_owned(), bytes)
    });
    let memory = Memory::new(files.collect()).expect("plain paths");
    kepler_project::load_in(&memory, Path::new("")).unwrap_or_else(|p| panic!("{p:#?}"))
}

/// The project with its blocks as native code, and the first player seated as the hero, as a
/// server seats the first who joins. The next two drive a goblin each.
pub fn start(project: &Project) -> Runtime {
    let scripts = BLOCKS.map(|(block, script)| {
        let script = Script::native(script).expect("a block's script");
        (block.to_owned(), (script, 1))
    });
    let mut runtime = Runtime::new(project, BTreeMap::from(scripts), SEED).expect("arena runs");
    for (player, role) in [(0, "hero"), (1, "goblin-mind"), (2, "goblin-mind")] {
        assert!(runtime.seat(player, Some(role)), "{role}");
    }
    runtime
}

/// What players send before each tick of one playtest, by the tick, so that a snapshot goes on
/// the same way.
pub struct Timeline {
    sent: BTreeMap<u64, Vec<Actions>>,
    ticks: u64,
}

impl Timeline {
    /// Each playtest of arena in the order of its name. A value that a step sets holds until
    /// another step sets it, as a key that stays down, and `advance` runs `round(seconds * 60)`
    /// ticks. After it, the keys are up, the goblins' minds decide and the hero asks for the next
    /// round. `hero` is the hero's entity number.
    pub fn all(hero: f64) -> Vec<Self> {
        let playtests = FILES
            .iter()
            .filter(|(path, _)| path.starts_with("playtests/"));
        let timelines = playtests.enumerate().map(|(i, (path, text))| {
            let playtest: Playtest = serde_json::from_slice(text).expect("a playtest");
            let mut timeline = Self {
                sent: BTreeMap::new(),
                ticks: 0,
            };
            timeline.play(&playtest, path);
            timeline.after(i, hero);
            timeline
        });
        timelines.collect()
    }

    fn play(&mut self, playtest: &Playtest, path: &str) {
        let mut held: BTreeMap<u32, BTreeMap<String, f64>> = BTreeMap::new();
        for step in playtest.steps() {
            match step {
                Step::Set(set) => {
                    let values = held.entry(set.player).or_default();
                    for (action, value) in &set.set {
                        let InputValue::One(value) = value else {
                            panic!("{path}: {} takes one number", action.as_str());
                        };
                        values.insert(action.as_str().to_owned(), *value);
                    }
                }
                Step::Advance(advance) => {
                    let ticks = (advance.advance.get() * 60.0).round() as u64;
                    for _ in 0..ticks {
                        for (player, values) in &held {
                            self.send(*player, values.iter().map(|(a, v)| (a.as_str(), *v)));
                        }
                        self.ticks += 1;
                    }
                }
                Step::Observe(_) | Step::Expect(_) => {}
                other => panic!("{path}: no step for a project: {other:?}"),
            }
        }
    }

    /// After the playtest `i`: one goblin walks a way and says a line, or chases the hero after
    /// each third playtest, and the other stands, for the two seconds that a decision holds. The
    /// hero asks for the next round, which starts if this one is over.
    fn after(&mut self, i: usize, hero: f64) {
        self.ticks += PAUSE;
        if i % 3 == 2 {
            let chase = [("MindDecide", 2.0), ("MindTarget", hero), ("MindSay", 1.0)];
            self.send(1, chase.into_iter());
        } else {
            let walk = [("MindDecide", 1.0), ("MindWalkX", 0.6), ("MindWalkZ", -0.8)];
            self.send(1, walk.into_iter().chain([("MindSay", 2.0)]));
        }
        self.send(2, [("MindDecide", 3.0)].into_iter());
        self.send(0, [("RoundsRestart", 1.0)].into_iter());
        self.ticks += AFTER;
    }

    fn send<'a>(&mut self, player: u32, values: impl Iterator<Item = (&'a str, f64)>) {
        let values = values.map(|(action, value)| (action.to_owned(), value));
        self.sent.entry(self.ticks).or_default().push(Actions {
            player,
            values: values.collect(),
        });
    }

    /// Runs one tick with its inputs, and gives the hash of the state.
    pub fn step(&self, runtime: &mut Runtime) -> Result<u64, Error> {
        let tick = runtime.world().tick();
        for actions in self.sent.get(&tick).into_iter().flatten() {
            runtime.input(actions).expect("an action of the project");
        }
        Game::tick(runtime)?;
        runtime.world().hash()
    }
}

/// The playtests one after another, each in a new runtime, as `games/arena/tests/project.rs` plays
/// them.
pub struct Playtests {
    project: Project,
    timelines: Vec<Timeline>,
    /// The playtest that runs.
    at: usize,
    pub runtime: Runtime,
}

impl Playtests {
    pub fn new() -> Self {
        let project = project();
        let runtime = start(&project);
        let hero = runtime.entity("player-1").expect("the hero").to_bits();
        Self {
            timelines: Timeline::all(hero as f64),
            project,
            at: 0,
            runtime,
        }
    }
}

impl Play for Playtests {
    fn ticks(&self) -> u64 {
        self.timelines.iter().map(|t| t.ticks).sum()
    }

    fn world(&self) -> &World {
        self.runtime.world()
    }

    fn world_mut(&mut self) -> &mut World {
        self.runtime.world_mut()
    }

    /// The playtest that runs, then its world.
    fn save(&self) -> Result<Vec<u8>, Error> {
        let at = u32::try_from(self.at).expect("a few playtests");
        let mut bytes = at.to_le_bytes().to_vec();
        bytes.extend(self.runtime.world().save()?);
        Ok(bytes)
    }

    fn load(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let (at, world) = bytes.split_at_checked(4).ok_or(Error::NotASnapshot)?;
        let at = u32::from_le_bytes(at.try_into().expect("4 bytes")) as usize;
        if at >= self.timelines.len() {
            return Err(Error::NotASnapshot);
        }
        self.at = at;
        self.runtime = start(&self.project);
        self.runtime.world_mut().load(world)
    }

    /// The header too: it hashes the documents and the bodies, which must not depend on the
    /// platform either.
    fn tick(&mut self) -> Result<u64, Error> {
        if self.runtime.world().tick() == self.timelines[self.at].ticks
            && self.at + 1 < self.timelines.len()
        {
            self.at += 1;
            self.runtime = start(&self.project);
        }
        let hash = self.timelines[self.at].step(&mut self.runtime)?;
        let header = self.runtime.header();
        Ok(mix(hash, &[header.content, header.scripts]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_physics::Physics;
    use kepler_ugas::TagId;
    use std::path::PathBuf;

    fn arena() -> PathBuf {
        let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("run by cargo");
        Path::new(&manifest).join("../../games/arena")
    }

    /// Without it, the scene could drift away from arena: a document or a playtest that it
    /// lacks, or one that changed.
    #[test]
    fn the_embedded_project_runs_as_the_one_on_disk() {
        for (path, bytes) in FILES {
            let on_disk = std::fs::read(arena().join(path)).unwrap();
            assert!(on_disk == bytes, "{path}");
        }
        let mut playtests: Vec<String> = std::fs::read_dir(arena().join("playtests"))
            .unwrap()
            .map(|entry| format!("playtests/{}", entry.unwrap().file_name().to_str().unwrap()))
            .collect();
        playtests.sort_unstable();
        let embedded = FILES.iter().map(|(path, _)| *path);
        let embedded: Vec<&str> = embedded.filter(|p| p.starts_with("playtests/")).collect();
        assert_eq!(playtests, embedded);

        let loaded = kepler_project::load(&arena()).unwrap_or_else(|p| panic!("{p:#?}"));
        let project = project();
        assert_eq!(project.blocks, loaded.blocks);
        assert_eq!(project.tick, loaded.tick);
        assert_eq!(project.order, loaded.order);
        assert_eq!(project.bodies, loaded.bodies);
        // But for the camera of each, a look.
        let mut roles = loaded.roles.clone();
        roles.iter_mut().for_each(|role| role.camera = None);
        assert_eq!(project.roles, roles);
        let (mut ours, mut theirs) = (start(&project), start(&loaded));
        assert_eq!(ours.header(), theirs.header());
        let hero = ours.entity("player-1").unwrap().to_bits() as f64;
        let timeline = &Timeline::all(hero)[0];
        for _ in 0..timeline.ticks {
            let ours = timeline.step(&mut ours).unwrap();
            assert_eq!(ours, timeline.step(&mut theirs).unwrap());
        }
    }

    #[test]
    fn a_snapshot_goes_on_in_its_own_playtest() {
        let mut first = Playtests::new();
        // Into the second playtest.
        for _ in 0..first.timelines[0].ticks + 30 {
            first.tick().unwrap();
        }
        let saved = first.save().unwrap();
        let mut second = Playtests::new();
        second.load(&saved).unwrap();
        assert_eq!(second.at, 1);
        assert_eq!(second.world().tick(), 30);
        assert_eq!(second.world_mut().hash(), first.world_mut().hash());
        for _ in 0..30 {
            assert_eq!(second.tick().unwrap(), first.tick().unwrap());
        }

        // No such playtest, and no whole number of one.
        let mut unknown = saved.clone();
        unknown[..4].copy_from_slice(&99_u32.to_le_bytes());
        for bad in [&unknown[..], &saved[..3]] {
            let refused = second.load(bad).unwrap_err();
            assert!(matches!(refused, Error::NotASnapshot), "{refused}");
        }
    }

    /// A scene in which nothing happens would compare nothing.
    #[test]
    fn everything_happens_in_the_arena() {
        let mut playtests = Playtests::new();
        let runtime = &playtests.runtime;
        let units = ["player-1", "goblin-1", "goblin-2"].map(|n| runtime.entity(n).unwrap());
        let place = |runtime: &Runtime, unit| {
            let physics = runtime.world().part::<Physics>(Physics::NAME);
            physics.transform(unit).unwrap().position
        };
        let start = units.map(|unit| place(runtime, unit));
        let has = |runtime: &Runtime, unit, tag| {
            let view = kepler_ugas::view(runtime.world(), unit).unwrap();
            view.all_tag_count(TagId::of(tag)) > 0
        };
        let tags = ["State.Casting", "State.Debuff.Burning", "State.Dead"];
        // By unit, the ticks with each tag.
        let mut counts = [[0_u32; 3]; 3];
        let (mut ends, mut restarts, mut over) = (0, 0, false);
        let mut moved = [0_f32; 3];
        for _ in 0..playtests.ticks() {
            playtests.tick().unwrap();
            // Now: the next playtest drops this runtime.
            assert!(playtests.runtime.take_failures().is_empty());
            let runtime = &playtests.runtime;
            for (u, unit) in units.iter().enumerate() {
                for (t, tag) in tags.iter().enumerate() {
                    counts[u][t] += u32::from(has(runtime, *unit, tag));
                }
                let far = (place(runtime, *unit) - start[u]).length();
                moved[u] = moved[u].max(far);
            }
            let now = !runtime.values("rounds_outcome").unwrap().is_empty();
            // A new runtime for the next playtest is no restart.
            over &= runtime.world().tick() > 1;
            ends += u32::from(now && !over);
            restarts += u32::from(over && !now);
            over = now;
        }
        let [hero, first, second] = counts;
        assert!(hero[0] > 300 && hero[1] > 1000 && hero[2] > 500, "{hero:?}");
        assert!(first[2] > 0 && second[2] > 0, "{first:?} {second:?}");
        // Arena is lost once and won once, and the next round starts each time.
        assert_eq!((ends, restarts), (2, 2));
        assert!(moved.iter().all(|m| *m > 4.0), "{moved:?}");
    }
}
