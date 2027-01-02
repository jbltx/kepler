//! `kepler serve-game` on a free port of localhost, with native clients over real sockets. No test
//! here opens an address outside this machine.
#![cfg(unix)]

mod support;

use std::{
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

use kepler_replay::Replay;
use kepler_runtime::{Input, Seat};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(30);

/// The server, and the lines it prints.
struct Server {
    child: Child,
    lines: mpsc::Receiver<String>,
}

impl Server {
    fn start(args: &[&str]) -> Self {
        Self::start_in(Path::new("."), args)
    }

    /// In the folder of a project, for its hub.
    fn start_in(folder: &Path, args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_kepler"))
            .arg("serve-game")
            .args(args)
            .current_dir(folder)
            .env_remove("KEPLER_AGENT")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (to, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in stdout.lines() {
                if to.send(line.unwrap()).is_err() {
                    return;
                }
            }
        });
        Server { child, lines }
    }

    /// The next line that has `part`, with what came before it.
    fn line_with(&self, part: &str) -> String {
        loop {
            let line = self.lines.recv_timeout(WAIT).unwrap();
            if line.contains(part) {
                return line;
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Any project serves through the runtime: a scripted agent takes the first role of the neutral
/// project, senses what that role controls, sends the project's own action, and the replay of the
/// server plays to the hashes that the agent saw.
#[test]
fn an_agent_joins_a_project_through_its_roles_and_actions() {
    use std::io::Write;

    let folder = support::Project::new(&[]);
    let still = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/projects/still");
    let still = still.to_str().unwrap();
    let out = folder.root.join("run.replay");
    let hashes = folder.root.join("agent.hashes");
    let server = Server::start(&[still, "--port", "0", "--out", out.to_str().unwrap()]);
    let first = server.line_with("still-field runs on");
    let url = first
        .split_whitespace()
        .nth(3)
        .unwrap()
        .trim_end_matches(',');
    let said = server.line_with("SHA-256");
    let hash = said.rsplit(' ').next().unwrap();
    let join = server.line_with("join with:");
    assert_eq!(
        join,
        format!("join with: kepler play {still} --join {url} --cert-hash {hash}"),
        "the client that reads the project"
    );

    let mut agent = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args([
            "play",
            still,
            "--join",
            url,
            "--cert-hash",
            hash,
            "--hashes",
        ])
        .arg(&hashes)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let requests = [
        r#"{"type": "sense"}"#,
        r#"{"type": "act", "action": {"Push": 1}}"#,
        r#"{"type": "act", "action": {"Push": 2}}"#,
        r#"{"type": "act", "action": {"Fire": 1}}"#,
    ];
    let mut stdin = agent.stdin.take().unwrap();
    for request in requests {
        writeln!(stdin, "{request}").unwrap();
    }
    drop(stdin);
    let output = agent.wait_with_output().unwrap();
    assert!(output.status.success());
    let answers: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(answers.len(), 4, "{answers:?}");
    let sense = &answers[0];
    assert_eq!(sense["player"], 0, "{sense}");
    assert_eq!(sense["role"], "pilot", "{sense}");
    assert_eq!(sense["actions"], json!(["Push"]), "{sense}");
    assert_eq!(
        sense["controls"],
        json!([{"instance": "thing-1", "controller": "Thing", "attributes": {"Speed": 1.0}}]),
        "only what the role controls: {sense}"
    );
    assert!(answers[1]["tick"].as_u64().unwrap() > 0, "{answers:?}");
    assert_eq!(
        answers[3]["error"], "the role can't send Fire",
        "{answers:?}"
    );
    assert!(server.line_with("takes seat").ends_with("seat 0 pilot"));

    support::signal(&server.child, "-INT");
    let stopped = server.line_with("stopped after");
    let mut server = server;
    assert!(server.child.wait().unwrap().success(), "{stopped}");

    let output = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(["replay", "check"])
        .arg(&out)
        .args(["--project", still, "--hashes"])
        .arg(&hashes)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout).into_owned();
    assert_eq!(output.status.code(), Some(0), "{said}");
    assert!(
        said.ends_with("each of the 1 clients has the server's hashes\n"),
        "{said}"
    );
    // Each push of the burst is in the journal, last at the tick that the agent was given: the
    // runtime keeps one set of actions for each player and tick, so a second would replace it.
    // Before it, the server may give the run the actions that the agent holds from before.
    let bytes = std::fs::read(&out).unwrap();
    let replay: Replay<Input> = Replay::from_bytes(&bytes).unwrap();
    let ticks = [1, 2].map(|i| answers[i]["tick"].as_u64().unwrap());
    assert!(ticks[0] < ticks[1], "{answers:?}");
    for (tick, value) in ticks.into_iter().zip([1.0, 2.0]) {
        let pushed: Vec<_> = replay.inputs_at(tick).collect();
        let push = Input::Actions(kepler_runtime::Actions {
            player: 0,
            values: [("Push".to_owned(), value)].into(),
        });
        assert_eq!(pushed.last(), Some(&&push), "at tick {tick}");
    }
    // The seat that the server gave is in the journal too, before the first push.
    let seat = Input::Seat(Seat {
        seat: 0,
        role: Some("pilot".into()),
    });
    let seated = (replay.first()..ticks[0]).find(|t| replay.inputs_at(*t).any(|i| *i == seat));
    assert!(seated.is_some(), "the seat before tick {}", ticks[0]);
}

/// A burst longer than the ticks the server takes early: each action has its own tick, so the last
/// ones would run ahead of the server. They wait instead, and every tick the agent gave holds its
/// push in the replay.
#[test]
fn a_burst_longer_than_the_early_window_reaches_the_replay() {
    const PUSHES: u64 = 200;
    const { assert!(PUSHES > kepler_server::Config::DEFAULT.early) };

    let folder = support::Project::new(&[]);
    let still = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/projects/still");
    let still = still.to_str().unwrap();
    let out = folder.root.join("run.replay");
    let server = Server::start(&[still, "--port", "0", "--out", out.to_str().unwrap()]);
    let first = server.line_with("still-field runs on");
    let url = first
        .split_whitespace()
        .nth(3)
        .unwrap()
        .trim_end_matches(',');
    let said = server.line_with("SHA-256");
    let hash = said.rsplit(' ').next().unwrap();

    let requests: Vec<String> = (1..=PUSHES)
        .map(|i| json!({ "type": "act", "action": { "Push": i } }).to_string())
        .collect();
    let requests: Vec<&str> = requests.iter().map(String::as_str).collect();
    let answers = project_agent(still, url, hash, &requests);
    assert_eq!(answers.len(), requests.len(), "{answers:?}");

    support::signal(&server.child, "-INT");
    let stopped = server.line_with("stopped after");
    let mut server = server;
    assert!(server.child.wait().unwrap().success(), "{stopped}");

    let bytes = std::fs::read(&out).unwrap();
    let replay: Replay<Input> = Replay::from_bytes(&bytes).unwrap();
    for (answer, value) in answers.iter().zip(1..=PUSHES) {
        let tick = answer["tick"]
            .as_u64()
            .unwrap_or_else(|| panic!("{answer}"));
        let push = Input::Actions(kepler_runtime::Actions {
            player: 0,
            values: [("Push".to_owned(), value as f64)].into(),
        });
        let pushed: Vec<_> = replay.inputs_at(tick).collect();
        assert_eq!(pushed.last(), Some(&&push), "push {value} at tick {tick}");
    }
}

/// The agent of a project, with its requests on stdin: what it answered, a line each.
fn project_agent(folder: &str, url: &str, hash: &str, requests: &[&str]) -> Vec<Value> {
    use std::io::Write;

    let mut agent = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(["play", folder, "--join", url, "--cert-hash", hash])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = agent.stdin.take().unwrap();
    for request in requests {
        writeln!(stdin, "{request}").unwrap();
    }
    drop(stdin);
    let output = agent.wait_with_output().unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// An agent that no role takes watches: it senses the tick, and every action it sends is refused,
/// as are requests it can't read. Over lag, the server still stops well.
#[test]
fn an_agent_that_no_role_takes_watches_a_project() {
    use std::io::Write;

    // The neutral project, where only people may watch: a second agent finds no role.
    let copy = support::Project::new(&[]);
    let still = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/projects/still");
    let folder = copy.root.join("still");
    for file in ["project.toml", "entities/field.yaml", "input/actions.yaml"] {
        let to = folder.join(file);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(still.join(file), to).unwrap();
    }
    let manifest = folder.join("project.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(&manifest, format!("{text}takers = [\"person\"]\n")).unwrap();
    let folder = folder.to_str().unwrap();

    let refused = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(["serve-game", folder, "--port", "0", "--hub"])
        .output()
        .unwrap();
    assert_eq!(refused.status.code(), Some(2));
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(said.starts_with("invalid option '--hub'"), "{said}");

    let server = Server::start(&[folder, "--port", "0", "--lag", "50"]);
    let first = server.line_with("still-field runs on");
    let url = first
        .split_whitespace()
        .nth(3)
        .unwrap()
        .trim_end_matches(',');
    let said = server.line_with("SHA-256");
    let hash = said.rsplit(' ').next().unwrap();

    // It stays while its stdin is open, so the next one finds its seat taken.
    let mut first = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(["play", folder, "--join", url, "--cert-hash", hash])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut requests = first.stdin.take().unwrap();
    for request in [
        r#"{"type": "sense"}"#,
        r#"{"type": "act", "action": {"Push": "hard"}}"#,
    ] {
        writeln!(requests, "{request}").unwrap();
    }
    let lines = BufReader::new(first.stdout.take().unwrap()).lines();
    let pilot: Vec<Value> = lines
        .take(2)
        .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
        .collect();
    assert_eq!(pilot[0]["role"], "pilot", "{pilot:?}");
    assert!(
        pilot[1]["error"]
            .as_str()
            .unwrap()
            .starts_with("an action is"),
        "{pilot:?}"
    );
    assert!(server.line_with("takes seat").ends_with("seat 0 pilot"));

    let answers = project_agent(
        folder,
        url,
        hash,
        &[
            r#"{"type": "sense"}"#,
            r#"{"type": "act", "action": {"Push": 1}}"#,
            r#"{"type": "dance"}"#,
        ],
    );
    assert_eq!(answers.len(), 3, "{answers:?}");
    assert_eq!(answers[0]["watches"], true, "{answers:?}");
    assert!(answers[0]["tick"].as_u64().is_some(), "{answers:?}");
    assert_eq!(
        answers[1]["error"], "no role takes this player, so it watches",
        "{answers:?}"
    );
    assert!(
        answers[2]["error"]
            .as_str()
            .unwrap()
            .starts_with("a request is"),
        "{answers:?}"
    );
    assert!(server.line_with("takes").ends_with("takes watch"));
    server.line_with("left");

    // The pilot goes, and the next one takes its seat.
    drop(requests);
    assert!(first.wait().unwrap().success());
    server.line_with("left");
    let next = project_agent(folder, url, hash, &[r#"{"type": "sense"}"#]);
    assert_eq!(next[0]["role"], "pilot", "{next:?}");
    assert!(server.line_with("takes").ends_with("takes seat 0 pilot"));
    server.line_with("left");

    // One more stays while the server stops: it lingers for its last snapshot over the lag, and
    // the agent hears that the run ended.
    let mut last = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(["play", folder, "--join", url, "--cert-hash", hash])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Its stdin stays open: only the closed connection ends it.
    let stdin = last.stdin.take();
    assert!(server.line_with("takes").ends_with("takes seat 0 pilot"));
    support::signal(&server.child, "-INT");
    let stopped = server.line_with("stopped after");
    let mut server = server;
    assert!(server.child.wait().unwrap().success(), "{stopped}");
    let output = last.wait_with_output().unwrap();
    drop(stdin);
    assert!(output.status.success());
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(said.contains("the server closed the connection"), "{said}");
}
