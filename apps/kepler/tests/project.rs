//! `kepler play <project>` runs any project through the runtime, and `kepler replay` checks the
//! run. The project in `tests/projects/still` names no game.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU32, Ordering::SeqCst},
};

use serde_json::{Value, json};

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "project-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, SeqCst)
        );
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }

    fn write(&self, file: &str, value: &Value) -> String {
        let path = self.0.join(file);
        fs::write(&path, value.to_string()).unwrap();
        path.to_str().unwrap().to_owned()
    }

    fn path(&self, file: &str) -> String {
        self.0.join(file).to_str().unwrap().to_owned()
    }

    /// A copy of the neutral project, with `name` in its project.toml.
    fn project(&self, name: &str) -> String {
        let to = self.0.join(name);
        copy(&still(), &to);
        let toml = to.join("project.toml");
        let text = fs::read_to_string(&toml).unwrap();
        let text = text.replace("name = \"still-field\"", &format!("name = \"{name}\""));
        fs::write(&toml, text).unwrap();
        to.to_str().unwrap().to_owned()
    }
}

fn still() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/projects/still")
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Exit code, standard output and standard error.
fn kepler(args: &[&str]) -> (i32, String, String) {
    let Output {
        status,
        stdout,
        stderr,
    } = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(args)
        .output()
        .unwrap();
    (
        status.code().unwrap(),
        String::from_utf8(stdout).unwrap(),
        String::from_utf8(stderr).unwrap(),
    )
}

fn playtest(action: &str) -> Value {
    json!({
        "seed": "0000000000000003",
        "steps": [
            {"set": {action: 1}},
            {"advance": 0.5},
            {"observe": "pushed"},
            {"set": {action: 0}},
            {"advance": 1.0},
        ]
    })
}

#[test]
fn a_project_plays_and_its_replay_checks() {
    let folder = Folder::new();
    let script = folder.write("push.json", &playtest("Push"));
    let out = folder.path("push.replay");
    let project = still();
    let project = project.to_str().unwrap();

    let (code, stdout, stderr) = kepler(&["play", project, "--script", &script, "--out", &out]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("@30 pushed"), "{stdout}");
    assert!(stdout.contains("recorded 90 ticks"), "{stdout}");

    let (code, stdout, stderr) = kepler(&["replay", "check", &out, "--project", project]);
    assert_eq!(code, 0, "{stdout}{stderr}");
}

#[test]
fn a_replay_of_one_project_does_not_check_with_another() {
    let folder = Folder::new();
    let script = folder.write("push.json", &playtest("Push"));
    let out = folder.path("push.replay");
    let project = still();
    let (code, _, stderr) = kepler(&[
        "play",
        project.to_str().unwrap(),
        "--script",
        &script,
        "--out",
        &out,
    ]);
    assert_eq!(code, 0, "{stderr}");

    let other = folder.project("other-field");
    let (code, stdout, stderr) = kepler(&["replay", "check", &out, "--project", &other]);
    assert_ne!(code, 0, "{stdout}{stderr}");
}

#[test]
fn an_action_that_the_project_lacks_fails_at_its_step() {
    let folder = Folder::new();
    let script = folder.write("typo.json", &playtest("Psuh"));
    let out = folder.path("typo.replay");
    let project = still();
    let (code, _, stderr) = kepler(&[
        "play",
        project.to_str().unwrap(),
        "--script",
        &script,
        "--out",
        &out,
    ]);
    assert_eq!(code, 2, "{stderr}");
    assert!(
        stderr.contains("step 1") && stderr.contains("Psuh"),
        "{stderr}"
    );
    assert!(!Path::new(&out).exists());
}

/// No tick follows the step, and still it fails.
#[test]
fn an_action_that_the_project_lacks_fails_even_as_the_last_step() {
    let folder = Folder::new();
    let steps = json!({"steps": [{"advance": 0.5}, {"set": {"Psuh": 1}}]});
    let script = folder.write("last.json", &steps);
    let out = folder.path("last.replay");
    let project = still();
    let (code, _, stderr) = kepler(&[
        "play",
        project.to_str().unwrap(),
        "--script",
        &script,
        "--out",
        &out,
    ]);
    assert_eq!(code, 2, "{stderr}");
    assert!(
        stderr.contains("step 2") && stderr.contains("Psuh"),
        "{stderr}"
    );
    assert!(!Path::new(&out).exists());
}

#[test]
fn a_player_beyond_the_last_fails_at_its_step() {
    let folder = Folder::new();
    let steps = json!({"steps": [{"set": {"Push": 1}, "player": 16}]});
    let script = folder.write("many.json", &steps);
    let project = still();
    let (code, _, stderr) = kepler(&["play", project.to_str().unwrap(), "--script", &script]);
    assert_eq!(code, 2, "{stderr}");
    assert!(
        stderr.contains("step 1") && stderr.contains("player 16"),
        "{stderr}"
    );
}

/// The clock saturates there: without a check, no tick would ever reach the end.
#[test]
fn a_run_longer_than_the_clock_fails() {
    let folder = Folder::new();
    let steps = json!({"steps": [{"advance": 4_000_000_000.0_f64}]});
    let script = folder.write("long.json", &steps);
    let project = still();
    let (code, _, stderr) = kepler(&["play", project.to_str().unwrap(), "--script", &script]);
    assert_eq!(code, 2, "{stderr}");
    assert!(
        stderr.contains("step 1") && stderr.contains("clock"),
        "{stderr}"
    );
}

#[test]
fn a_project_replay_without_its_folder_asks_for_the_project() {
    let folder = Folder::new();
    let script = folder.write("push.json", &playtest("Push"));
    let out = folder.path("push.replay");
    let project = still();
    let (code, _, stderr) = kepler(&[
        "play",
        project.to_str().unwrap(),
        "--script",
        &script,
        "--out",
        &out,
    ]);
    assert_eq!(code, 0, "{stderr}");
    let (code, stdout, stderr) = kepler(&["replay", "check", &out]);
    assert_ne!(code, 0, "{stdout}{stderr}");
    assert!(
        stderr.contains("--project") && !stderr.contains("--script"),
        "{stderr}"
    );
}

/// A folder in the working directory with the name of a game doesn't replace that game, whether
/// the game is the default one or named by --game.
#[test]
fn a_folder_with_the_name_of_a_game_is_not_played_as_a_project() {
    let folder = Folder::new();
    let script = folder.write("push.json", &playtest("Push"));
    folder.project("scene");
    for (name, game) in [("default", None), ("named", Some("scene"))] {
        let out = folder.path(&format!("{name}.replay"));
        let mut args = vec!["play", "--script", &script, "--out", &out];
        if let Some(game) = game {
            args.extend(["--game", game]);
        }
        let output = Command::new(env!("CARGO_BIN_EXE_kepler"))
            .args(&args)
            .current_dir(&folder.0)
            .output()
            .unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            !stdout.contains("recorded 90 ticks"),
            "{name} ran as a project: {stdout}{stderr}"
        );
    }
}

#[test]
fn a_project_brings_its_own_documents() {
    let folder = Folder::new();
    let script = folder.write("push.json", &playtest("Push"));
    let project = still();
    let (code, _, stderr) = kepler(&[
        "play",
        project.to_str().unwrap(),
        "--script",
        &script,
        "--documents",
        project.to_str().unwrap(),
    ]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("--documents"), "{stderr}");
}

/// Plays the push playtest on the neutral project into `out`.
fn play_push(folder: &Folder, out: &str) {
    let script = folder.write("push.json", &playtest("Push"));
    let project = still();
    let project = project.to_str().unwrap();
    let (code, _, stderr) = kepler(&["play", project, "--script", &script, "--out", out]);
    assert_eq!(code, 0, "{stderr}");
}

/// Plays `steps` on the neutral project: exit code and standard error.
fn play_steps(folder: &Folder, steps: &Value) -> (i32, String) {
    let script = folder.write("steps.json", &json!({ "steps": steps }));
    let project = still();
    let (code, _, stderr) = kepler(&["play", project.to_str().unwrap(), "--script", &script]);
    (code, stderr)
}

#[test]
fn a_branch_of_a_project_runs_new_steps() {
    let folder = Folder::new();
    let out = folder.path("push.replay");
    play_push(&folder, &out);
    let steps = folder.write(
        "more.json",
        &json!([{"set": {"Push": 1}}, {"advance": 0.5}, {"observe": "again"}]),
    );
    let branched = folder.path("branched.replay");
    let project = still();
    let (code, stdout, stderr) = kepler(&[
        "replay",
        "branch",
        &out,
        "@30",
        "--project",
        project.to_str().unwrap(),
        "--steps",
        &steps,
        "--out",
        &branched,
    ]);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.contains("@60 again"), "{stdout}");
    assert!(stdout.contains("the same content"), "{stdout}");
    let (code, stdout, stderr) = kepler(&[
        "replay",
        "check",
        &branched,
        "--project",
        project.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{stdout}{stderr}");
}

#[test]
fn a_branch_into_another_project_fails() {
    let folder = Folder::new();
    let out = folder.path("push.replay");
    play_push(&folder, &out);
    let other = folder.project("other-field");
    let project = still();
    let (code, stdout, stderr) = kepler(&[
        "replay",
        "branch",
        &out,
        "@30",
        "--project",
        project.to_str().unwrap(),
        "--scene",
        &other,
        "--out",
        &folder.path("branched.replay"),
    ]);
    assert_eq!(code, 2, "{stdout}{stderr}");
    assert!(
        stderr.contains("other-field") && stderr.contains("still-field"),
        "{stderr}"
    );
}

/// The entities of a project have no names yet, so no question can name one.
#[test]
fn a_question_about_a_project_names_no_entity() {
    let folder = Folder::new();
    let out = folder.path("push.replay");
    play_push(&folder, &out);
    let project = still();
    let (code, stdout, stderr) = kepler(&[
        "replay",
        "why",
        &out,
        "thing-1.Speed",
        "@30",
        "--project",
        project.to_str().unwrap(),
    ]);
    assert_ne!(code, 0, "{stdout}{stderr}");
    assert!(stderr.contains("thing-1"), "{stderr}");
}

#[test]
fn an_action_takes_one_number() {
    let folder = Folder::new();
    let (code, stderr) = play_steps(&folder, &json!([{"set": {"Push": [1, 2]}}]));
    assert_eq!(code, 2, "{stderr}");
    assert!(
        stderr.contains("step 1") && stderr.contains("one number"),
        "{stderr}"
    );
}

#[test]
fn a_project_takes_only_the_steps_it_knows() {
    let folder = Folder::new();
    let (code, stderr) = play_steps(&folder, &json!([{"advance": 0.5}, {"save": "here"}]));
    assert_eq!(code, 2, "{stderr}");
    assert!(
        stderr.contains("step 2") && stderr.contains("only takes"),
        "{stderr}"
    );
}

#[test]
fn the_project_game_without_a_project_asks_for_one() {
    let folder = Folder::new();
    let script = folder.write("push.json", &playtest("Push"));
    let (code, _, stderr) = kepler(&["play", "--game", "kepler-runtime", "--script", &script]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("which project"), "{stderr}");
}

#[test]
fn a_project_with_problems_names_them() {
    let folder = Folder::new();
    let project = folder.project("broken");
    let toml = Path::new(&project).join("project.toml");
    let text = fs::read_to_string(&toml).unwrap();
    fs::write(&toml, text.replace("name = \"broken\"", "name = \" \"")).unwrap();
    let script = folder.write("push.json", &playtest("Push"));
    let (code, _, stderr) = kepler(&["play", &project, "--script", &script]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("name: is empty"), "{stderr}");
}

/// A copy of the neutral project with one block of systems, whose code is `code`.
fn with_block(folder: &Folder, code: &[u8]) -> String {
    let project = folder.project("coded");
    let block = Path::new(&project).join("blocks/spin");
    fs::create_dir_all(block.join("entities")).unwrap();
    fs::write(
        block.join("block.toml"),
        "name = \"spin\"\nversion = \"1.0.0\"\nabout = \"Spins.\"\nlicense = \"MIT\"\nadds = [\"entities/tags.yaml\"]\n",
    )
    .unwrap();
    fs::write(
        block.join("entities/tags.yaml"),
        "tags:\n  - tag: State.Spinning\n    description: Spins this tick\n",
    )
    .unwrap();
    fs::write(block.join("spin.wasm"), code).unwrap();
    let toml = Path::new(&project).join("project.toml");
    let mut text = fs::read_to_string(&toml).unwrap();
    text = text.replace(
        "input = [\"input\"]",
        "input = [\"input\"]\ntick = [\"spin/Spin\"]",
    );
    text.push_str(
        "\n[[blocks]]\nname = \"spin\"\npath = \"blocks/spin\"\n\
         code = \"blocks/spin/spin.wasm\"\nsystems = [\"Spin\"]\n",
    );
    fs::write(&toml, text).unwrap();
    project
}

#[test]
fn block_code_that_is_no_module_fails() {
    let folder = Folder::new();
    let project = with_block(&folder, b"not wasm");
    let script = folder.write("push.json", &playtest("Push"));
    let (code, _, stderr) = kepler(&["play", &project, "--script", &script]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("the code of the block `spin`"), "{stderr}");
}

/// A script crate in `blocks/spin/systems/<name>` of `root`, with `lib` as its `lib.rs`. Its
/// `Cargo.toml`, relative to `root`.
fn script_crate(root: &Path, name: &str, lib: &str) -> String {
    let relative = format!("blocks/spin/systems/{name}/Cargo.toml");
    let manifest = root.join(&relative);
    let crate_folder = manifest.parent().unwrap();
    fs::create_dir_all(crate_folder.join("src")).unwrap();
    let sdk = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sdk");
    let sdk = fs::canonicalize(sdk).unwrap();
    // Its own workspace: it is no member of the engine's.
    let text = format!(
        "[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n\
         [workspace]\n\n[dependencies]\nkepler-sdk = {{ path = {:?} }}\n",
        sdk.to_str().unwrap()
    );
    fs::write(&manifest, text).unwrap();
    fs::write(crate_folder.join("src/lib.rs"), lib).unwrap();
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let status = Command::new(cargo)
        .args(["generate-lockfile", "--offline", "--manifest-path"])
        .arg(&manifest)
        .status()
        .unwrap();
    assert!(status.success());
    relative
}

/// Points the code of the block `spin` of `root` at `code`.
fn set_code(root: &Path, code: &str) {
    let toml = root.join("project.toml");
    let text = fs::read_to_string(&toml).unwrap();
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    for line in &mut lines {
        if line.starts_with("code = \"blocks/spin/") {
            *line = format!("code = \"{code}\"");
        }
    }
    fs::write(&toml, lines.join("\n") + "\n").unwrap();
}

/// A copy of the neutral project with one block whose code is a script crate, with its system
/// `Spin` in `lib.rs`.
fn with_source(folder: &Folder, lib: &str) -> String {
    let project = with_block(folder, b"");
    let root = Path::new(&project);
    let code = script_crate(root, "spin", lib);
    set_code(root, &code);
    project
}

const SPIN: &str = "#![no_std]\n\
    use kepler_sdk::{Access, System, Tick, resource};\n\
    struct Spin;\n\
    impl System for Spin {\n\
        const READS: &'static [Access] = &[];\n\
        const WRITES: &'static [Access] = &[resource(\"spin.turns\")];\n\
        fn run(tick: &mut Tick) {\n\
            let turns = tick.resource(\"spin.turns\").first().copied().unwrap_or(0.0);\n\
            tick.set_resource(\"spin.turns\", &[turns + 1.0]);\n\
        }\n\
    }\n\
    kepler_sdk::script! { system \"Spin\" = Spin; }\n";

/// Dates every file under `path` long ago, older than any module cooked in a test. Only files:
/// Windows refuses to open a folder as a `File`.
fn age(path: &Path) {
    let long_ago = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    if path.is_dir() {
        for entry in fs::read_dir(path).unwrap() {
            age(&entry.unwrap().path());
        }
    } else {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
    }
}

/// `kepler` with `cache` as its cache folder, so that a test cooks in a folder of its own.
fn kepler_cached(cache: &str, args: &[&str]) -> (i32, String, String) {
    let Output {
        status,
        stdout,
        stderr,
    } = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(args)
        .env("KEPLER_CACHE", cache)
        .output()
        .unwrap();
    (
        status.code().unwrap(),
        String::from_utf8(stdout).unwrap(),
        String::from_utf8(stderr).unwrap(),
    )
}

/// A relative cache folder, with `play` run from the project's folder, would be a folder that the
/// project brings, or a link in its place: `play` refuses it and cooks nothing.
#[test]
fn a_relative_cache_folder_is_refused() {
    let folder = Folder::new();
    let project = with_source(&folder, SPIN);
    let root = Path::new(&project);
    let script = folder.write("push.json", &playtest("Push"));
    let Output { status, stderr, .. } = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(["play", ".", "--script", &script])
        .current_dir(root)
        .env("KEPLER_CACHE", ".kepler")
        .output()
        .unwrap();
    let stderr = String::from_utf8(stderr).unwrap();
    assert_ne!(status.code(), Some(0), "{stderr}");
    assert!(stderr.contains("absolute path"), "{stderr}");
    assert!(!root.join(".kepler").exists());
}

/// The modules that the CLI cooked into the cache folder `cache`.
fn cooked_modules(cache: &Path) -> Vec<PathBuf> {
    let mut modules = Vec::new();
    for project in fs::read_dir(cache.join("cooked")).unwrap() {
        for module in fs::read_dir(project.unwrap().path().join("store")).unwrap() {
            modules.push(module.unwrap().path());
        }
    }
    modules
}

/// A block's code may be the `Cargo.toml` of its script crate: `play` cooks it in the user's cache,
/// never in a folder that the project brings. What runs is always the crate as it is now, whatever
/// the dates of its files.
#[test]
fn a_block_of_source_is_cooked_as_it_is() {
    let folder = Folder::new();
    let project = with_source(&folder, SPIN);
    let root = Path::new(&project);
    let cache = folder.path("cache");
    let script = folder.write("push.json", &playtest("Push"));
    // A project that brings a link as the old build folder, to a folder outside it.
    let outside = folder.0.join("outside");
    let stage = outside.join("kepler-cook/stage");
    fs::create_dir_all(&stage).unwrap();
    fs::write(stage.join("keep"), "mine").unwrap();
    fs::create_dir_all(root.join(".kepler/cooked")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, root.join(".kepler/cooked/build")).unwrap();
    let (code, _, stderr) = kepler_cached(&cache, &["play", &project, "--script", &script]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(fs::read_to_string(stage.join("keep")).unwrap(), "mine");
    let modules = cooked_modules(Path::new(&cache));
    assert_eq!(modules.len(), 1, "{modules:?}");

    // Another crate for the same block, with older files: it runs, and offers no `Spin`.
    let turn = script_crate(
        root,
        "turn",
        &SPIN.replace("system \"Spin\"", "system \"Turn\""),
    );
    age(&root.join("blocks/spin/systems/turn"));
    set_code(root, &turn);
    let (code, _, stderr) = kepler_cached(&cache, &["play", &project, "--script", &script]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("can't start"), "{stderr}");

    // Back to the first crate, with a change that doesn't build and an old date.
    set_code(root, "blocks/spin/systems/spin/Cargo.toml");
    let lib = root.join("blocks/spin/systems/spin/src/lib.rs");
    fs::write(&lib, SPIN.replace("turns + 1.0", "turns + ")).unwrap();
    age(&root.join("blocks/spin/systems/spin"));
    let (code, _, stderr) = kepler_cached(&cache, &["play", &project, "--script", &script]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("the block `spin` doesn't cook"), "{stderr}");
}

/// A copy of the project `tests/projects/<name>`, with these playtests in its `playtests` folder.
fn with_playtests(folder: &Folder, name: &str, playtests: &[(&str, Value)]) -> String {
    let to = folder.0.join(name);
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/projects");
    copy(&from.join(name), &to);
    for (file, value) in playtests {
        let path = to.join("playtests").join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, value.to_string()).unwrap();
    }
    to.to_str().unwrap().to_owned()
}

/// Player 0 holds `Hum` for half a second. Only a player in the role `pilot` hums the thing.
fn hum(hums: f64) -> Value {
    json!({ "steps": [
        { "set": { "Hum": 1 } },
        { "advance": 0.5 },
        { "observe": "hummed" },
        { "expect": "thing", "attributes": { "Hums": hums } },
    ] })
}

#[test]
fn a_project_plays_each_of_its_playtests_with_its_players_seated() {
    let folder = Folder::new();
    let playtests = [("hum.json", hum(30.0)), ("more/again.json", hum(30.0))];
    let project = with_playtests(&folder, "seated", &playtests);
    let (code, stdout, stderr) = kepler(&["play", &project]);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(
        stdout.contains("playtests/hum.json: passed in 30 ticks"),
        "{stdout}"
    );
    assert!(
        stdout.contains("playtests/more/again.json: passed"),
        "{stdout}"
    );
    assert!(stdout.contains("2 playtests, 0 failed"), "{stdout}");
    // The state hash at each `observe`, the same in both.
    let hashes: Vec<&str> = stdout
        .lines()
        .filter_map(|line| line.trim().strip_prefix("@30 hummed "))
        .collect();
    assert_eq!(hashes.len(), 2, "{stdout}");
    assert_eq!((hashes[0].len(), hashes[0]), (16, hashes[1]));
    // It writes no replay.
    let written = fs::read_dir(Path::new(&project).join("playtests")).unwrap();
    assert_eq!(written.count(), 2);
}

#[test]
fn a_failed_expectation_names_the_file_the_step_the_tick_and_both_values() {
    let folder = Folder::new();
    let playtests = [("hum.json", hum(31.0)), ("right.json", hum(30.0))];
    let project = with_playtests(&folder, "seated", &playtests);
    let (code, stdout, stderr) = kepler(&["play", &project]);
    assert_eq!(code, 1, "{stdout}{stderr}");
    let why = "playtests/hum.json: step 4, tick 30: Hums of thing is 30, expected 31";
    assert!(stdout.contains(why), "{stdout}");
    assert!(stdout.contains("playtests/hum.json: FAILED"), "{stdout}");
    assert!(stdout.contains("playtests/right.json: passed"), "{stdout}");
    assert!(stdout.contains("2 playtests, 1 failed"), "{stdout}");
}

#[test]
fn an_expectation_of_what_the_project_lacks_is_refused() {
    let folder = Folder::new();
    let typo = json!({ "steps": [{ "advance": 0.1 }, { "expect": "thnig" }] });
    let project = with_playtests(&folder, "seated", &[("typo.json", typo)]);
    let (code, _, stderr) = kepler(&["play", &project]);
    assert_eq!(code, 2, "{stderr}");
    let why = "playtests/typo.json: step 2: no instance is named `thnig`";
    assert!(stderr.contains(why), "{stderr}");
}

#[test]
fn a_project_without_playtests_says_where_they_go() {
    let project = still();
    let (code, _, stderr) = kepler(&["play", project.to_str().unwrap()]);
    assert_eq!(code, 2, "{stderr}");
    assert!(
        stderr.contains("no playtest in `playtests/`") && stderr.contains("--script"),
        "{stderr}"
    );
}
