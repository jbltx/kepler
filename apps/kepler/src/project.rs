//! Any project, as `kepler-project` reads it, run by `kepler-runtime` (decision 0012). The commands
//! know nothing of its game: its documents, input actions and block systems say everything.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

use kepler_content::Kind;
use kepler_cook::{Cook, Store};
use kepler_project::Project;
use kepler_protocol::{InputValue, playtest};
use kepler_replay::{Game, Header, Recorder, why::Explain};
use kepler_runtime::{Actions, Input, MAX_PLAYERS, Runtime, Seat, Seats, Taker};
use kepler_script::{Engine, Script};
use kepler_ugas::{AttributeId, TagId};
use xxhash_rust::xxh3::xxh3_64;

use crate::games::Start;
use crate::play::{self, DONE, FAILED, Failure, Line, Played, read_json, wrong};

/// Of a script that names no seed.
const SEED: u64 = 7;

/// Where a project keeps its playtests.
const PLAYTESTS: &str = "playtests";

/// Names the folder where the CLI cooks, instead of the user's cache folder.
const CACHE: &str = "KEPLER_CACHE";

/// The folder where the CLI cooks the script crates of the project at `project`. The engine owns
/// it, never the project: cook empties part of its build folder, so a project that brought its own,
/// or a link in its place, could have a folder outside it deleted. It is in the user's cache, one
/// per project, named by the hash of the project's full path.
pub(crate) fn cook_folder(project: &Path) -> Result<PathBuf, Failure> {
    let cache = cache_folder(|name| std::env::var_os(name), cfg!(windows)).map_err(wrong)?;
    let project =
        fs::canonicalize(project).map_err(|e| wrong(format!("{}: {e}", project.display())))?;
    let name = xxh3_64(project.as_os_str().as_encoded_bytes());
    Ok(cache.join("cooked").join(format!("{name:016x}")))
}

/// The folder that `KEPLER_CACHE` names, else `kepler` in the user's cache folder, as each system
/// names it, with `var` to read the environment. Never a shared folder such as the temporary one,
/// where another user could have put a link, and never a relative path: run from the project's
/// folder, that would be a folder the project brings.
fn cache_folder(var: impl Fn(&str) -> Option<OsString>, windows: bool) -> Result<PathBuf, String> {
    let var = |name| var(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(folder) = var(CACHE) {
        if folder.is_absolute() {
            return Ok(folder);
        }
        return Err(format!(
            "`{CACHE}` is `{}`: it must be an absolute path",
            folder.display()
        ));
    }
    // A relative one is ignored, as the XDG spec asks.
    let var = |name| var(name).filter(|folder| folder.is_absolute());
    let user = if windows {
        var("LOCALAPPDATA")
    } else {
        var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|home| home.join(".cache")))
    };
    user.map(|folder| folder.join("kepler"))
        .ok_or_else(|| format!("no cache folder to cook in: set `{CACHE}` to an absolute path"))
}

/// The module of the script crate of `manifest`, built by `kepler-cook` in `folder`. It cooks on
/// each read and keeps no module of its own: what the wasm depends on, such as `kepler-sdk`, the
/// lockfile and the toolchain, lies partly outside the crate, and only Cargo knows all of it. Cargo's
/// build folder in `folder` makes a cook of an unchanged crate quick. The bytes come from cook's
/// store, which names a file by its hash and writes it whole before it shows up.
pub(crate) fn cooked(manifest: &Path, folder: &Path, block: &str) -> Result<Vec<u8>, Failure> {
    let failed =
        |e: &dyn std::fmt::Display| wrong(format!("the block `{block}` doesn't cook: {e}"));
    let cook = Cook::new(folder.join("build"), Store::new(folder.join("store")));
    let done = cook.cook(manifest).map_err(|e| failed(&e))?;
    fs::read(&done.path).map_err(|e| failed(&e))
}

/// A project folder with the compiled code of its blocks, ready to start many times.
pub struct Folder {
    project: Project,
    /// By block: its code and the hash of its wasm module, for the replay's header.
    code: BTreeMap<String, (Code, u64)>,
}

/// The systems of a project's blocks as native code, by block, with the hash of each block's
/// module as `kepler play` cooks it: what `kepler build` links into a server. The same as
/// `kepler_player::Natives`, so that one list serves both programs.
pub type Natives = &'static [(&'static str, kepler_sdk::Script, u64)];

/// The code of a block's systems.
#[derive(Clone)]
enum Code {
    /// A wasm module, which runs in the sandbox.
    Wasm(Vec<u8>),
    /// Native code, linked into this program.
    Native(kepler_sdk::Script),
}

/// The project in `path`.
fn loaded(path: &Path) -> Result<Project, Failure> {
    kepler_project::load(path).map_err(|problems| {
        let lines: Vec<String> = problems.iter().map(ToString::to_string).collect();
        wrong(format!("{}: {}", path.display(), lines.join("\n")))
    })
}

/// Whether `path` is a project folder: it holds a `project.toml`.
pub fn is_project(path: &Path) -> bool {
    path.join("project.toml").is_file()
}

/// A running project, and the failures of its systems so far. The runtime can't know the
/// replay's questions, so this answers them. Its inputs are actions, and the seats that a server
/// gives, so that its replay holds both.
pub struct Run(Runtime, Vec<String>, BTreeMap<u32, Actions>);

impl Run {
    /// Each system that failed, with its tick. A failed system changes nothing and the tick goes on.
    pub fn failures(&self) -> &[String] {
        &self.1
    }

    pub fn runtime(&self) -> &Runtime {
        &self.0
    }

    /// The last actions that each player gave the run, which the runtime forgets after each tick.
    /// Only a server reads them: a replay holds each tick's actions.
    pub fn held(&self) -> impl Iterator<Item = &Actions> {
        self.2.values()
    }
}

impl Game for Run {
    const NAME: &'static str = Runtime::NAME;
    type Input = Input;
    type Error = kepler_runtime::Error;

    fn input(&mut self, input: &Input) -> Result<(), Self::Error> {
        self.0.apply(input)?;
        match input {
            Input::Actions(actions) => _ = self.2.insert(actions.player, actions.clone()),
            // What the player before held isn't for the next one of that number.
            Input::Seat(seat) => _ = self.2.remove(&seat.seat),
        }
        Ok(())
    }

    fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
        self.0.tick()?;
        self.1.extend(self.0.take_failures());
        Ok(())
    }

    fn world(&self) -> &kepler_ecs::World {
        self.0.world()
    }

    fn world_mut(&mut self) -> &mut kepler_ecs::World {
        self.0.world_mut()
    }
}

/// The entities of a project have no names yet, so a question names none.
impl Explain for Run {
    fn entity(&self, _name: &str) -> Option<kepler_ecs::Entity> {
        None
    }

    fn name(&self, _entity: kepler_ecs::Entity) -> Option<String> {
        None
    }
}

impl Start for Folder {
    type Game = Run;

    const OPTION: &'static str = "--project";

    fn read(path: &Path) -> Result<Self, Failure> {
        let project = loaded(path)?;
        let mut code = BTreeMap::new();
        for block in project.blocks.iter().filter(|b| !b.systems.is_empty()) {
            let file: PathBuf = match &block.code {
                Some(file) => path.join(file),
                None => {
                    let why = format!("the block `{}` has systems but no code", block.name);
                    return Err(wrong(why));
                }
            };
            let bytes = if file.file_name().is_some_and(|name| name == "Cargo.toml") {
                cooked(&file, &cook_folder(path)?, &block.name)?
            } else {
                fs::read(&file).map_err(|e| wrong(format!("{}: {e}", file.display())))?
            };
            let hash = xxh3_64(&bytes);
            code.insert(block.name.clone(), (Code::Wasm(bytes), hash));
        }
        Ok(Self { project, code })
    }

    fn play(script: &Path, documents: Option<&Path>) -> Result<Played<Input>, Failure> {
        let folder = documents.ok_or_else(|| wrong("say which project to play"))?;
        let from = Self::read(folder)?;
        from.playtest(script, &script.display().to_string())
    }

    fn header(&self, seed: u64) -> Result<Header, Failure> {
        Ok(self.start(seed)?.0.header())
    }

    fn start(&self, seed: u64) -> Result<Run, Failure> {
        let engine = Engine::new();
        let mut scripts = BTreeMap::new();
        for (block, (code, hash)) in &self.code {
            let script = match code {
                Code::Wasm(bytes) => Script::wasm(&engine, bytes),
                Code::Native(script) => Script::native(*script),
            };
            let script =
                script.map_err(|e| wrong(format!("the code of the block `{block}`: {e}")))?;
            scripts.insert(block.clone(), (script, *hash));
        }
        let runtime = Runtime::new(&self.project, scripts, seed)
            .map_err(|e| wrong(format!("the project can't start: {e}")))?;
        Ok(Run(runtime, Vec::new(), BTreeMap::new()))
    }

    fn can_follow(&self, before: &Self) -> Result<(), Failure> {
        if self.project.name != before.project.name {
            let (now, was) = (&self.project.name, &before.project.name);
            return Err(wrong(format!(
                "the project is `{now}`, but the run was of `{was}`"
            )));
        }
        if self.project.tick != before.project.tick {
            return Err(wrong("the project runs other systems, or in another order"));
        }
        Ok(())
    }

    fn run(&self, recorder: &mut Recorder<Run>, steps: &Path) -> Result<Vec<Line>, Failure> {
        let file = steps.display().to_string();
        let steps = playtest::Script::new(None, read_json(steps)?).map_err(wrong)?;
        // The run has its seats already: the replay holds them.
        let mut pressed = Pressed::new(self, &file, None);
        pressed.steps(recorder, steps.steps())
    }
}

impl Folder {
    pub fn project(&self) -> &Project {
        &self.project
    }

    /// The project in `path`, with the systems of its blocks from `natives`, linked into this
    /// program, instead of their code. It runs as [`Start::read`] gives it: the runtime can't tell
    /// them apart.
    ///
    /// # Errors
    /// What is wrong with the project, or a block with systems that `natives` lacks.
    pub fn read_native(path: &Path, natives: Natives) -> Result<Self, Failure> {
        let project = loaded(path)?;
        let mut code = BTreeMap::new();
        for block in project.blocks.iter().filter(|b| !b.systems.is_empty()) {
            let Some((_, script, hash)) = natives.iter().find(|(name, ..)| *name == block.name)
            else {
                return Err(wrong(format!(
                    "the block `{}` has systems, but its code isn't linked into this program: run \
                     `kepler build` again",
                    block.name
                )));
            };
            code.insert(block.name.clone(), (Code::Native(*script), *hash));
        }
        Ok(Self { project, code })
    }

    /// Plays the playtest in `script`, which a failure names as `file`, from tick 0: each player in
    /// a seat as [`Seating`] gives them.
    fn playtest(&self, script: &Path, file: &str) -> Result<Played<Input>, Failure> {
        let script: playtest::Script = read_json(script)?;
        let seed = script.seed().map_or(SEED, |seed| seed.0);
        let mut recorder = Recorder::new(self.start(seed)?, self.header(seed)?, play::EVERY);
        let mut pressed = Pressed::new(self, file, Some(Seating::new(&self.project)));
        pressed.seat(&mut recorder, 0, 0)?;
        let lines = pressed.steps(&mut recorder, script.steps())?;
        Played::end(recorder, lines)
    }

    /// The wasm module of the systems of `block`, if it has any.
    pub fn module(&self, block: &str) -> Option<&[u8]> {
        match self.code.get(block) {
            Some((Code::Wasm(bytes), _)) => Some(bytes.as_slice()),
            Some((Code::Native(_), _)) | None => None,
        }
    }

    /// The same code with the project as it is with other documents, such as those that a hub has
    /// now.
    pub fn with_project(&self, project: Project) -> Self {
        let code = self.code.clone();
        Self { project, code }
    }

    /// The names of the project's input actions, so that a step that sets another fails itself.
    fn actions(&self) -> BTreeSet<&str> {
        let documents = self.project.game.documents.iter();
        let actions = documents.filter(|d| d.kind == Kind::InputAction);
        actions.filter_map(kepler_content::Document::name).collect()
    }
}

/// `kepler play <project>`: plays each playtest of the project's `playtests` folder, in the order of
/// their paths, and prints what each gives. The code of the blocks cooks or loads once.
pub fn playtests(project: &Path) -> Result<u8, Failure> {
    let mut files = Vec::new();
    json_files(&project.join(PLAYTESTS), &mut files)?;
    if files.is_empty() {
        return Err(wrong(format!(
            "{}: the project has no playtest in `{PLAYTESTS}/`. Add a JSON file there, or name \
             a script with --script <file>",
            project.display()
        )));
    }
    files.sort();
    let from = Folder::read(project)?;
    let mut failed = 0;
    for file in &files {
        let name = file
            .strip_prefix(project)
            .unwrap_or(file)
            .display()
            .to_string();
        let named = |Failure(code, why)| Failure(code, format!("{name}: {why}"));
        let played = from.playtest(file, &name).map_err(named)?;
        let verdict = if played.wrong == 0 {
            "passed"
        } else {
            failed += 1;
            "FAILED"
        };
        println!("{name}: {verdict} in {} ticks", played.replay.ticks());
        for line in &played.lines {
            println!("  {line}");
        }
    }
    println!("{} playtests, {failed} failed", files.len());
    Ok(if failed == 0 { DONE } else { FAILED })
}

/// The JSON files in `folder` and the folders in it.
fn json_files(folder: &Path, files: &mut Vec<PathBuf>) -> Result<(), Failure> {
    let failed = |e: std::io::Error| wrong(format!("{}: {e}", folder.display()));
    let entries = match fs::read_dir(folder) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        entries => entries.map_err(failed)?,
    };
    for entry in entries {
        let entry = entry.map_err(failed)?;
        let path = entry.path();
        if entry.file_type().map_err(failed)?.is_dir() {
            json_files(&path, files)?;
        } else if path.extension().is_some_and(|e| e == "json") {
            files.push(path);
        }
    }
    Ok(())
}

/// Seats the players of a playtest as a server seats people who join: player 0 at the start, and
/// each other one when a step first sets their actions, after those below them. Each takes the
/// first role that takes people and has a seat left, as [`Seats::join`] gives it, or watches.
/// `kepler play` and `kepler hub player` seat them so, and give the same hashes.
pub(crate) struct Seating {
    seats: Seats,
    /// The next player to seat.
    next: u32,
}

impl Seating {
    pub(crate) fn new(project: &Project) -> Self {
        Self {
            seats: Seats::new(project),
            next: 0,
        }
    }

    /// The seats to give so that `player`, below [`MAX_PLAYERS`], has one.
    pub(crate) fn up_to(&mut self, player: u32) -> Vec<Input> {
        let mut given = Vec::new();
        while self.next <= player {
            let (seat, role) = self.seats.join(Taker::Person);
            let role = role.map(str::to_owned);
            given.push(Input::Seat(Seat { seat, role }));
            self.next += 1;
        }
        given
    }
}

/// What an `expect` step reads of a run: the instances of its placements, their attributes, and
/// the tags that `tags` names.
pub(crate) struct Looked<'a> {
    pub run: &'a Run,
    pub tags: &'a BTreeSet<String>,
}

impl Looked<'_> {
    fn view(&self, instance: &str) -> Option<kepler_ugas::View<'_>> {
        let entity = self.run.runtime().entity(instance)?;
        kepler_ugas::view(self.run.world(), entity)
    }
}

impl kepler_hub::Instances for Looked<'_> {
    fn has(&self, instance: &str) -> bool {
        self.run.runtime().entity(instance).is_some()
    }

    fn attribute(&self, instance: &str, name: &str) -> Option<f64> {
        let view = self.view(instance)?;
        if !view.attributes().any(|attribute| attribute == name) {
            return None;
        }
        view.current(AttributeId::of(name))
    }

    fn tag(&self, instance: &str, tag: &str) -> Option<bool> {
        if !self.tags.contains(tag) {
            return None;
        }
        // As UGAS matches tags: who holds `State.Dead` holds `State`.
        Some(self.view(instance)?.all_tag_count(TagId::of(tag)) > 0)
    }
}

/// The tags of the project's `GameplayTag` documents, with those that hold others, such as `State`
/// for `State.Dead`: what an `expect` step may name.
pub(crate) fn tags(project: &Project) -> BTreeSet<String> {
    let mut tags = BTreeSet::new();
    let documents = project.game.documents.iter();
    for document in documents.filter(|d| d.kind == Kind::GameplayTag) {
        texts(&document.value, "tag", &mut tags);
    }
    for tag in tags.clone() {
        let ends = tag.match_indices('.').map(|(end, _)| tag[..end].to_owned());
        tags.extend(ends);
    }
    tags
}

/// Collects each text with this key.
fn texts(value: &kepler_content::Value, key: &str, found: &mut BTreeSet<String>) {
    for item in value.as_list().unwrap_or_default() {
        texts(item, key, found);
    }
    for (name, value) in value.as_map().iter().flat_map(|map| map.iter()) {
        match value.as_text() {
            Some(text) if name == key => {
                found.insert(text.into());
            }
            _ => texts(value, key, found),
        }
    }
}

/// The actions that `role` may send: those of its sets and its own. All in a project without
/// roles, as the runtime takes them.
pub fn role_actions(project: &Project, role: &str) -> BTreeSet<String> {
    if project.roles.is_empty() {
        let documents = project.game.documents.iter();
        let actions = documents.filter(|d| d.kind == Kind::InputAction);
        let names = actions.filter_map(kepler_content::Document::name);
        return names.map(str::to_owned).collect();
    }
    let Some(role) = project.roles.iter().find(|r| r.name == role) else {
        return BTreeSet::new();
    };
    let mut actions: BTreeSet<String> = role.actions.iter().cloned().collect();
    let in_role = |name: &str| role.sets.iter().any(|set| set == name);
    let documents = project.game.documents.iter();
    let sets = documents.filter(|d| d.kind == Kind::InputActionSet);
    let sets = sets.filter(|d| d.name().is_some_and(in_role));
    let lists = sets.filter_map(|d| d.value.as_map()?.get("actions")?.as_list());
    let names = lists.flatten().filter_map(kepler_content::Value::as_text);
    actions.extend(names.map(str::to_owned));
    actions
}

/// What an agent senses that plays as `player` in `role`: the tick, its seat, the actions it may
/// send and the entities its role controls.
pub fn sight(
    project: &Project,
    (player, role): (u32, &str),
    world: &kepler_ecs::World,
) -> serde_json::Value {
    serde_json::json!({
        "tick": world.tick(),
        "player": player,
        "role": role,
        "actions": role_actions(project, role),
        "controls": controlled(project, role, world),
    })
}

/// A general view of the entities that `role` controls, as the project's roles name them: by the
/// instance of a placement or by a controller. The runtime spawns one entity for each placement,
/// in the order of the scenes and their placements, so the placement's index finds its entity.
/// Each gives its instance, its controller and the current value of each attribute.
pub fn controlled(
    project: &Project,
    role: &str,
    world: &kepler_ecs::World,
) -> Vec<serde_json::Value> {
    let Some(role) = project.roles.iter().find(|r| r.name == role) else {
        return Vec::new();
    };
    let placements = project.game.scenes.iter().flat_map(|s| &s.placements);
    let mut seen = Vec::new();
    for (index, placement) in (0u32..).zip(placements) {
        let named = |name: &str| role.controls.iter().any(|c| c == name);
        if !placement.instance.as_deref().is_some_and(named) && !named(&placement.controller) {
            continue;
        }
        // The first generation of an index is 1: see `kepler_ecs::Entity`.
        let entity = kepler_ecs::Entity::from_bits(1 << 32 | u64::from(index));
        let Some(view) = kepler_ugas::view(world, entity) else {
            continue;
        };
        let attributes: serde_json::Map<String, serde_json::Value> = view
            .attributes()
            .map(|name| {
                let value = view.current(kepler_ugas::AttributeId::of(name));
                (name.to_owned(), serde_json::json!(value))
            })
            .collect();
        seen.push(serde_json::json!({
            "instance": placement.instance,
            "controller": placement.controller,
            "attributes": attributes,
        }));
    }
    seen
}

/// Runs the steps of a playtest. An action that a step sets keeps its value until a step sets it
/// again, as a key stays down, so each tick sends it.
struct Pressed<'a> {
    actions: BTreeSet<&'a str>,
    tags: BTreeSet<String>,
    /// The playtest, as a failed expectation names it.
    file: &'a str,
    /// `None` if the run has its seats already.
    seating: Option<Seating>,
}

impl<'a> Pressed<'a> {
    fn new(folder: &'a Folder, file: &'a str, seating: Option<Seating>) -> Self {
        Self {
            actions: folder.actions(),
            tags: tags(&folder.project),
            file,
            seating,
        }
    }

    /// Gives `player`, and each player below them, a seat if they have none yet.
    fn seat(
        &mut self,
        recorder: &mut Recorder<Run>,
        player: u32,
        step: usize,
    ) -> Result<(), Failure> {
        let Some(seating) = &mut self.seating else {
            return Ok(());
        };
        for seat in seating.up_to(player) {
            let failed = |e: kepler_runtime::Error| wrong(format!("step {step}: {e}"));
            recorder.input(seat).map_err(failed)?;
        }
        Ok(())
    }

    fn steps(
        &mut self,
        recorder: &mut Recorder<Run>,
        steps: &[playtest::Step],
    ) -> Result<Vec<Line>, Failure> {
        let mut held: BTreeMap<u32, BTreeMap<String, f64>> = BTreeMap::new();
        let mut clock = kepler_hub::Clock::default();
        let first = recorder.tick();
        let mut lines = vec![];
        for (number, step) in (1..).zip(steps) {
            let fail = |why: String| wrong(format!("step {number}: {why}"));
            match step {
                playtest::Step::Set(set) => {
                    if set.player >= MAX_PLAYERS {
                        let why = format!(
                            "player {} is too many: at most {MAX_PLAYERS} play",
                            set.player
                        );
                        return Err(fail(why));
                    }
                    // No actions hold nothing and seat nobody, as on the hub, which hears of a
                    // player only through an action.
                    if set.set.is_empty() {
                        continue;
                    }
                    let values = held.entry(set.player).or_default();
                    for (action, value) in &set.set {
                        let InputValue::One(value) = value else {
                            let action = action.as_str();
                            return Err(fail(format!("the action `{action}` takes one number")));
                        };
                        let action = action.as_str();
                        if !self.actions.contains(action) {
                            let why = format!("the project has no InputAction named {action}");
                            return Err(fail(why));
                        }
                        values.insert(action.to_owned(), *value);
                    }
                    self.seat(recorder, set.player, number)?;
                }
                playtest::Step::Advance(step) => {
                    let ticks = clock.advance(step.advance);
                    let ticks = ticks.and_then(|ticks| first.checked_add(ticks));
                    let end =
                        ticks.ok_or_else(|| fail("the run would outlast the clock".into()))?;
                    while recorder.tick() < end {
                        for (player, values) in &held {
                            let input = Actions {
                                player: *player,
                                values: values.clone(),
                            };
                            let input = input.into();
                            recorder.input(input).map_err(|e| fail(e.to_string()))?;
                        }
                        recorder.advance(1).map_err(|e| fail(e.to_string()))?;
                    }
                    if let Some(first) = recorder.game().failures().first() {
                        return Err(Failure(play::FAILED, format!("step {number}: {first}")));
                    }
                }
                playtest::Step::Observe(step) => {
                    let hash = recorder.game().world().hash();
                    lines.push(Line::Label {
                        tick: recorder.tick(),
                        label: step.observe.as_str().to_owned(),
                        hash: hash.map_err(|e| fail(e.to_string()))?,
                    });
                }
                playtest::Step::Expect(expect) => {
                    let looked = Looked {
                        run: recorder.game(),
                        tags: &self.tags,
                    };
                    let unmet = kepler_hub::unmet(&looked, expect).map_err(fail)?;
                    lines.extend(unmet.into_iter().map(|why| Line::Unmet {
                        file: self.file.to_owned(),
                        tick: recorder.tick(),
                        step: number,
                        why,
                    }));
                }
                _ => {
                    let why =
                        "a project only takes `set`, `advance`, `observe` and `expect` here yet";
                    return Err(fail(why.into()));
                }
            }
        }
        Ok(lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `name` in a folder that is absolute on this system.
    fn at(name: &str) -> String {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(name)
            .to_str()
            .unwrap()
            .to_owned()
    }

    fn cache(vars: &[(&str, &str)], windows: bool) -> Result<PathBuf, String> {
        let var = |name: &str| {
            vars.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| OsString::from(v))
        };
        cache_folder(var, windows)
    }

    #[test]
    fn the_cache_folder_is_the_users_own() {
        let (k, x, h, l) = (at("k"), at("x"), at("h"), at("l"));
        let all = [
            ("KEPLER_CACHE", k.as_str()),
            ("XDG_CACHE_HOME", x.as_str()),
            ("HOME", h.as_str()),
            ("LOCALAPPDATA", l.as_str()),
        ];
        let path = |p: &str| Ok(PathBuf::from(p));
        assert_eq!(cache(&all, false), path(&k));
        assert_eq!(cache(&all[1..], false), Ok(Path::new(&x).join("kepler")));
        assert_eq!(
            cache(&all[2..], false),
            Ok(Path::new(&h).join(".cache/kepler"))
        );
        assert_eq!(cache(&all[1..], true), Ok(Path::new(&l).join("kepler")));
        // An empty one counts as missing.
        let empty = [("KEPLER_CACHE", ""), ("XDG_CACHE_HOME", ""), ("HOME", &h)];
        assert_eq!(
            cache(&empty, false),
            Ok(Path::new(&h).join(".cache/kepler"))
        );
        // Never the temporary folder.
        assert!(cache(&[], false).is_err());
        assert_eq!(cache(&all[..3], true), path(&k));
        assert!(cache(&all[1..3], true).is_err());
    }

    #[test]
    fn a_relative_cache_folder_is_never_used() {
        let h = at("h");
        // Refused, not replaced: the user asked for it.
        let relative = [("KEPLER_CACHE", "cache"), ("HOME", h.as_str())];
        let refused = cache(&relative, false).unwrap_err();
        assert!(refused.contains("absolute"), "{refused}");
        // Ignored, as the XDG spec asks.
        let xdg = [("XDG_CACHE_HOME", ".kepler"), ("HOME", h.as_str())];
        assert_eq!(cache(&xdg, false), Ok(Path::new(&h).join(".cache/kepler")));
        assert!(cache(&[("HOME", "home")], false).is_err());
        assert!(cache(&[("LOCALAPPDATA", "local")], true).is_err());
    }

    #[test]
    fn a_missing_project_has_no_cook_folder() {
        let missing = Path::new(env!("CARGO_MANIFEST_DIR")).join("no-such-project");
        assert!(cook_folder(&missing).is_err());
    }
}
