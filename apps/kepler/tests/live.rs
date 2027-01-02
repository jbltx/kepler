//! `kepler play <project> --hub`: a page plays one role of a project over a WebSocket, and a player
//! session drives another through the hub, both in real time. The replay then plays without either
//! and gives the hashes of the run that the page saw. `apps/kepler/tests/live/` runs the same over a
//! bad network.

mod support;

use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use kepler_cook::{Cook, Store};
use kepler_ecs::World;
use kepler_replay::{
    Game, Replay,
    live::{Start, Step},
    play,
};
use kepler_runtime::{Actions, Input, Runtime};
use kepler_script::{Engine, Script};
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

/// How long the actions of a session hold, as the host says.
const HOLD: u64 = 120;

/// The neutral project of the runtime's tests, with its block cooked. Its system moves an offset by
/// what each player pushes, so every input changes the state. Here the role `helper` pushes too.
fn write_project(root: &Path) {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/sim/runtime/tests/project");
    copy(&from, root);
    let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("live-cook");
    let cook = Cook::new(tmp.join("build"), Store::new(tmp.join("store")));
    let cooked = cook
        .cook(&from.join("blocks/drift/systems/drift/Cargo.toml"))
        .unwrap();
    fs::copy(&cooked.path, root.join("blocks/drift/drift.wasm")).unwrap();
    let file = root.join("project.toml");
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains(r#"actions = ["Pull"]"#));
    let text = text.replace(r#"actions = ["Pull"]"#, r#"actions = ["Push"]"#);
    fs::write(&file, text).unwrap();
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let to = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &to);
        } else {
            fs::copy(entry.path(), to).unwrap();
        }
    }
}

/// The runtime with the seats too, as the host runs it.
struct Run(Runtime);

impl Game for Run {
    const NAME: &'static str = Runtime::NAME;
    type Input = Input;
    type Error = kepler_runtime::Error;

    fn input(&mut self, input: &Input) -> Result<(), Self::Error> {
        self.0.apply(input)
    }

    fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
        self.0.tick()
    }

    fn world(&self) -> &World {
        self.0.world()
    }

    fn world_mut(&mut self) -> &mut World {
        self.0.world_mut()
    }
}

/// The project in `root` at tick 0, as the host and the page start it.
fn start(root: &Path) -> Run {
    let project = kepler_project::load(root).unwrap();
    let code = fs::read(root.join("blocks/drift/drift.wasm")).unwrap();
    let script = Script::wasm(&Engine::new(), &code).unwrap();
    let hash = xxhash_rust::xxh3::xxh3_64(&code);
    let scripts = BTreeMap::from([("drift".to_owned(), (script, hash))]);
    Run(Runtime::new(&project, scripts, 7).unwrap())
}

fn push(player: u32, value: f64) -> Actions {
    let values = BTreeMap::from([("Push".to_owned(), value)]);
    Actions { player, values }
}

/// What the page saw: its player, the tick and hash at the end, and how many steps had its push.
struct Seen {
    player: u32,
    tick: u64,
    hash: u64,
    pushed: usize,
}

/// Plays as the page does: it asks for a seat, follows the host's steps on a game of its own, checks
/// each hash, and sends its actions when they change. Ends when the host closes the run.
fn page(port: u16, mut game: Run) -> Seen {
    let mut request = format!("ws://127.0.0.1:{port}/live")
        .into_client_request()
        .unwrap();
    let origin = HeaderValue::from_str(&format!("http://127.0.0.1:{port}")).unwrap();
    request.headers_mut().insert("Origin", origin);
    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let (mut socket, _) = tungstenite::client(request, stream).unwrap();
    socket.send(Message::text("take person")).unwrap();

    let (mut seat, mut start) = (None, None);
    let (mut pushed, mut sent) = (0, 0);
    loop {
        let text = match socket.read() {
            Ok(Message::Text(text)) => text,
            Ok(Message::Binary(bytes)) => {
                game.world_mut().load(&bytes).unwrap();
                let start: &Start = start.as_ref().unwrap();
                let (tick, hash) = (game.world().tick(), game.world().hash().unwrap());
                assert_eq!((tick, hash), (start.start, start.hash));
                continue;
            }
            Ok(Message::Close(_)) | Err(_) => break,
            Ok(_) => continue,
        };
        // Before the state or after it.
        if let Some(given) = text.strip_prefix("seat ") {
            let (player, role) = given.split_once(' ').unwrap();
            assert_eq!(role, "pilot");
            seat = Some(player.parse::<u32>().unwrap());
            continue;
        }
        let Some(start) = &start else {
            start = Some(serde_json::from_str(&text).unwrap());
            continue;
        };
        let player = seat.expect("a seat before the first step");
        let step: Step<Input> = serde_json::from_str(&text).unwrap();
        assert_eq!(step.tick, game.world().tick());
        pushed += usize::from(step.inputs.contains(&push(player, 1.0).into()));
        for input in &step.inputs {
            game.input(input).unwrap();
        }
        game.tick().unwrap();
        let hash = game.world().hash().unwrap();
        assert_eq!(hash, step.hash, "tick {}", step.tick);
        let inputs = match step.tick - start.start {
            10 => vec![push(player, 1.0)],
            // Nobody may send for another player.
            20 => vec![push(player + 1, 5.0)],
            70 => vec![push(player, 0.0)],
            _ => continue,
        };
        let inputs = serde_json::to_string(&inputs).unwrap();
        socket.send(Message::text(inputs)).unwrap();
        sent += 1;
    }
    assert_eq!(sent, 3, "the run ended too early");
    Seen {
        player: seat.unwrap(),
        tick: game.world().tick(),
        hash: game.world().hash().unwrap(),
        pushed,
    }
}

fn call(claude: &Agent, request: &Value) -> Value {
    let (code, answer) = claude.send("call", request);
    assert_eq!(code, 0, "{request}: {answer}");
    answer["reply"].clone()
}

/// Senses until the sight is from this tick or later.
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
    write_project(&project.root);
    let member = json!({ "agent": "claude", "roles": ["player"], "writes": [] });
    project.write(".kepler/hub.json", &json!({ "members": [member] }));
    let page_folder = project.root.join("page");
    fs::create_dir_all(&page_folder).unwrap();
    fs::write(page_folder.join("index.html"), "<p>page</p>").unwrap();
    let out = project.root.join("live.replay");

    let mut host = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .arg("play")
        .arg(&project.root)
        .args(["--hub", "--port", "0", "--ticks"])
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
        .strip_prefix("drift-field runs live on http://")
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
    let game = start(&project.root);
    let seen = thread::spawn(move || page(port, game));

    let claude = Agent {
        project: &project,
        name: "claude",
    };
    claude.ok(&["open", "--role", "player", "play the helper"]);
    let drive = |role: &str| json!({ "type": "drive", "game": "drift-field", "character": role });
    let (code, _) = claude.send("call", &drive("nobody"));
    assert_ne!(code, 0, "the project has no such role");
    assert_eq!(call(&claude, &drive("helper"))["deadline"], HOLD);

    let mut acted = vec![];
    for value in [0.5, 0.25] {
        let act = json!({ "type": "act", "action": { "Push": value } });
        acted.push(call(&claude, &act)["tick"].as_u64().unwrap());
    }
    let last = *acted.last().unwrap();
    // Nobody answers for longer than the deadline, as a model that thinks long.
    let sensed = sense_from(&claude, last + HOLD + 5);
    assert_eq!(sensed["sight"]["role"], "helper", "{sensed}");
    assert_eq!(sensed["sight"]["actions"], json!(["Push"]), "{sensed}");
    assert_eq!(sensed["sight"]["held"], Value::Null, "{sensed}");
    assert_eq!(sensed["sight"]["until"], Value::Null, "{sensed}");
    // A late one counts from its own tick.
    let late = json!({ "type": "act", "action": { "Push": 2 } });
    let tick = call(&claude, &late)["tick"].as_u64().unwrap();
    assert!(tick > last + HOLD);
    acted.push(tick);
    let sensed = sense_from(&claude, tick + 1);
    assert_eq!(sensed["sight"]["held"], json!({ "Push": 2.0 }), "{sensed}");
    assert_eq!(sensed["sight"]["until"], tick + HOLD, "{sensed}");
    claude.ok(&["close"]);

    let seen = seen.join().unwrap();
    let status = host.wait().unwrap();
    assert!(status.success());
    let mut rest = String::new();
    said.read_to_string(&mut rest).unwrap();
    // In real time: 480 ticks are 8 seconds.
    assert!(started.elapsed() >= Duration::from_secs(7), "{rest}");
    assert!(seen.pushed >= 50, "{} ticks", seen.pushed);

    // The file plays without host, page or session, and gives the hashes of the run that the page
    // saw.
    let replay = Replay::<Input>::from_bytes(&fs::read(&out).unwrap()).unwrap();
    let fresh = || start(&project.root);
    replay.fits(&fresh().0.header()).unwrap();
    let again = play(&replay, fresh(), fresh).unwrap();
    assert_eq!(again.world().tick(), seen.tick);
    assert_eq!(again.world().hash().unwrap(), seen.hash);
    assert_eq!(*replay.hashes.last().unwrap(), seen.hash);
    assert_eq!(replay.hashes.len() as u64, TICKS + 1);
    assert!(rest.contains(&format!("{:016x}", seen.hash)), "{rest}");
    // The journal has what the session pushed from the tick that it heard.
    let mut pushes: Vec<(u64, f64)> = vec![];
    for timed in &replay.inputs {
        let Input::Actions(actions) = &timed.input else {
            continue;
        };
        if actions.player == seen.player {
            continue;
        }
        let value = actions.values.get("Push").copied().unwrap_or(0.0);
        if pushes.last().is_none_or(|(_, last)| *last != value) {
            pushes.push((timed.tick, value));
        }
    }
    let want = [
        (acted[0], 0.5),
        (acted[1], 0.25),
        (acted[1] + HOLD, 0.0),
        (acted[2], 2.0),
    ];
    assert_eq!(pushes[..want.len()], want);

    let checked = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(["replay", "check"])
        .arg(&out)
        .arg("--project")
        .arg(&project.root)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&checked.stdout);
    assert!(checked.status.success(), "{text}");
    assert!(text.contains(&format!("{:016x}", seen.hash)), "{text}");
}
