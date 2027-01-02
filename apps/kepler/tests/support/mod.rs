//! A project in a temporary folder, its hub, and agents that use the real commands.
#![allow(dead_code)] // each test file uses a part of it

pub mod mcp;

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, Command, Output, Stdio},
    sync::{
        LazyLock,
        atomic::{AtomicU32, Ordering::SeqCst},
    },
};

use serde_json::{Value, json};

pub static ARENA: LazyLock<PathBuf> =
    LazyLock::new(|| PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../games/arena")));

/// The playtest of [`Project::still`].
pub const STILL_PLAYTEST: &str = "playtests/push.json";

/// What a developer may have set, and a test must not hear of.
const VARIABLES: [&str; 5] = [
    "KEPLER_AGENT",
    "KEPLER_HUB",
    "KEPLER_HUB_FINGERPRINT",
    "KEPLER_TOKEN",
    "KEPLER_TOKEN_FILE",
];

pub struct Project {
    pub root: PathBuf,
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Project {
    pub fn new(files: &[(&str, Value)]) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("cli-{}-{}", std::process::id(), NEXT.fetch_add(1, SeqCst));
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let project = Self { root };
        let member = |name| json!({ "agent": name, "roles": ["author"], "writes": ["**"] });
        let members = json!({ "members": [member("ada"), member("bob")] });
        project.write(".kepler/hub.json", &members);
        for (file, value) in files {
            project.write(file, value);
        }
        project
    }

    /// A copy of the neutral project `tests/projects/still`, with a tag that its things own and a
    /// playtest. Its hub plays it.
    pub fn still() -> Self {
        let project = Self::new(&[]);
        let from = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/projects/still"));
        for file in ["project.toml", "entities/field.yaml", "input/actions.yaml"] {
            let to = project.root.join(file);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::copy(from.join(file), to).unwrap();
        }
        let field = project.text("entities/field.yaml");
        let owned = "name: Thing\nownedTags:\n  - State.Still\n";
        let field = field.replacen("name: Thing\n", owned, 1);
        fs::write(project.root.join("entities/field.yaml"), field).unwrap();
        let tags = "kind: TagRegistry\ntags:\n  - tag: State.Still\n  - tag: State.Gone\n";
        fs::write(project.root.join("entities/tags.yaml"), tags).unwrap();
        let push = json!({ "steps": [
            { "set": { "Push": 1 } },
            { "advance": 0.5 },
            { "expect": "thing-1", "attributes": { "Speed": 1 }, "tags": ["State.Still"] },
        ] });
        project.write(STILL_PLAYTEST, &push);
        project
    }

    /// A copy of `games/arena` as it is in the repo.
    pub fn arena() -> Self {
        Self::arena_without(|_| false)
    }

    /// Arena without the playtests of rounds, as in the demo of M1. Its agents tune the fireball and
    /// the goblin, and fix the playtest that casts. Those of rounds follow the same numbers.
    pub fn arena_of_m1() -> Self {
        Self::arena_without(|name| name.starts_with("rounds-"))
    }

    fn arena_without(left_out: impl Fn(&str) -> bool) -> Self {
        let project = Self::new(&[]);
        for folder in ["entities", "playtests", "ui"] {
            fs::create_dir(project.root.join(folder)).unwrap();
            for file in fs::read_dir(ARENA.join(folder)).unwrap() {
                let file = file.unwrap();
                if left_out(&file.file_name().to_string_lossy()) {
                    continue;
                }
                let to = project.root.join(folder).join(file.file_name());
                fs::copy(file.path(), to).unwrap();
            }
        }
        project
    }

    pub fn text(&self, file: &str) -> String {
        fs::read_to_string(self.root.join(file)).unwrap()
    }

    pub fn write(&self, file: &str, value: &Value) {
        let file = self.root.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, value.to_string()).unwrap();
    }

    pub fn json(&self, file: &str) -> Value {
        serde_json::from_str(&fs::read_to_string(self.root.join(file)).unwrap()).unwrap()
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kepler"));
        command.arg("hub").args(args).current_dir(&self.root);
        for name in VARIABLES {
            command.env_remove(name);
        }
        command.stdin(Stdio::null());
        command
    }

    /// Starts a hub. Returns once it said where it is.
    pub fn serve(&self) -> Hub {
        self.serve_with(&[])
    }

    pub fn serve_with(&self, options: &[&str]) -> Hub {
        let mut child = self
            .command(&[&["serve"], options].concat())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        out.read_line(&mut line).unwrap();
        let said = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{line}: {e}"));
        Hub { child, said }
    }

    /// Opens a session.
    pub fn agent(&self, name: &'static str) -> Agent<'_> {
        let agent = Agent {
            project: self,
            name,
        };
        agent.ok(&["open", "--role", "author", &format!("the goal of {name}")]);
        agent
    }
}

/// A hub in a process of its own. Dropping it kills the process, as a crash would.
pub struct Hub {
    child: Child,
    pub said: Value,
}

/// Such as `-INT`.
pub fn signal(child: &Child, signal: &str) {
    let id = child.id().to_string();
    let sent = Command::new("kill").args([signal, &id]).status();
    assert!(sent.unwrap().success());
}

impl Hub {
    pub fn signal(&self, name: &str) {
        signal(&self.child, name);
    }

    /// Waits for the end of a hub that found another one.
    pub fn ended_well(mut self) -> bool {
        self.child.wait().unwrap().success()
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct Agent<'a> {
    pub project: &'a Project,
    pub name: &'static str,
}

impl Agent<'_> {
    pub fn command(&self, args: &[&str]) -> Command {
        let mut command = self.project.command(args);
        command.env("KEPLER_AGENT", self.name);
        command
    }

    /// Runs a command. Gives its exit code and what it printed.
    pub fn run(&self, args: &[&str]) -> (i32, Value) {
        read(&self.command(args).output().unwrap())
    }

    pub fn ok(&self, args: &[&str]) -> Value {
        let (code, answer) = self.run(args);
        assert_eq!(code, 0, "{args:?}: {answer}");
        answer
    }

    /// Runs a command that reads its input.
    pub fn send(&self, command: &str, input: &Value) -> (i32, Value) {
        self.send_to(&[command], input)
    }

    /// The same for a command with arguments.
    pub fn send_to(&self, args: &[&str], input: &Value) -> (i32, Value) {
        let mut command = self.command(args);
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let mut to = child.stdin.take().unwrap();
        to.write_all(input.to_string().as_bytes()).unwrap();
        drop(to);
        read(&child.wait_with_output().unwrap())
    }

    /// Starts a wait, as a harness does. Long enough that a test that waits for its end hangs
    /// visibly.
    pub fn wait(&self) -> Waiting {
        let mut command = self.command(&["wait", "--seconds", "120"]);
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        Waiting(Some(command.spawn().unwrap()))
    }
}

pub struct Waiting(Option<Child>);

impl Waiting {
    pub fn end(mut self) -> (i32, Value) {
        read(&self.0.take().unwrap().wait_with_output().unwrap())
    }

    /// Returns when it says that the hub is gone.
    pub fn until_it_is_alone(&mut self) {
        let from = self.0.as_mut().unwrap().stderr.as_mut().unwrap();
        let mut line = String::new();
        BufReader::new(from).read_line(&mut line).unwrap();
        assert!(line.contains("Waiting for one"), "{line}");
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn read(output: &Output) -> (i32, Value) {
    let text = String::from_utf8(output.stdout.clone()).unwrap();
    let answer = serde_json::from_str(&text).unwrap_or_else(|_| {
        // A failure without an answer.
        Value::String(text + &String::from_utf8_lossy(&output.stderr))
    });
    (output.status.code().unwrap(), answer)
}

/// The events of some entries.
pub fn events(entries: &Value) -> Vec<&str> {
    let entries = entries.as_array().unwrap().iter();
    entries
        .map(|entry| entry["event"]["type"].as_str().unwrap())
        .collect()
}
