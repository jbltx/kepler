//! Two players, each a process of its own without a window, play a project peer to peer through a
//! relay on this machine.

use kepler_relay::{Limits, Relay};
use kepler_wire::socket::{Connection, Listener};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const TICKS: usize = 45;

/// The commands' project in which an action runs an ability at each tick, with a key for it. It has
/// no block, so nothing is cooked.
fn project() -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../kepler/tests/projects/seated");
    let to = Path::new(env!("CARGO_TARGET_TMPDIR")).join("shared-project");
    for file in ["project.toml", "input/actions.yaml", "entities/thing.yaml"] {
        let path = to.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(from.join(file), path).unwrap();
    }
    let keys = "kind: InputMapping\nactionSet: Humming\nplatform: PC\nbindings:\n  - action: Hum\n    \
                inputs:\n      - device: Keyboard\n        input: Key.K\n";
    fs::write(to.join("input/keys.yaml"), keys).unwrap();
    to
}

fn player(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kepler-player"));
    command
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

#[test]
fn two_processes_play_through_a_relay() {
    let mut listener = Listener::bind(([127, 0, 0, 1], 0).into()).unwrap();
    let port = listener.local_addr().unwrap().port();
    let url = format!("https://127.0.0.1:{port}");
    let hash: String = (listener.certificate_hash().iter())
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let project = project();
    let script = project.join("press.json");
    let steps = r#"{"steps": [{"advance": 0.1}, {"set": {"Key.K": 1}}, {"advance": 0.3},
        {"set": {"Key.K": 0}}]}"#;
    fs::write(&script, steps).unwrap();
    let replays = ["a", "b"].map(|name| project.join(format!("{name}.replay")));
    let ticks = TICKS.to_string();
    let mut children: Vec<Child> = (["0", "1"].iter().zip(&replays))
        .map(|(me, replay)| {
            let args = [
                project.to_str().unwrap(),
                "--relay",
                &url,
                "--cert-hash",
                &hash,
                "--room",
                "3",
                "--players",
                "2",
                "--player",
                me,
                "--hashes",
                &ticks,
                "--script",
                script.to_str().unwrap(),
                "--replay",
                replay.to_str().unwrap(),
            ];
            player(&args).spawn().unwrap()
        })
        .collect();

    let mut relay: Relay<Connection> = Relay::new(Limits::DEFAULT);
    let start = Instant::now();
    while children.iter_mut().any(|c| c.try_wait().unwrap().is_none()) {
        assert!(start.elapsed() < Duration::from_secs(60), "it never ends");
        let now = u64::try_from(start.elapsed().as_micros()).unwrap();
        if let Some(connection) = listener.wait_accept(Duration::from_millis(1)) {
            relay.add(connection, now).unwrap();
        }
        relay.pump(now);
        relay.retain(|connection| !connection.is_closed());
    }

    let said = children.into_iter().map(|child| {
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    });
    let said: Vec<String> = said.collect();
    assert_eq!(said[0].lines().count(), TICKS);
    assert_eq!(said[0], said[1], "each tick has one hash on both");
    // The key did something: alone and without it, the run is another one.
    let alone = player(&[project.to_str().unwrap(), "--hashes", &ticks]);
    let alone = { alone }.output().unwrap();
    assert_ne!(String::from_utf8(alone.stdout).unwrap(), said[0]);
    for replay in &replays {
        assert!(kepler_replay::is_replay(&fs::read(replay).unwrap()));
    }
}

#[test]
fn a_relay_that_cant_be_reached_is_said() {
    let (project, hash) = (project(), "00".repeat(32));
    let args = [
        project.to_str().unwrap(),
        "--relay",
        "nowhere",
        "--cert-hash",
        &hash,
        "--room",
        "3",
        "--players",
        "2",
        "--player",
        "0",
    ];
    let out = player(&args).output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let said = String::from_utf8(out.stderr).unwrap();
    assert!(said.contains("can't reach the relay at nowhere"), "{said}");
}
