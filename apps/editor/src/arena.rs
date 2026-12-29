//! Shows a recorded run of arena.

use crate::{
    Failure,
    scrubber::{Scrubber, Snapshots},
    show::{Section, Show},
};
use kepler_arena::{
    Actor, Arena, DOCUMENTS, GROUND, GROUND_POSITION, RegionShape, Setup, on_ground,
};
use kepler_ecs::Entity;
use kepler_math::{Quat, Transform, Vec3};
use kepler_physics::Physics;
use kepler_render::{Shape, Thing};
use kepler_replay::{Game, Reading, Replay, game_of, ugas, why::Explain};
use kepler_ugas::Anchor;
use std::{f32::consts::PI, path::Path, sync::Arc};

const FLOOR: [u8; 3] = [126, 134, 128];
const LAVA: [u8; 3] = [214, 84, 40];
const FRIEND: [u8; 3] = [52, 120, 246];
const ENEMY: [u8; 3] = [206, 52, 70];
const DOWN: [u8; 3] = [92, 92, 98];

/// Opens a replay file. `documents` is the folder that it was recorded with, or else it was the
/// documents in this program. The snapshots for going back may take up to `limit` bytes.
pub fn open(
    path: &Path,
    documents: Option<&Path>,
    limit: usize,
) -> Result<Scrubber<Arena>, Failure> {
    let failed = |path: &Path, why: &dyn std::fmt::Display| format!("{}: {why}", path.display());
    let bytes = std::fs::read(path).map_err(|e| failed(path, &e))?;
    let game = game_of(&bytes).map_err(|e| failed(path, &e))?;
    if game != Arena::NAME {
        let why = format!(
            "a replay of `{game}`, and only those of `{}` open here",
            Arena::NAME
        );
        return Err(failed(path, &why).into());
    }
    let setup = match documents {
        Some(folder) => {
            let loaded = kepler_content::load_folder(folder).map_err(|e| failed(folder, &e))?;
            Setup::new(loaded).map_err(|e| failed(folder, &e))?
        }
        None => Setup::from_texts(&DOCUMENTS)?,
    };
    let replay = Replay::from_bytes(&bytes).map_err(|e| failed(path, &e))?;
    let seed = replay.header.seed;
    if let Err(e) = replay.fits(&setup.header(seed)) {
        return Err(failed(path, &format!("{e}, by --documents")).into());
    }
    let game = Arena::new(&Arc::new(setup), seed);
    Ok(Scrubber::new(game, replay, Snapshots::new(limit)).map_err(|e| failed(path, &e))?)
}

impl Show for Arena {
    fn things(&self) -> Vec<(Entity, Thing)> {
        let friends = self.actors().find(|a| a.is_player).and_then(|a| a.team);
        let thing = |actor: Actor| {
            let kepler_physics::Shape::Capsule { half, radius } = actor.shape else {
                unreachable!("everybody in arena is a capsule");
            };
            let color = if actor.health.is_some_and(|health| health <= 0.0) {
                DOWN
            } else if actor.is_player || actor.team == friends {
                FRIEND
            } else {
                ENEMY
            };
            let thing = Thing {
                shape: Shape::Capsule { half, radius },
                at: at(actor.position?),
                color,
                squares: false,
                material: kepler_render::Material::PLAIN,
                glow: 0.0,
            };
            Some((actor.entity, thing))
        };
        self.actors().filter_map(thing).collect()
    }

    fn scenery(&self) -> Vec<Thing> {
        let kepler_physics::Shape::Box { half } = GROUND else {
            unreachable!("the ground of arena is a box");
        };
        let mut things = vec![Thing {
            shape: Shape::Box { half },
            at: at(GROUND_POSITION),
            color: FLOOR,
            squares: true,
            material: kepler_render::Material::PLAIN,
            glow: 0.0,
        }];
        for region in &self.setup().scene().regions {
            let Some(shape) = on_ground(region) else {
                continue;
            };
            let [x, _, z] = region.origin;
            let middle = Vec3::new(x as f32, 0.02, z as f32);
            match shape {
                RegionShape::Sphere { radius } => things.extend(disc(middle, radius as f32)),
                RegionShape::Box { half_extents } => {
                    let [x, _, z] = half_extents.map(|x| x as f32);
                    things.push(plate(at(middle), x, z));
                }
            }
        }
        things
    }

    fn name(&self, entity: Entity) -> Option<String> {
        Explain::name(self, entity)
    }

    fn inspect(&self, entity: Entity) -> Vec<Section> {
        let Some(name) = Explain::name(self, entity) else {
            return vec![];
        };
        let world = self.world();
        let mut sections = vec![];
        if let Some(anchor) = world.read::<Anchor>().get(entity) {
            // Of the feet, as in the documents. To the millimetre, because physics leaves them a tiny
            // bit beside the floor. Adding zero turns -0 into 0.
            let [x, y, z] = anchor
                .position
                .map(|x| ((x * 1000.0).round() / 1000.0 + 0.0) as f32);
            sections.push(Section::new("position", &Vec3::new(x, y, z)));
        }
        let mut attributes: Vec<(String, String)> = vec![];
        for (what, value) in ugas::readings(world, entity) {
            let Reading::Attribute { name, base } = what else {
                continue;
            };
            let value = value.to_string();
            match attributes.last_mut() {
                // The Base Value comes right after the Current Value. Mostly they are the same.
                Some((_, current)) if base => {
                    if *current != value {
                        *current += &format!("  (base {value})");
                    }
                }
                _ => attributes.push((name, value)),
            }
        }
        let list = |items: Vec<String>| {
            let items = items.into_iter().enumerate();
            items.map(|(i, text)| (i.to_string(), text)).collect()
        };
        let regions = self.regions_of(&name).into_iter().map(str::to_owned);
        for (name, rows) in [
            ("attributes", attributes),
            ("effects", list(ugas::effects(world, entity))),
            ("regions", list(regions.collect())),
        ] {
            if !rows.is_empty() {
                sections.push(Section { name, rows });
            }
        }
        sections
    }

    fn pick(&self, from: Vec3, way: Vec3) -> Option<Entity> {
        let physics = self.world().part::<Physics>(Physics::NAME);
        // It refuses a way without a length, and there is nothing on that.
        let hits = physics.cast_ray(from, way).ok()?;
        let first = hits.first()?.entity;
        // The ground hides who is behind it, but it is nobody.
        self.actors().map(|a| a.entity).find(|e| *e == first)
    }
}

fn at(position: Vec3) -> Transform {
    Transform {
        position,
        ..Transform::default()
    }
}

/// Lava that lies on the floor.
fn plate(at: Transform, x: f32, z: f32) -> Thing {
    Thing {
        shape: Shape::Box {
            half: Vec3::new(x, 0.01, z),
        },
        at,
        color: LAVA,
        squares: false,
        material: kepler_render::Material::PLAIN,
        glow: 0.0,
    }
}

/// The renderer has no disc, but boxes with their corners on the same circle look like one.
fn disc(middle: Vec3, radius: f32) -> impl Iterator<Item = Thing> {
    const BOXES: u8 = 24;
    let step = PI / f32::from(BOXES);
    let (short, long) = (step * 0.5).sin_cos();
    (0..BOXES).map(move |i| {
        let mut side = plate(at(middle), radius * long, radius * short);
        side.at.rotation = Quat::from_axis_angle(Vec3::Y, step * f32::from(i));
        side
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_arena::Input;
    use kepler_replay::{Fork, Recorder};
    use std::{fs, path::PathBuf};

    const TICKS: u64 = 300;

    /// The hero shoots, and then walks into the lava.
    fn record() -> Replay<Input> {
        let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        let mut recorder = Recorder::new(Arena::new(&setup, 7), setup.header(7), 100);
        recorder.input(Input::Press("Fire".into())).unwrap();
        recorder.advance(60).unwrap();
        recorder.input(Input::Move([0.0, -1.0])).unwrap();
        recorder.advance(90).unwrap();
        recorder.input(Input::Move([0.0, 0.0])).unwrap();
        recorder.advance(TICKS - 150).unwrap();
        recorder.finish().unwrap().0
    }

    /// A file for one test.
    fn file(test: &str, bytes: &[u8]) -> PathBuf {
        let name = format!("kepler-editor-{}-{test}.replay", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    fn opened(test: &str, replay: &Replay<Input>) -> Scrubber<Arena> {
        let path = file(test, &replay.to_bytes().unwrap());
        let run = open(&path, None, usize::MAX);
        fs::remove_file(path).unwrap();
        run.unwrap()
    }

    /// The value in a row of a section.
    fn value(run: &Scrubber<Arena>, name: &str, section: &str, row: &str) -> String {
        let entity = run.game().entity(name).unwrap();
        let sections = run.game().inspect(entity);
        let section = sections.iter().find(|s| s.name == section).unwrap();
        let row = section.rows.iter().find(|(path, _)| path == row);
        row.map_or_else(String::new, |(_, value)| value.clone())
    }

    #[test]
    fn a_file_opens_and_every_tick_is_as_recorded() {
        let mut run = opened("opens", &record());
        assert_eq!((run.first(), run.tick(), run.last()), (0, 0, TICKS));
        assert_eq!(value(&run, "goblin-1", "attributes", "Health"), "60");
        for tick in [TICKS, 40, 41, 200, 0, 299] {
            run.go_to(tick).unwrap();
            assert_eq!(run.recorded(), Some(run.hash()), "tick {tick}");
        }
        assert_eq!(value(&run, "goblin-1", "attributes", "Health"), "35");
        assert_eq!(value(&run, "goblin-1", "position", "x"), "5");
        assert_eq!(value(&run, "player-1", "position", "y"), "0");
        let goblin = run.game().inspect(run.game().entity("goblin-1").unwrap());
        let names: Vec<_> = goblin.iter().map(|s| s.name).collect();
        assert_eq!(names, ["position", "attributes"], "nothing empty");
        assert_eq!(value(&run, "player-1", "regions", "0"), "LavaPit");
        let effects = run.game().inspect(run.game().entity("player-1").unwrap());
        let effects = &effects.iter().find(|s| s.name == "effects").unwrap().rows;
        assert!(
            effects.iter().any(|(_, e)| e.starts_with("LavaBurnEffect")),
            "{effects:?}"
        );
    }

    #[test]
    fn a_branch_starts_at_its_own_tick() {
        let replay = record();
        let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        let fresh = || Arena::new(&setup, 7);
        let fork = Fork::new(&replay, fresh(), 133).unwrap();
        let mut branch = fork.start(fresh(), setup.header(7), 0).unwrap();
        branch.follow(&replay).unwrap();
        let mut run = opened("branch", &branch.finish().unwrap().0);
        assert_eq!((run.first(), run.tick(), run.last()), (133, 133, TICKS));
        for tick in [TICKS, 140, 133, 134, 250] {
            run.go_to(tick).unwrap();
            assert_eq!(run.recorded(), Some(run.hash()), "tick {tick}");
        }
        run.go_to(5).unwrap();
        assert_eq!(run.tick(), 133, "it has nothing before that");

        let mut editor = crate::editor::Editor::new(run);
        editor.step(i64::MAX);
        editor.play_or_pause();
        assert_eq!(editor.run().tick(), 133, "again from the start");
    }

    #[test]
    fn a_file_that_is_not_for_here_is_refused() {
        let error = |path: &Path, documents: Option<&Path>| {
            open(path, documents, usize::MAX).err().unwrap().to_string()
        };
        let missing = error(Path::new("no/such.replay"), None);
        assert!(missing.starts_with("no/such.replay: "), "{missing}");
        let mut other = record();
        for (test, change) in [
            (
                "pile",
                (|r| r.game = "pile".into()) as fn(&mut Replay<Input>),
            ),
            ("content", |r| {
                (r.game, r.header.content) = ("arena".into(), 1)
            }),
        ] {
            change(&mut other);
            let path = file(test, &other.to_bytes().unwrap());
            let why = error(&path, None);
            let want = match test {
                "pile" => "a replay of `pile`, and only those of `arena` open here",
                _ => "recorded with content 0000000000000001",
            };
            assert!(why.contains(want), "{why}");
            fs::remove_file(path).unwrap();
        }
        let path = file("notes", b"my notes, longer than a header");
        assert!(error(&path, None).ends_with("not a replay file"));
        fs::write(&path, record().to_bytes().unwrap()).unwrap();
        let folder = Path::new("no/such");
        assert!(error(&path, Some(folder)).starts_with("no/such: "));
        let arena = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../games/arena/entities");
        assert!(open(&path, Some(&arena), usize::MAX).is_ok());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_region_shows_only_where_feet_can_be_in_it() {
        let scenery = |lava: &str| {
            let texts = DOCUMENTS.map(|(name, text)| {
                let was = "shape: Sphere\n    origin: [0, 0, 10]\n    radius: 4\n";
                (name, text.replace(was, lava))
            });
            let texts: Vec<_> = texts
                .iter()
                .map(|(name, text)| (*name, &text[..]))
                .collect();
            let setup = Arc::new(Setup::from_texts(&texts).unwrap());
            Arena::new(&setup, 7).scenery().len()
        };
        let cube = |height| {
            format!("shape: Box\n    origin: [0, {height}, 10]\n    halfExtents: [2, 1, 2]\n")
        };
        // The ground is always there.
        assert_eq!([0, 5, -5].map(|height| scenery(&cube(height))), [2, 1, 1]);
        let ball = "shape: Sphere\n    origin: [0, 5, 10]\n    radius: 4\n";
        assert_eq!(scenery(ball), 1);
    }

    #[test]
    fn a_pick_gives_who_is_there_and_never_the_ground() {
        let run = opened("pick", &record());
        let arena = run.game();
        let goblin = arena.entity("goblin-1").unwrap();
        let down = Vec3::Y * -100.0;
        assert_eq!(arena.pick(Vec3::new(5.0, 20.0, 3.0), down), Some(goblin));
        assert_eq!(arena.pick(Vec3::new(9.0, 20.0, 9.0), down), None);
        assert_eq!(arena.pick(Vec3::ZERO, Vec3::ZERO), None);
        assert_eq!(Show::name(arena, goblin).as_deref(), Some("goblin-1"));
        assert_eq!(arena.things().len(), 3);
        assert_eq!(run.recorded(), Some(run.hash()));
    }
}
