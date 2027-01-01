//! `kepler play arena --hub`: a page plays the hero over a WebSocket, and a player session drives a
//! goblin through the hub, both in real time. The replay then plays without either and gives the
//! hashes of the run that the page saw, through the new round that the page starts.
//! `apps/kepler/tests/live/` runs the same over a bad network, with a real browser.

mod support;

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    process::{Command, Stdio},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

use kepler_arena::{Arena, DEADLINE, DOCUMENTS, Input, Setup};
use kepler_replay::{
    Game, Replay,
    live::{Start, Step},
    play,
};
use serde_json::{Value, json};
use support::{Agent, Project};
use tungstenite::{Message, client::IntoClientRequest, http::HeaderValue};

const TICKS: u64 = 480;

/// What a request to the host gets: the status line.
fn status(port: u16, head: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.write_all(head.as_bytes()).unwrap();
    let mut answer = String::new();
    let _ = stream.read_to_string(&mut answer);
    answer.lines().next().unwrap_or_default().to_owned()
}

/// What the page saw: the tick and hash at the end, how many steps had its inputs, and the tick of
/// its new round.
struct Seen {
    tick: u64,
    hash: u64,
    with_mine: usize,
    restart: u64,
}

/// When the page starts a new round, after its start. The session is done with its first round
/// by then, and acts in the new one.
const RESTART: u64 = 400;

/// Plays the hero as the page does: it follows the host's steps on a game of its own, checks each
/// hash, and sends keys. Says the tick of its new round as soon as it sees it. Ends when the host
/// closes the run.
fn page(port: u16, restarted: &mpsc::Sender<u64>) -> Seen {
    let mut request = format!("ws://127.0.0.1:{port}/live")
        .into_client_request()
        .unwrap();
    let origin = HeaderValue::from_str(&format!("http://127.0.0.1:{port}")).unwrap();
    request.headers_mut().insert("Origin", origin);
    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let (mut socket, _) = tungstenite::client(request, stream).unwrap();

    let Message::Text(start) = socket.read().unwrap() else {
        panic!("no start");
    };
    let start: Start = serde_json::from_str(&start).unwrap();
    let Message::Binary(bytes) = socket.read().unwrap() else {
        panic!("no state");
    };
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    let mut arena = Arena::new(&setup, 7);
    arena.world_mut().load(&bytes).unwrap();
    assert_eq!(
        (arena.world().tick(), arena.world().hash().unwrap()),
        (start.start, start.hash)
    );
    let mut with_mine = 0;
    let mut sent = 0;
    let mut restart = None;
    loop {
        let text = match socket.read() {
            Ok(Message::Text(text)) => text,
            Ok(Message::Close(_)) | Err(_) => break,
            Ok(_) => continue,
        };
        let step: Step<Input> = serde_json::from_str(&text).unwrap();
        assert_eq!(step.tick, arena.world().tick());
        let mine = step.inputs.iter();
        with_mine += usize::from(mine.clone().any(|i| !matches!(i, Input::Decide { .. })));
        for input in &step.inputs {
            arena.input(input).unwrap();
            if *input == Input::Restart {
                restart = Some(step.tick);
                restarted.send(step.tick).unwrap();
            }
        }
        arena.tick().unwrap();
        assert_eq!(
            arena.world().hash().unwrap(),
            step.hash,
            "tick {}",
            step.tick
        );
        // Walks forward, then right, then stands and casts.
        let keys = match step.tick - start.start {
            10 => Some(json!([{ "Move": [0.0, 1.0] }])),
            70 => Some(json!([{ "Move": [1.0, 0.0] }])),
            130 => Some(json!([{ "Move": [0.0, 0.0] }, { "Press": "Fire" }])),
            // Nobody may drive a goblin from the page.
            150 => Some(json!([{ "Decide": { "character": "goblin-1", "decision": "stand" } }])),
            // Enter, and on in the new round.
            RESTART => Some(json!(["Restart"])),
            410 => Some(json!([{ "Move": [0.0, 1.0] }])),
            _ => None,
        };
        if let Some(keys) = keys {
            socket.send(Message::text(keys.to_string())).unwrap();
            sent += 1;
        }
    }
    assert_eq!(sent, 6, "the run ended too early");
    Seen {
        tick: arena.world().tick(),
        hash: arena.world().hash().unwrap(),
        with_mine,
        restart: restart.expect("the host took the restart"),
    }
}

fn call(claude: &Agent, request: &Value) -> Value {
    let (code, answer) = claude.send("call", request);
    assert_eq!(code, 0, "{request}: {answer}");
    answer["reply"].clone()
}

/// Senses until the goblin's sight is from this tick or later.
fn sense_from(claude: &Agent, tick: u64) -> Value {
    loop {
        let sensed = call(claude, &json!({ "type": "sense" }));
        if sensed["tick"].as_u64().unwrap() >= tick {
            return sensed;
        }
        // The host ticks in real time. A sleep in the test would wait longer than it must, so
        // just ask again.
    }
}

#[test]
fn a_page_and_a_player_session_play_live_and_the_replay_needs_neither() {
    let project = Project::new(&[]);
    let member = json!({ "agent": "claude", "roles": ["player"], "writes": [] });
    project.write(".kepler/hub.json", &json!({ "members": [member] }));
    let page_folder = project.root.join("page");
    fs::create_dir_all(&page_folder).unwrap();
    fs::write(page_folder.join("index.html"), "<p>arena</p>").unwrap();
    let out = project.root.join("live.replay");

    let mut host = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(["play", "arena", "--hub", "--port", "0", "--ticks"])
        .arg(TICKS.to_string())
        .arg("--page")
        .arg(&page_folder)
        .arg("--out")
        .arg(&out)
        .current_dir(&project.root)
        .env_remove("KEPLER_AGENT")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = BufReader::new(host.stdout.take().unwrap());
    let mut line = String::new();
    said.read_line(&mut line).unwrap();
    let address = line
        .trim()
        .strip_prefix("arena runs live on http://")
        .unwrap();
    let address = address.strip_suffix("/?live").unwrap();
    let port: u16 = address.rsplit_once(':').unwrap().1.parse().unwrap();
    line.clear();
    said.read_line(&mut line).unwrap();
    assert!(line.starts_with("the hub listens on"), "{line}");

    // The page, and nothing for other names or other sites.
    let get = |path: &str, host: &str, more: &str| {
        status(
            port,
            &format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n{more}\r\n"),
        )
    };
    let me = format!("127.0.0.1:{port}");
    assert_eq!(get("/?live", &me, ""), "HTTP/1.1 200 OK");
    assert!(get("/nothing.js", &me, "").contains("404"));
    assert!(get("/", &format!("evil.example:{port}"), "").contains("421"));
    let upgrade = "Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
                   Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";
    let elsewhere = format!("{upgrade}Origin: https://evil.example\r\n");
    assert!(get("/live", &me, &elsewhere).contains("403"));

    let started = Instant::now();
    let (restarted, restart) = mpsc::channel();
    let seen = thread::spawn(move || page(port, &restarted));

    let claude = Agent {
        project: &project,
        name: "claude",
    };
    claude.ok(&[
        "open",
        "--role",
        "player",
        "play goblin-1 and catch the hero",
    ]);
    let drive = json!({ "type": "drive", "game": "arena", "character": "goblin-1" });
    assert_eq!(call(&claude, &drive)["deadline"], DEADLINE);
    let hero = json!({ "type": "drive", "game": "arena", "character": "player-1" });
    let (code, _) = claude.send("call", &hero);
    assert_ne!(code, 0, "the page plays the hero");

    let mut acted = vec![];
    for way in [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]] {
        let act = json!({ "type": "act", "action": { "walk": way } });
        acted.push(call(&claude, &act)["tick"].as_u64().unwrap());
    }
    let last = *acted.last().unwrap();
    // Nobody answers for longer than the deadline, as a model that thinks long.
    let sensed = sense_from(&claude, last + DEADLINE + 5);
    assert_eq!(sensed["sight"]["decision"], Value::Null, "{sensed}");
    assert_eq!(sensed["sight"]["until"], Value::Null, "{sensed}");
    // A late decision counts from its own tick.
    let late = json!({ "type": "act", "action": "stand" });
    let tick = call(&claude, &late)["tick"].as_u64().unwrap();
    assert!(tick > last + DEADLINE);
    acted.push(tick);
    let sensed = sense_from(&claude, tick + 1);
    assert_eq!(sensed["sight"]["decision"], "stand", "{sensed}");
    // The page starts a new round. The session still drives the goblin, without asking again.
    // The page counts from its own start, so the session waits for the tick it saw.
    let Ok(restart) = restart.recv() else {
        seen.join().unwrap();
        panic!("the page saw no restart");
    };
    sense_from(&claude, restart + 1);
    let act = json!({ "type": "act", "action": { "walk": [0.0, 1.0] } });
    acted.push(call(&claude, &act)["tick"].as_u64().unwrap());
    claude.ok(&["close"]);

    let seen = seen.join().unwrap();
    let status = host.wait().unwrap();
    assert!(status.success());
    let mut rest = String::new();
    said.read_to_string(&mut rest).unwrap();
    // In real time: 480 ticks are 8 seconds.
    assert!(started.elapsed() >= Duration::from_secs(7), "{rest}");
    assert_eq!(seen.with_mine, 5, "the page's keys, but not its decision");
    assert_eq!(seen.restart, restart);
    assert!(*acted.last().unwrap() > seen.restart, "{acted:?}");

    // The file plays without host, page or session, and gives the hashes of the run that the page
    // saw.
    let replay = Replay::<Input>::from_bytes(&fs::read(&out).unwrap()).unwrap();
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    replay.fits(&setup.header(7)).unwrap();
    let fresh = || Arena::new(&setup, 7);
    let again = play(&replay, fresh(), fresh).unwrap();
    assert_eq!(again.world().tick(), seen.tick);
    assert_eq!(again.world().hash().unwrap(), seen.hash);
    assert_eq!(*replay.hashes.last().unwrap(), seen.hash);
    assert_eq!(replay.hashes.len() as u64, TICKS + 1);
    assert!(rest.contains(&format!("{:016x}", seen.hash)), "{rest}");
    let decided: Vec<u64> = replay
        .inputs
        .iter()
        .filter(|timed| matches!(timed.input, Input::Decide { .. }))
        .map(|timed| timed.tick)
        .collect();
    assert_eq!(decided, acted);
    let restarts = replay.inputs.iter().filter(|t| t.input == Input::Restart);
    let restarts: Vec<u64> = restarts.map(|timed| timed.tick).collect();
    assert_eq!(restarts, [seen.restart]);

    let checked = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(["replay", "check"])
        .arg(&out)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&checked.stdout);
    assert!(checked.status.success(), "{text}");
    assert!(text.contains(&format!("{:016x}", seen.hash)), "{text}");
    // The run has its own content and inputs: nobody gives others.
    let out = out.to_str().unwrap();
    let steps = project.root.join("steps.json");
    fs::write(&steps, "[]").unwrap();
    let steps = steps.to_str().unwrap();
    for (args, why) in [
        (
            vec!["replay", "check", out, "--project", "."],
            "takes no content, and not --project",
        ),
        (
            vec!["replay", "branch", out, "@1", "--steps", steps],
            "leave out --steps",
        ),
    ] {
        let refused = Command::new(env!("CARGO_BIN_EXE_kepler"))
            .args(&args)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&refused.stderr);
        assert!(!refused.status.success(), "{args:?}: {said}");
        assert!(said.contains(why), "{args:?}: {said}");
    }
}
