//! Any project, run by `kepler-runtime` and shown with nothing of its game (decision 0012): its
//! bodies are drawn where physics has them, its screens read the runtime's resources by their own
//! names, and the session says how often the world started again and how it ended.

use crate::show::{Seen, Show};
use kepler_ecs::Entity;
use kepler_math::{Quat, Transform, Vec3};
use kepler_physics::Physics;
use kepler_project::{Motion, Project, Shape};
use kepler_render::{Material, Thing};
use kepler_replay::Game;
use kepler_runtime::{Actions, OUTCOME, Runtime, Session};
use kepler_script::{Script, Values as Resource};
use kepler_ugas::Anchor;
use kepler_ui::{Names, Screen, Values};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The scripts of the project's blocks, new for each start, by block, each with its hash.
pub type Scripts = Box<dyn Fn() -> Result<BTreeMap<String, (Script, u64)>, String>>;

/// The systems of a project's blocks as native code, by block: what `kepler build` links into the
/// player of a project.
pub type Natives = &'static [(&'static str, kepler_sdk::Script)];

/// The flag of an outcome that is for the player of this show.
const MINE: &str = "session.outcome.mine";

const STILL: [u8; 3] = [150, 150, 140];
const MOVING: [u8; 3] = [69, 123, 157];
const FOCUS: [u8; 3] = [231, 111, 81];
/// The radius of the mark of a followed placement that has no body, in metres.
const MARK: f32 = 0.25;

/// The runtime of a project, with the actions that each player holds. The runtime forgets the
/// actions after each tick, so a playtest sends the held ones again at each tick (`kepler play`).
/// The player sends an input only when a key changes, so this sends the held ones before each tick.
pub struct Played {
    runtime: Runtime,
    /// By player, the last actions that it sent.
    held: BTreeMap<u32, Actions>,
}

impl Played {
    fn new(runtime: Runtime) -> Self {
        Self {
            runtime,
            held: BTreeMap::new(),
        }
    }
}

impl Played {
    pub fn runtime(&self) -> &Runtime {
        &self.runtime
    }
}

impl Game for Played {
    const NAME: &'static str = Runtime::NAME;
    type Input = Actions;
    type Error = kepler_runtime::Error;

    fn input(&mut self, input: &Actions) -> Result<(), Self::Error> {
        self.runtime.input(input)?;
        self.held.insert(input.player, input.clone());
        Ok(())
    }

    fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
        for held in self.held.values() {
            self.runtime
                .input(held)
                .expect("the runtime took these actions before");
        }
        self.runtime.tick()
    }

    fn world(&self) -> &kepler_ecs::World {
        self.runtime.world()
    }

    fn world_mut(&mut self) -> &mut kepler_ecs::World {
        self.runtime.world_mut()
    }
}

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

    pub fn project(&self) -> &Project {
        &self.project
    }

    /// The instance that the camera follows: the one that the project's first camera follows,
    /// or else the first body that the first role controls, in the project's order, as `Player`
    /// picks the first seen focus. Without such a body, the first instance that the role controls.
    fn focus(&self) -> Option<&str> {
        if let Some(follow) = self
            .project
            .cameras
            .first()
            .and_then(|c| c.follow.as_deref())
        {
            return Some(follow);
        }
        let controls = &self.project.roles.first()?.controls;
        self.project
            .bodies
            .iter()
            .map(|body| body.placement.as_str())
            .find(|placement| controls.iter().any(|c| c == placement))
            .or_else(|| controls.first().map(String::as_str))
    }

    /// Where the placement `instance` is when it has no body: at its anchor, turned as it was
    /// placed. `None` for a placement without a position, which is nowhere.
    fn placed(&self, runtime: &Runtime, entity: Entity, instance: &str) -> Option<Transform> {
        let placement = self
            .project
            .game
            .scenes
            .iter()
            .flat_map(|scene| &scene.placements)
            .find(|p| p.instance.as_deref() == Some(instance))?;
        let anchors = runtime.world().read::<Anchor>();
        let [x, y, z] = anchors
            .get(entity)
            .map(|anchor| anchor.position)
            .or(placement.position)?;
        let rotation = placement
            .rotation
            .map_or(Quat::IDENTITY, |[x, y, z, w]| Quat {
                x: small(x),
                y: small(y),
                z: small(z),
                w: small(w),
            });
        Some(Transform {
            position: Vec3::new(small(x), small(y), small(z)),
            rotation,
        })
    }
}

/// Physics is in `f32`, and so is the picture.
#[expect(clippy::cast_possible_truncation, reason = "a place in metres")]
fn small(number: f64) -> f32 {
    number as f32
}

/// The value of an environment variable, if it is set.
type Var<'a> = dyn Fn(&str) -> Option<std::ffi::OsString> + 'a;

/// Names the folder where the player cooks, as it does for `kepler play`.
const CACHE: &str = "KEPLER_CACHE";

/// The project in `folder`, ready to show from `seed`, and its screens. Each block with systems
/// brings its code: a wasm file, or a script crate that is cooked here.
///
/// # Errors
/// What is wrong with the project, its code or its screens.
pub fn open(folder: &Path, seed: u64) -> Result<(ProjectShow, Vec<Screen>), String> {
    open_with(folder, seed, &|name| std::env::var_os(name))
}

/// [`open`], with `var` for the environment's variables.
fn open_with(
    folder: &Path,
    seed: u64,
    var: &Var<'_>,
) -> Result<(ProjectShow, Vec<Screen>), String> {
    let project = loaded(folder)?;
    let scripts = wasm_scripts(folder, &project, var)?;
    shown(folder, project, scripts, seed)
}

/// The project in `folder`, as [`open`] gives it, but with the systems of its blocks from
/// `natives`, linked into this program, instead of their code. Both give the same state for the
/// same inputs: the runtime can't tell them apart.
///
/// # Errors
/// What is wrong with the project or its screens, or a block with systems that `natives` lacks.
pub fn open_native(
    folder: &Path,
    seed: u64,
    natives: Natives,
) -> Result<(ProjectShow, Vec<Screen>), String> {
    let project = loaded(folder)?;
    let mut linked = BTreeMap::new();
    for block in project.blocks.iter().filter(|b| !b.systems.is_empty()) {
        let Some((_, script)) = natives.iter().find(|(name, _)| *name == block.name) else {
            return Err(format!(
                "the block `{}` has systems, but its code isn't linked into this player: run \
                 `kepler build` again",
                block.name
            ));
        };
        // The header of a replay names the code by this hash: native code has no bytes to hash,
        // so the name of its block stands for it.
        let hash = xxhash_rust::xxh3::xxh3_64(format!("native:{}", block.name).as_bytes());
        linked.insert(block.name.clone(), (*script, hash));
    }
    let scripts: Scripts = Box::new(move || {
        let mut scripts = BTreeMap::new();
        for (block, (script, hash)) in &linked {
            let script = Script::native(*script)
                .map_err(|e| format!("the code of the block `{block}`: {e}"))?;
            scripts.insert(block.clone(), (script, *hash));
        }
        Ok(scripts)
    });
    shown(folder, project, scripts, seed)
}

/// The project in `folder`.
fn loaded(folder: &Path) -> Result<Project, String> {
    kepler_project::load(folder).map_err(|problems| {
        let lines: Vec<String> = problems.iter().map(ToString::to_string).collect();
        format!("{}: {}", folder.display(), lines.join("\n"))
    })
}

/// The scripts of the blocks of `project`, from their code: a wasm file, or a script crate that is
/// cooked here.
fn wasm_scripts(folder: &Path, project: &Project, var: &Var<'_>) -> Result<Scripts, String> {
    let mut code = BTreeMap::new();
    for block in project.blocks.iter().filter(|b| !b.systems.is_empty()) {
        let Some(file) = &block.code else {
            return Err(format!(
                "the block `{}` has systems but no code",
                block.name
            ));
        };
        let file = folder.join(file);
        let bytes = if file.file_name().is_some_and(|name| name == "Cargo.toml") {
            cooked(&file, &cook_folder(folder, var)?, &block.name)?
        } else {
            std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?
        };
        let hash = xxhash_rust::xxh3::xxh3_64(&bytes);
        code.insert(block.name.clone(), (bytes, hash));
    }
    let scripts: Scripts = Box::new(move || {
        let engine = kepler_script::Engine::new();
        let mut scripts = BTreeMap::new();
        for (block, (bytes, hash)) in &code {
            let script = Script::wasm(&engine, bytes)
                .map_err(|e| format!("the code of the block `{block}`: {e}"))?;
            scripts.insert(block.clone(), (script, *hash));
        }
        Ok(scripts)
    });
    Ok(scripts)
}

/// The project with `scripts`, ready to show from `seed`, and its screens.
fn shown(
    folder: &Path,
    project: Project,
    scripts: Scripts,
    seed: u64,
) -> Result<(ProjectShow, Vec<Screen>), String> {
    let mut texts = vec![];
    for path in &project.presentation.screens {
        let file = folder.join(path);
        let text =
            std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        texts.push((path.to_string_lossy().into_owned(), text));
    }
    let show = ProjectShow::new(project, scripts, seed)?;
    let texts: Vec<(&str, &str)> = texts
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect();
    let screens = show.screens(&texts)?;
    Ok((show, screens))
}

/// The module of the script crate of `manifest`, cooked in `folder`. Cargo's build folder there
/// makes a cook of an unchanged crate quick.
fn cooked(manifest: &Path, folder: &Path, block: &str) -> Result<Vec<u8>, String> {
    let failed = |e: &dyn std::fmt::Display| format!("the block `{block}` doesn't cook: {e}");
    let cook = kepler_cook::Cook::new(
        folder.join("build"),
        kepler_cook::Store::new(folder.join("store")),
    );
    let done = cook.cook(manifest).map_err(|e| failed(&e))?;
    std::fs::read(&done.path).map_err(|e| failed(&e))
}

/// The folder where `kepler play` cooks the project in `project`, so that both share a cook: in
/// `KEPLER_CACHE`, else in the user's cache folder, named by the hash of the project's full path.
/// Never a folder that the project brings, as a cook empties part of it, and never a relative one.
fn cook_folder(project: &Path, var: &Var<'_>) -> Result<PathBuf, String> {
    let var = |name| {
        var(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|folder| folder.is_absolute())
    };
    let user = if cfg!(windows) {
        var("LOCALAPPDATA")
    } else {
        var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|home| home.join(".cache")))
    };
    let cache = var(CACHE)
        .or_else(|| user.map(|folder| folder.join("kepler")))
        .ok_or_else(|| format!("no cache folder to cook in: set `{CACHE}` to an absolute path"))?;
    let project =
        std::fs::canonicalize(project).map_err(|e| format!("{}: {e}", project.display()))?;
    let name = xxhash_rust::xxh3::xxh3_64(project.as_os_str().as_encoded_bytes());
    Ok(cache.join("cooked").join(format!("{name:016x}")))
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
    type Game = Played;

    fn start(&mut self) -> Played {
        // `new` started it once with these scripts, and a start depends on nothing else.
        let scripts = (self.scripts)().expect("the scripts made the project start before");
        Played::new(
            Runtime::new(&self.project, scripts, self.seed).expect("the project started before"),
        )
    }

    fn see(&mut self, runtime: &Played) -> Vec<Seen> {
        let runtime = runtime.runtime();
        let physics = runtime.world().part::<Physics>(Physics::NAME);
        let focus = self
            .focus()
            .and_then(|instance| Some((runtime.entity(instance)?, instance)));
        let mut seen = vec![];
        for body in &self.project.bodies {
            let Some(entity) = runtime.entity(&body.placement) else {
                continue;
            };
            let Some(at) = physics.transform(entity) else {
                continue;
            };
            let is_focus = focus.is_some_and(|(focus, _)| focus == entity);
            let color = match (is_focus, body.motion) {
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
            one.is_focus = is_focus;
            seen.push(one);
        }
        // What the camera follows may have no body: a mark shows where it is, and the camera
        // follows the mark.
        if let Some((entity, instance)) = focus
            && !seen.iter().any(|one| one.is_focus)
            && let Some(at) = self.placed(runtime, entity, instance)
        {
            let thing = Thing {
                shape: kepler_render::Shape::Sphere { radius: MARK },
                at,
                color: FOCUS,
                squares: false,
                material: Material::PLAIN,
                glow: 0.0,
            };
            let mut one = Seen::thing(entity, 0, thing);
            one.is_focus = true;
            seen.push(one);
        }
        seen
    }

    fn places(&self, runtime: &Played) -> BTreeMap<Entity, Vec3> {
        let runtime = runtime.runtime();
        let physics = runtime.world().part::<Physics>(Physics::NAME);
        let mut places: BTreeMap<Entity, Vec3> = self
            .project
            .bodies
            .iter()
            .filter_map(|body| {
                let entity = runtime.entity(&body.placement)?;
                Some((entity, physics.transform(entity)?.position))
            })
            .collect();
        if let Some(instance) = self.focus()
            && let Some(entity) = runtime.entity(instance)
            && !places.contains_key(&entity)
            && let Some(at) = self.placed(runtime, entity, instance)
        {
            places.insert(entity, at.position);
        }
        places
    }

    fn status(&self, runtime: &Played) -> String {
        let runtime = runtime.runtime();
        let session = runtime.session();
        let mut status = format!("{} | tick {}", runtime.name(), runtime.world().tick());
        if session.resets > 0 {
            status.push_str(&format!(" | started again {}", session.resets));
        }
        status
    }

    fn result(&self, runtime: &Played) -> Option<String> {
        let runtime = runtime.runtime();
        runtime.session().outcome.map(|outcome| outcome.label)
    }

    fn values(&self, runtime: &Played) -> Values {
        let runtime = runtime.runtime();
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
        let controlled = runtime.runtime().entity("thing-1").unwrap();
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
        let floor = runtime.runtime().entity("floor").unwrap();
        let floor = seen.iter().find(|s| s.key.0 == floor).unwrap();
        assert_eq!(
            floor.thing.shape,
            kepler_render::Shape::Box {
                half: Vec3::new(20.0, 1.0, 20.0)
            }
        );
        assert_eq!(floor.thing.color, STILL);
        let pushed = runtime.runtime().entity("thing-2").unwrap();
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
        assert_eq!(focus, [runtime.runtime().entity("thing-1").unwrap()]);
        let second = runtime.runtime().entity("thing-2").unwrap();
        let second = seen.iter().find(|s| s.key.0 == second).unwrap();
        assert_eq!(second.thing.color, MOVING);
    }

    /// The project's first camera names what it follows, and that is the focus.
    #[test]
    fn the_camera_follows_what_its_rig_names() {
        let mut show = show(false);
        show.project.cameras.push(kepler_project::Camera {
            name: "watch".into(),
            follow: Some("thing-2".into()),
            position: [0.0, 6.0, -10.0],
            rotation: [0.0; 3],
            zoom: 1.0,
            controls: vec![],
        });
        let mut runtime = show.start();
        runtime.tick().unwrap();
        let focus: Vec<_> = show
            .see(&runtime)
            .iter()
            .filter(|s| s.is_focus)
            .map(|s| s.key.0)
            .collect();
        assert_eq!(focus, [runtime.runtime().entity("thing-2").unwrap()]);
    }

    /// A camera may follow a placement that has no body: the focus is a mark where the placement
    /// is, not the origin.
    #[test]
    fn the_camera_follows_a_placement_without_a_body() {
        let mut show = show(false);
        show.project
            .bodies
            .retain(|body| body.placement != "thing-2");
        show.project.cameras.push(kepler_project::Camera {
            name: "watch".into(),
            follow: Some("thing-2".into()),
            position: [0.0, 6.0, -10.0],
            rotation: [0.0; 3],
            zoom: 1.0,
            controls: vec![],
        });
        let mut runtime = show.start();
        runtime.tick().unwrap();
        let seen = show.see(&runtime);
        let focus: Vec<_> = seen.iter().filter(|s| s.is_focus).collect();
        assert_eq!(focus.len(), 1);
        let thing_2 = runtime.runtime().entity("thing-2").unwrap();
        assert_eq!(focus[0].key.0, thing_2);
        assert_eq!(focus[0].thing.at.position, Vec3::new(2.0, 0.0, 0.0));
        assert_eq!(show.places(&runtime)[&thing_2], Vec3::new(2.0, 0.0, 0.0));
    }

    /// `open` reads the project, then the code of its blocks, and says what keeps it from starting.
    #[test]
    fn open_says_why_a_project_cant_be_shown() {
        let missing = folder().join("no-such-project");
        let Err(said) = open(&missing, SEED) else {
            panic!("a folder without a project opened");
        };
        assert!(said.contains("no-such-project"), "{said}");
        // The test project's module is empty: the loader only checks that it is there.
        let Err(said) = open(&folder(), SEED) else {
            panic!("an empty module started");
        };
        assert!(said.starts_with("the code of the block `drift`"), "{said}");
    }

    /// A copy of the test project in a new folder named by `name`, whose block's code is at `code`.
    fn copy(name: &str, code: &str) -> PathBuf {
        fn copy_all(from: &Path, to: &Path) {
            std::fs::create_dir_all(to).unwrap();
            for entry in std::fs::read_dir(from).unwrap() {
                let entry = entry.unwrap();
                let to = to.join(entry.file_name());
                if entry.file_type().unwrap().is_dir() {
                    copy_all(&entry.path(), &to);
                } else {
                    std::fs::copy(entry.path(), to).unwrap();
                }
            }
        }
        let to = std::env::temp_dir().join(format!("kepler-open-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&to);
        copy_all(&folder(), &to);
        let manifest = to.join("project.toml");
        let text = std::fs::read_to_string(&manifest).unwrap();
        let text = text.replace("blocks/drift/drift.wasm", code);
        std::fs::write(&manifest, text).unwrap();
        to
    }

    /// Only `var` names these variables.
    fn vars(set: &[(&str, &str)]) -> impl Fn(&str) -> Option<std::ffi::OsString> + use<> {
        let set: BTreeMap<String, String> = set
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |name| set.get(name).map(Into::into)
    }

    /// The player cooks where `kepler play` does: in `KEPLER_CACHE`, else in the user's cache
    /// folder, never in a relative one, and in a folder of its own for each project.
    #[test]
    fn a_project_cooks_in_the_cache_folder() {
        let project = folder();
        let named = |set: &[(&str, &str)]| cook_folder(&project, &vars(set));
        let cache = named(&[("KEPLER_CACHE", "/cache"), ("HOME", "/home/me")]).unwrap();
        assert!(cache.starts_with("/cache/cooked"), "{}", cache.display());
        let other = cook_folder(&project.join("input"), &vars(&[("KEPLER_CACHE", "/cache")]));
        assert_ne!(other.unwrap(), cache, "each project cooks apart");
        if !cfg!(windows) {
            let home = named(&[("KEPLER_CACHE", "cache"), ("HOME", "/home/me")]).unwrap();
            assert!(home.starts_with("/home/me/.cache/kepler/cooked"));
            let xdg = named(&[("XDG_CACHE_HOME", "/xdg"), ("HOME", "/home/me")]).unwrap();
            assert!(xdg.starts_with("/xdg/kepler/cooked"));
            let empty = named(&[("XDG_CACHE_HOME", ""), ("HOME", "/home/me")]).unwrap();
            assert!(empty.starts_with("/home/me/.cache/kepler"));
        }
        let none = named(&[]).unwrap_err();
        assert!(none.contains("KEPLER_CACHE"), "{none}");
        let missing = project.join("no-such-project");
        let gone = cook_folder(&missing, &vars(&[("KEPLER_CACHE", "/cache")])).unwrap_err();
        assert!(gone.contains("no-such-project"), "{gone}");
    }

    /// A block whose code is a script crate is cooked, and a crate that doesn't cook is named.
    #[test]
    fn a_block_that_does_not_cook_is_named() {
        let manifest = "blocks/drift/systems/drift/Cargo.toml";
        let project = copy("uncooked", manifest);
        std::fs::write(project.join(manifest), "not a manifest").unwrap();
        let cache = std::env::temp_dir().join(format!("kepler-open-cache-{}", std::process::id()));
        let cache = cache.to_str().unwrap();
        let Err(said) = open_with(&project, SEED, &vars(&[("KEPLER_CACHE", cache)])) else {
            panic!("a broken crate cooked");
        };
        assert!(said.starts_with("the block `drift` doesn't cook"), "{said}");
        let Err(said) = open_with(&project, SEED, &vars(&[])) else {
            panic!("it cooked without a cache folder");
        };
        assert!(said.contains("no cache folder"), "{said}");
    }

    /// `open` gives the project with its code and its screens, ready to play.
    #[test]
    fn a_project_opens_with_its_code_and_screens() {
        let source = folder().join("blocks/drift/systems/drift/Cargo.toml");
        let cache = std::env::temp_dir().join("kepler-player-cook-drift");
        let wasm = cooked(&source, &cache, "drift").unwrap();
        let project = copy("opened", "blocks/drift/drift.wasm");
        std::fs::write(project.join("blocks/drift/drift.wasm"), wasm).unwrap();
        let manifest = project.join("project.toml");
        let mut text = std::fs::read_to_string(&manifest).unwrap();
        text.push_str("\n[presentation]\nscreens = [\"ui/hud.json\"]\n");
        std::fs::write(&manifest, text).unwrap();
        let screen =
            r#"{"kind": "Screen", "name": "Hud", "root": {"text": "Offset {drift.offset}"}}"#;
        std::fs::create_dir_all(project.join("ui")).unwrap();
        std::fs::write(project.join("ui/hud.json"), screen).unwrap();
        let (mut show, screens) = open(&project, SEED).unwrap();
        assert_eq!(screens.len(), 1);
        assert_eq!(show.project().name, "drift-field");
        let mut played = show.start();
        for _ in 0..5 {
            played.tick().unwrap();
        }
        assert_eq!(played.world_mut().tick(), 5);
        assert_eq!(
            texts(&screens[0].show(&show.values(&played)).unwrap()),
            ["Offset 5"]
        );
        // Without its screen, the project says which file is missing.
        std::fs::remove_file(project.join("ui/hud.json")).unwrap();
        let Err(said) = open(&project, SEED) else {
            panic!("a missing screen opened");
        };
        assert!(said.contains("hud.json"), "{said}");
    }

    /// A native build plays the same game as the wasm sandbox: the same hash at each tick, over a
    /// few thousand ticks and with a player's input.
    #[test]
    fn native_code_plays_with_the_bits_of_the_cooked_code() {
        const NATIVES: Natives = &[("drift", kepler_runtime_test_drift::SCRIPT)];
        let source = folder().join("blocks/drift/systems/drift/Cargo.toml");
        let cache = std::env::temp_dir().join("kepler-player-cook-drift");
        let wasm = cooked(&source, &cache, "drift").unwrap();
        let project = copy("native", "blocks/drift/drift.wasm");
        std::fs::write(project.join("blocks/drift/drift.wasm"), wasm).unwrap();
        let (mut sandboxed, _) = open(&project, SEED).unwrap();
        let (mut native, _) = open_native(&project, SEED, NATIVES).unwrap();
        let (mut sandboxed, mut native) = (sandboxed.start(), native.start());
        for tick in 0..3000_u32 {
            if tick % 7 == 0 {
                let push = Actions {
                    player: 0,
                    values: BTreeMap::from([("Push".to_owned(), f64::from(tick % 5))]),
                };
                sandboxed.input(&push).unwrap();
                native.input(&push).unwrap();
            }
            sandboxed.tick().unwrap();
            native.tick().unwrap();
            assert_eq!(
                native.world().hash().unwrap(),
                sandboxed.world().hash().unwrap(),
                "tick {tick}"
            );
        }
        assert!(native.runtime().values("drift.offset").unwrap()[0] > 3000.0);
    }

    /// A block with systems that the native build didn't link can't play.
    #[test]
    fn a_native_build_names_the_block_it_lacks() {
        let Err(said) = open_native(&folder(), SEED, &[]) else {
            panic!("a project opened without its block's code");
        };
        assert!(said.starts_with("the block `drift` has systems"), "{said}");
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
