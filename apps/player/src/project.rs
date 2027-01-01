//! Any project, run by `kepler-runtime` and shown with nothing of its game (decision 0012): its
//! bodies are drawn where physics has them, its screens read the runtime's resources by their own
//! names, and the session says how often the world started again and how it ended.

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "`kepler-player <project folder>` of #946 opens it in a window"
    )
)]

use crate::show::{Seen, Show};
use kepler_ecs::Entity;
use kepler_math::Vec3;
use kepler_physics::Physics;
use kepler_project::{Motion, Project, Shape};
use kepler_render::{Material, Thing};
use kepler_replay::Game;
use kepler_runtime::{OUTCOME, Runtime, Session};
use kepler_script::{Script, Values as Resource};
use kepler_ui::{Names, Screen, Values};
use std::collections::BTreeMap;

/// The scripts of the project's blocks, new for each start, by block, each with its hash.
pub type Scripts = Box<dyn Fn() -> Result<BTreeMap<String, (Script, u64)>, String>>;

/// The flag of an outcome that is for the player of this show.
const MINE: &str = "session.outcome.mine";

const STILL: [u8; 3] = [150, 150, 140];
const MOVING: [u8; 3] = [69, 123, 157];
const FOCUS: [u8; 3] = [231, 111, 81];

/// Shows a project. The person plays as player 0, with the first role.
pub struct ProjectShow {
    project: Project,
    scripts: Scripts,
    seed: u64,
    /// The resources that the project's systems declare, whose first value a screen can name.
    resources: Vec<String>,
}

impl ProjectShow {
    /// # Errors
    /// If the project can't start.
    pub fn new(project: Project, scripts: Scripts, seed: u64) -> Result<Self, String> {
        let runtime = Runtime::new(&project, scripts()?, seed)
            .map_err(|e| format!("the project can't start: {e}"))?;
        let resources = resources(&runtime);
        Ok(Self {
            project,
            scripts,
            seed,
            resources,
        })
    }

    /// The numbers and flags that the project's screens may name: each resource that a system
    /// declares, by its own name, and the session's.
    pub fn names(&self) -> (Vec<&str>, Vec<&str>) {
        let mut numbers: Vec<&str> = self.resources.iter().map(String::as_str).collect();
        for name in Session::NUMBERS {
            if !numbers.contains(name) {
                numbers.push(name);
            }
        }
        (numbers, vec![OUTCOME, MINE])
    }

    /// Reads screens with [`names`](Self::names), each with its name.
    ///
    /// # Errors
    /// All that is wrong with them.
    pub fn screens(&self, texts: &[(&str, &str)]) -> Result<Vec<Screen>, String> {
        let (numbers, flags) = self.names();
        let names = Names {
            numbers: &numbers,
            flags: &flags,
        };
        let mut screens = vec![];
        let mut problems = vec![];
        for (name, text) in texts {
            match Screen::read(name, text, &names) {
                Ok(screen) => screens.push(screen),
                Err(found) => problems.extend(found.iter().map(ToString::to_string)),
            }
        }
        if problems.is_empty() {
            Ok(screens)
        } else {
            Err(format!(
                "the screens can't be shown:\n{}",
                problems.join("\n")
            ))
        }
    }

    /// Whether the first role controls this instance. Of those, the camera follows only the
    /// first that [`see`](Show::see) draws.
    fn is_focus(&self, instance: &str) -> bool {
        self.project
            .roles
            .first()
            .is_some_and(|role| role.controls.iter().any(|c| c == instance))
    }
}

/// The names of the world's resources that block systems declare, in the world's order.
fn resources(runtime: &Runtime) -> Vec<String> {
    let world = runtime.world();
    let Ok(parts) = world.part_hashes() else {
        return vec![];
    };
    parts
        .into_keys()
        .filter(|name| world.has_part::<Resource>(name))
        .collect()
}

impl Show for ProjectShow {
    type Game = Runtime;

    fn start(&mut self) -> Runtime {
        // `new` started it once with these scripts, and a start depends on nothing else.
        let scripts = (self.scripts)().expect("the scripts made the project start before");
        Runtime::new(&self.project, scripts, self.seed).expect("the project started before")
    }

    fn see(&mut self, runtime: &Runtime) -> Vec<Seen> {
        let physics = runtime.world().part::<Physics>(Physics::NAME);
        let mut seen = vec![];
        // A role may control several bodies, and the camera follows one: the first in the
        // project's order, as `Player` picks the first seen focus.
        let mut focused = false;
        for body in &self.project.bodies {
            let Some(entity) = runtime.entity(&body.placement) else {
                continue;
            };
            let Some(at) = physics.transform(entity) else {
                continue;
            };
            let focus = !focused && self.is_focus(&body.placement);
            focused |= focus;
            let color = match (focus, body.motion) {
                (true, _) => FOCUS,
                (false, Motion::Static) => STILL,
                (false, Motion::Dynamic) => MOVING,
            };
            let thing = Thing {
                shape: shape(body.shape),
                at,
                color,
                squares: true,
                material: Material::PLAIN,
                glow: 0.0,
            };
            let mut one = Seen::thing(entity, 0, thing);
            one.is_focus = focus;
            seen.push(one);
        }
        seen
    }

    fn places(&self, runtime: &Runtime) -> BTreeMap<Entity, Vec3> {
        let physics = runtime.world().part::<Physics>(Physics::NAME);
        self.project
            .bodies
            .iter()
            .filter_map(|body| {
                let entity = runtime.entity(&body.placement)?;
                Some((entity, physics.transform(entity)?.position))
            })
            .collect()
    }

    fn status(&self, runtime: &Runtime) -> String {
        let session = runtime.session();
        let mut status = format!("{} | tick {}", runtime.name(), runtime.world().tick());
        if session.resets > 0 {
            status.push_str(&format!(" | started again {}", session.resets));
        }
        status
    }

    fn result(&self, runtime: &Runtime) -> Option<String> {
        runtime.session().outcome.map(|outcome| outcome.label)
    }

    fn values(&self, runtime: &Runtime) -> Values {
        let mut values = Values::default();
        for name in &self.resources {
            if let Some(first) = runtime.values(name).and_then(|v| v.first().copied()) {
                values.set_number(name, first);
            }
        }
        let session = runtime.session();
        for (name, number) in session.numbers() {
            values.set_number(name, number);
        }
        let flags = session.flags(Some(0));
        values.set_flag(OUTCOME, flags.iter().any(|f| f == OUTCOME));
        values.set_flag(MINE, flags.iter().any(|f| f == MINE));
        values
    }
}

/// Physics is in `f32`, and so is the picture.
#[expect(
    clippy::cast_possible_truncation,
    reason = "sizes of a body, in metres"
)]
fn shape(shape: Shape) -> kepler_render::Shape {
    match shape {
        Shape::Sphere { radius } => kepler_render::Shape::Sphere {
            radius: radius as f32,
        },
        Shape::Box { half } => kepler_render::Shape::Box {
            half: Vec3::new(half[0] as f32, half[1] as f32, half[2] as f32),
        },
        Shape::Capsule { length, radius } => kepler_render::Shape::Capsule {
            half: (length / 2.0) as f32,
            radius: radius as f32,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    const SEED: u64 = 3;

    /// The neutral project of the runtime's tests: bodies, and a block that moves an offset by one
    /// each tick. With `Score`, it ends a round when the offset reaches 20.
    fn folder() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/sim/runtime/tests/project")
    }

    fn show(scoring: bool) -> ProjectShow {
        let mut project =
            kepler_project::load(&folder()).unwrap_or_else(|problems| panic!("{problems:#?}"));
        if scoring {
            project.blocks[0].systems.push("Score".into());
            project.tick.push(kepler_project::SystemRef {
                block: "drift".into(),
                system: "Score".into(),
            });
            project.order.push(kepler_project::Step::System(1));
        }
        let scripts: Scripts = Box::new(|| {
            let script =
                Script::native(kepler_runtime_test_drift::SCRIPT).map_err(|e| e.to_string())?;
            Ok(BTreeMap::from([("drift".to_owned(), (script, 1))]))
        });
        ProjectShow::new(project, scripts, SEED).unwrap()
    }

    fn texts(shown: &kepler_ui::Shown) -> Vec<String> {
        match &shown.content {
            kepler_ui::ShownContent::Boxes { children, .. } => {
                children.iter().flat_map(texts).collect()
            }
            kepler_ui::ShownContent::Text { text, .. } => vec![text.clone()],
            _ => vec![],
        }
    }

    /// A screen names the block's resource as the runtime does, with no map for this project.
    #[test]
    fn a_screen_reads_a_resource_of_the_runtime_by_its_name() {
        let mut show = show(false);
        let (numbers, _) = show.names();
        assert!(numbers.contains(&"drift.offset"), "{numbers:?}");
        let text =
            r#"{"kind": "Screen", "name": "Hud", "root": {"text": "Offset {drift.offset}"}}"#;
        let screen = show.screens(&[("ui/hud.json", text)]).unwrap().remove(0);
        let mut runtime = show.start();
        // Nothing wrote it yet, so the screen has no value.
        assert_eq!(
            texts(&screen.show(&show.values(&runtime)).unwrap()),
            ["Offset -"]
        );
        for _ in 0..5 {
            runtime.tick().unwrap();
        }
        assert_eq!(
            texts(&screen.show(&show.values(&runtime)).unwrap()),
            ["Offset 5"]
        );
    }

    #[test]
    fn a_screen_that_names_no_resource_is_refused() {
        let show = show(false);
        let text = r#"{"kind": "Screen", "name": "Hud", "root": {"text": "{nothing_here}"}}"#;
        let refused = show.screens(&[("ui/hud.json", text)]).unwrap_err();
        assert!(refused.contains("nothing_here"), "{refused}");
    }

    /// Each body is drawn where physics has it, and the camera follows what the first role controls.
    #[test]
    fn each_body_is_drawn_where_it_is() {
        let mut show = show(false);
        let mut runtime = show.start();
        runtime.tick().unwrap();
        let seen = show.see(&runtime);
        assert_eq!(seen.len(), show.project.bodies.len());
        let controlled = runtime.entity("thing-1").unwrap();
        let focus: Vec<_> = seen
            .iter()
            .filter(|s| s.is_focus)
            .map(|s| s.key.0)
            .collect();
        assert_eq!(focus, [controlled]);
        let places = show.places(&runtime);
        for one in &seen {
            assert_eq!(places[&one.key.0], one.thing.at.position);
        }
        let floor = runtime.entity("floor").unwrap();
        let floor = seen.iter().find(|s| s.key.0 == floor).unwrap();
        assert_eq!(
            floor.thing.shape,
            kepler_render::Shape::Box {
                half: Vec3::new(20.0, 1.0, 20.0)
            }
        );
        assert_eq!(floor.thing.color, STILL);
        let pushed = runtime.entity("thing-2").unwrap();
        let pushed = seen.iter().find(|s| s.key.0 == pushed).unwrap();
        assert_eq!(pushed.thing.color, MOVING);
    }

    /// A role that controls two bodies gives the camera one focus: the first body of the project.
    #[test]
    fn one_focus_when_a_role_controls_two_bodies() {
        let mut show = show(false);
        show.project.roles[0].controls.push("thing-2".into());
        let mut runtime = show.start();
        runtime.tick().unwrap();
        let seen = show.see(&runtime);
        let focus: Vec<_> = seen
            .iter()
            .filter(|s| s.is_focus)
            .map(|s| s.key.0)
            .collect();
        assert_eq!(focus, [runtime.entity("thing-1").unwrap()]);
        let second = runtime.entity("thing-2").unwrap();
        let second = seen.iter().find(|s| s.key.0 == second).unwrap();
        assert_eq!(second.thing.color, MOVING);
    }

    /// Each start is the same game at tick 0.
    #[test]
    fn a_start_begins_the_same_game_again() {
        let mut show = show(false);
        let mut first = show.start();
        let hash = first.world().hash().unwrap();
        first.tick().unwrap();
        let again = show.start();
        assert_eq!(again.world().tick(), 0);
        assert_eq!(again.world().hash().unwrap(), hash);
    }

    /// With no outcome, the show says nothing of one, and its screens see no flag.
    #[test]
    fn the_session_shows_without_an_outcome() {
        let mut show = show(false);
        let runtime = show.start();
        assert_eq!(show.result(&runtime), None);
        let values = show.values(&runtime);
        assert!(!values.flag(OUTCOME));
        assert!(!values.flag(MINE));
        assert_eq!(values.number(kepler_runtime::RESETS), Some(0.0));
        assert_eq!(show.status(&runtime), "drift-field | tick 0");
    }

    /// `Score` ends a round when the offset reaches 20, with the outcome `reached` for player 0,
    /// and starts again.
    #[test]
    fn the_outcome_and_the_resets_come_from_the_runtime() {
        let mut show = show(true);
        let (numbers, flags) = show.names();
        assert!(numbers.contains(&kepler_runtime::RESETS), "{numbers:?}");
        assert_eq!(
            numbers
                .iter()
                .filter(|n| **n == kepler_runtime::RESETS)
                .count(),
            1,
            "a system declares it too: {numbers:?}"
        );
        assert_eq!(flags, [OUTCOME, MINE]);
        let mut runtime = show.start();
        for _ in 0..20 {
            runtime.tick().unwrap();
        }
        assert_eq!(show.result(&runtime).as_deref(), Some("reached"));
        let values = show.values(&runtime);
        assert!(values.flag(OUTCOME));
        assert!(
            values.flag(MINE),
            "the outcome is for player 0, who plays here"
        );
        assert_eq!(values.number(kepler_runtime::RESETS), Some(1.0));
        assert_eq!(values.number("drift.offset"), Some(0.0));
        assert_eq!(
            show.status(&runtime),
            "drift-field | tick 20 | started again 1"
        );
    }
}
