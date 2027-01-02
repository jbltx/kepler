//! The neutral project of `kepler-runtime`'s tests, run through the runtime: a ball that falls onto
//! a static floor, a box pushed sideways through a region whose effect raises its `Speed`, and the
//! drift block's system, with inputs at some ticks.
//!
//! A wasm module can't read files, so the project is built here from the same files, embedded. A
//! test checks that it gives the bits of the project that `kepler_project::load` reads.

use std::collections::BTreeMap;

use kepler_content::Format;
use kepler_ecs::{Error, World};
use kepler_project::{Block, Body, Motion, Presentation, Project, Shape, Step, SystemRef};
use kepler_replay::Game;
use kepler_runtime::{Actions, Runtime};
use kepler_script::Script;

use crate::{Play, mix};

/// The system of the drift block. Its crate's `kepler_sdk::script!` can't go into a module with
/// `std` in wasm, so the scene names it itself.
#[path = "../../../crates/sim/runtime/tests/project/blocks/drift/systems/drift/src/drift.rs"]
mod drift;

const DRIFT: kepler_sdk::Script = kepler_sdk::Script {
    entries: &[kepler_sdk::abi::Entry::system::<drift::Drift>("Drift")],
};

/// `kepler-runtime`'s own tests use this seed too.
const SEED: u64 = 7;
/// Ten seconds: the ball rests, and the box has gone through the region and stopped.
const TICKS: u64 = 600;

/// The documents of the project, by the names `kepler_project::load` gives them.
const DOCUMENTS: [(&str, &str); 2] = [
    (
        "entities/field.yaml",
        include_str!("../../../crates/sim/runtime/tests/project/entities/field.yaml"),
    ),
    (
        "input/actions.yaml",
        include_str!("../../../crates/sim/runtime/tests/project/input/actions.yaml"),
    ),
];

/// What `crates/sim/runtime/tests/project/project.toml` says.
pub fn project() -> Project {
    let reports = DOCUMENTS
        .iter()
        .map(|(source, text)| kepler_content::check(source, text, Format::Yaml))
        .collect();
    let loaded = kepler_content::load(reports);
    assert!(loaded.problems.is_empty(), "{:?}", loaded.problems);
    let body = |placement: &str, shape, motion, velocity| Body {
        placement: placement.into(),
        shape,
        motion,
        velocity,
    };
    Project {
        name: "drift-field".into(),
        game: loaded.game.expect("no problems"),
        // They change nothing that runs.
        notes: vec![],
        blocks: vec![Block {
            name: "drift".into(),
            path: "blocks/drift".into(),
            code: Some("blocks/drift/drift.wasm".into()),
            systems: vec!["Drift".into()],
        }],
        tick: vec![SystemRef {
            block: "drift".into(),
            system: "Drift".into(),
        }],
        order: vec![Step::Ugas, Step::Physics, Step::Regions, Step::System(0)],
        bodies: vec![
            body(
                "thing-1",
                Shape::Sphere { radius: 0.5 },
                Motion::Dynamic,
                [0.0; 3],
            ),
            body(
                "thing-2",
                Shape::Box { half: [0.5; 3] },
                Motion::Dynamic,
                [3.0, 0.0, 0.0],
            ),
            body(
                "floor",
                Shape::Box {
                    half: [20.0, 1.0, 20.0],
                },
                Motion::Static,
                [0.0; 3],
            ),
        ],
        starts: vec![],
        presentation: Presentation::default(),
        roles: vec![],
        figures: vec![],
        cameras: vec![],
        sound_table: None,
        state_table: None,
    }
}

/// With the drift system as native code, as a cooked block gives the same bits (see
/// `kepler-runtime`'s tests).
pub fn start(project: &Project) -> Runtime {
    with(project, DRIFT)
}

fn with(project: &Project, drift: kepler_sdk::Script) -> Runtime {
    let script = Script::native(drift).expect("the drift script");
    let scripts = BTreeMap::from([("drift".to_string(), (script, 1))]);
    Runtime::new(project, scripts, SEED).expect("the project runs")
}

/// What players send before a tick, by the tick, so that a snapshot goes on the same way.
fn actions(tick: u64) -> Vec<Actions> {
    let push = |player, name: &str, value| Actions {
        player,
        values: BTreeMap::from([(name.to_string(), value)]),
    };
    let mut actions = vec![];
    if tick % 7 == 3 {
        actions.push(push(0, "Push", 0.5));
    }
    if tick % 11 == 5 {
        actions.push(push(1, "Pull", 0.25));
    }
    actions
}

/// Runs one tick with its inputs, and gives the hash of the state.
pub fn step(runtime: &mut Runtime) -> Result<u64, Error> {
    for input in actions(runtime.world().tick()) {
        runtime.input(&input).expect("an action of the project");
    }
    Game::tick(runtime)?;
    runtime.world().hash()
}

pub struct Neutral(Runtime);

impl Neutral {
    pub fn new() -> Self {
        Self(start(&project()))
    }
}

impl Play for Neutral {
    fn ticks(&self) -> u64 {
        TICKS
    }

    fn world(&self) -> &World {
        self.0.world()
    }

    fn world_mut(&mut self) -> &mut World {
        self.0.world_mut()
    }

    /// The header too: it hashes the documents and the bodies, which must not depend on the
    /// platform either.
    fn tick(&mut self) -> Result<u64, Error> {
        let hash = step(&mut self.0)?;
        let header = self.0.header();
        Ok(mix(hash, &[header.content, header.scripts]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn loaded() -> Project {
        let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("run by cargo");
        let folder = Path::new(&manifest).join("../../crates/sim/runtime/tests/project");
        kepler_project::load(&folder).unwrap_or_else(|problems| panic!("{problems:#?}"))
    }

    /// Without it, the scene could drift away from the project that `kepler-runtime` tests.
    #[test]
    fn the_embedded_project_runs_as_the_one_on_disk() {
        let (project, loaded) = (project(), loaded());
        assert_eq!(project.order, loaded.order);
        assert_eq!(project.bodies, loaded.bodies);
        assert_eq!(project.blocks.len(), loaded.blocks.len());
        assert_eq!(project.tick, loaded.tick);
        let theirs = with(&loaded, kepler_runtime_test_drift::SCRIPT);
        let (mut ours, mut theirs) = (start(&project), theirs);
        assert_eq!(ours.header(), theirs.header());
        for _ in 0..TICKS {
            assert_eq!(step(&mut ours).unwrap(), step(&mut theirs).unwrap());
        }
    }

    /// A scene in which nothing happens would compare nothing.
    #[test]
    fn bodies_fall_and_the_region_raises_the_speed() {
        use kepler_physics::Physics;
        use kepler_ugas::AttributeId;

        let mut runtime = start(&project());
        let height = |runtime: &Runtime, name| {
            let physics = runtime.world().part::<Physics>(Physics::NAME);
            physics
                .transform(runtime.entity(name).unwrap())
                .unwrap()
                .position
                .y
        };
        let speed = |runtime: &Runtime| {
            let view = kepler_ugas::view(runtime.world(), runtime.entity("thing-2").unwrap());
            view.unwrap().current(AttributeId::of("Speed")).unwrap()
        };
        let mut raised = 0;
        for _ in 0..TICKS {
            step(&mut runtime).unwrap();
            raised += u32::from(speed(&runtime) == 2.0);
        }
        assert!(runtime.take_failures().is_empty());
        assert!(raised > 10, "{raised}");
        assert_eq!(speed(&runtime), 1.0, "it left the region");
        assert!((height(&runtime, "thing-1") + 8.5).abs() < 0.05);
        // Players pushed and pulled.
        let offset = runtime.values("drift.offset").unwrap()[0];
        assert!(offset != TICKS as f64 && offset.fract() != 0.0, "{offset}");
    }
}
