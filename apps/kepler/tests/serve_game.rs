//! `kepler serve-game` on a free port of localhost, with native clients over real sockets. No test
//! here opens an address outside this machine.
#![cfg(unix)]

mod support;

use std::{
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

use kepler_arena::{Arena, DEADLINE, DOCUMENTS, Decision, Input, Setup};
use kepler_replay::{Game, Replay};
use kepler_wire::{
    Client, ClientEvent, Refusal,
    socket::{self, Connection},
};
use serde_json::{Value, json};
use support::{Agent, Project};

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

/// A native client, and the arena it loads each snapshot into.
struct Player {
    connection: Connection,
    client: Client,
    arena: Arena,
    start: Instant,
    /// The hash of each snapshot that it loaded, by tick.
    loaded: Vec<(u64, u64)>,
    /// What the server sent reliably.
    told: Vec<Vec<u8>>,
}

impl Player {
    fn join(url: &str, hash: [u8; 32], setup: &Arc<Setup>) -> Self {
        let mut connection = socket::connect(url, hash).unwrap();
        let mut client = Client::new();
        // Before the hello goes out: a clock started later, after a pause of this thread on a
        // busy machine, would miss part of the lag.
        let start = Instant::now();
        client.join(&mut connection, 0).unwrap();
        Player {
            connection,
            client,
            arena: Arena::new(setup, 7),
            start,
            loaded: vec![],
            told: vec![],
        }
    }

    fn now(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_micros()).unwrap()
    }

    /// Takes in what came, until `snapshots` more were loaded.
    fn follow(&mut self, snapshots: usize) {
        let until = self.loaded.len() + snapshots;
        let end = Instant::now() + WAIT;
        while self.loaded.len() < until {
            assert!(Instant::now() < end, "no snapshot from the server");
            self.connection.wait(Duration::from_millis(100));
            let now = self.now();
            for event in self.client.receive(&mut self.connection, now) {
                match event {
                    ClientEvent::Snapshot(rebuilt) => {
                        let world = self.arena.world_mut();
                        world.load(rebuilt.snapshot()).unwrap();
                        let hash = world.hash().unwrap();
                        self.loaded.push((world.tick(), hash));
                        self.client.keep(&mut self.connection, rebuilt).unwrap();
                    }
                    ClientEvent::Welcome(_) => {}
                    ClientEvent::Refused(why) => panic!("refused: {why:?}"),
                    ClientEvent::Reliable(bytes) => self.told.push(bytes),
                    ClientEvent::Dropped(_) => {}
                }
            }
            if self.client.welcome().is_some() {
                self.client.send(&mut self.connection, now).unwrap();
            }
        }
    }

    /// An input for the server's next tick or so.
    fn input(&mut self, input: &Input) {
        let now = self.now();
        let tick = self.client.clock().unwrap().server_tick(now) + 2;
        let bytes = serde_json::to_vec(input).unwrap();
        self.client.input(tick, bytes).unwrap();
        self.client.send(&mut self.connection, now).unwrap();
    }
}

fn parse_hash(hex: &str) -> [u8; 32] {
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect();
    bytes.try_into().unwrap()
}

#[test]
fn two_players_join_one_drives_and_ctrl_c_writes_the_replay() {
    let folder = support::Project::arena();
    let out = folder.root.join("run.replay");
    let arena = folder.root.to_str().unwrap();
    let server = Server::start(&[arena, "--port", "0", "--out", out.to_str().unwrap()]);
    let first = server.line_with("arena runs on");
    let url = first
        .split_whitespace()
        .nth(3)
        .unwrap()
        .trim_end_matches(',');
    assert!(url.starts_with("https://127.0.0.1:"), "{first}");
    assert!(first.ends_with("60 ticks a second, for at most 8 players"));
    let said = server.line_with("SHA-256");
    let hash = parse_hash(said.rsplit(' ').next().unwrap());
    server.line_with(&format!("--join {url} --cert-hash"));

    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    let mut driver = Player::join(url, hash, &setup);
    driver.follow(3);
    assert!(
        server
            .line_with("joined from 127.0.0.1")
            .ends_with("drives the hero")
    );
    let mut watcher = Player::join(url, hash, &setup);
    watcher.follow(3);
    assert!(
        server
            .line_with("joined from 127.0.0.1")
            .ends_with("watches")
    );

    // Only the driver's walk reaches the game. The server told the watcher that it watches, so a
    // client sends none, and refuses one that does.
    let walk = Input::Move([0.0, 1.0]);
    driver.input(&walk);
    watcher.input(&Input::Move([1.0, 0.0]));
    driver.follow(30);
    watcher.follow(30);
    assert_eq!(watcher.told, [b"watch".to_vec()]);
    // The first hears that it drives: its first snapshot may come before the word.
    assert_eq!(driver.told, [b"drive".to_vec()]);

    // The watcher drives once the driver left, and the server tells it so.
    drop(driver);
    assert_eq!(server.line_with("left"), "player 0 left");
    assert_eq!(server.line_with("drives"), "player 1 drives the hero now");
    let end = Instant::now() + WAIT;
    while watcher.told.len() < 2 {
        assert!(
            Instant::now() < end,
            "the watcher wasn't told that it drives"
        );
        watcher.follow(1);
    }
    assert_eq!(watcher.told[1], b"drive");

    support::signal(&server.child, "-INT");
    let stopped = server.line_with("stopped after");
    let mut server = server;
    assert!(server.child.wait().unwrap().success(), "{stopped}");

    let replay: Replay<Input> = Replay::from_bytes(&std::fs::read(&out).unwrap()).unwrap();
    let inputs: Vec<&Input> = replay.inputs.iter().map(|timed| &timed.input).collect();
    // The driver's keys are let go when it leaves, so the hero stops (#677).
    assert_eq!(inputs, [&walk, &Input::Move([0.0; 2])]);
    let end = replay.hash_at(replay.ticks()).unwrap();
    assert!(stopped.ends_with(&format!("{end:016x}")), "{stopped}");
    // Each snapshot that the watcher loaded is the server's state at its tick.
    assert!(watcher.loaded.len() >= 33);
    // Each snapshot that the watcher loaded is the server's state at its tick. The replay's hash
    // of a tick comes after that tick's inputs, so run it again here.
    let mut again = Arena::new(&setup, 7);
    let mut states = vec![(0, again.world().hash().unwrap())];
    for _ in 0..replay.ticks() {
        let tick = again.world().tick();
        for timed in replay.inputs.iter().filter(|timed| timed.tick == tick) {
            again.input(&timed.input).unwrap();
        }
        again.tick().unwrap();
        states.push((again.world().tick(), again.world().hash().unwrap()));
    }
    assert!(watcher.loaded.len() >= 33);
    for loaded in &watcher.loaded {
        assert!(states.contains(loaded), "tick {}", loaded.0);
    }
    assert_eq!(states.last().unwrap().1, end);
    kepler_replay::play(&replay, Arena::new(&setup, 7), || Arena::new(&setup, 7)).unwrap();
}

#[test]
fn a_busy_port_and_a_folder_that_isnt_a_game_say_so() {
    let server = Server::start(&["--port", "0", "--players", "1"]);
    let first = server.line_with("arena runs on");
    let port = first.rsplit(':').next().unwrap().split(',').next().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(["serve-game", "--port", port, "--ticks", "1"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(
        said.starts_with(&format!("can't listen on 127.0.0.1:{port}")),
        "{said}"
    );

    let output = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(["serve-game", "/nowhere/at/all"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(said.contains("isn't a game folder of arena"), "{said}");
}

#[test]
fn a_client_plays_with_150_ms_of_lag_and_ends_with_the_servers_hash() {
    const TICKS: u64 = 90;
    let ticks = TICKS.to_string();
    let server = Server::start(&["--port", "0", "--lag", "150", "--ticks", &ticks]);
    let first = server.line_with("arena runs on");
    let url = first
        .split_whitespace()
        .nth(3)
        .unwrap()
        .trim_end_matches(',');
    let said = server.line_with("SHA-256");
    let hash = parse_hash(said.rsplit(' ').next().unwrap());

    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    let mut player = Player::join(url, hash, &setup);
    player.follow(1);
    // The hello takes 150 ms to reach the host, and the welcome and the first snapshot take 150
    // ms back. So does each answer.
    assert!(player.start.elapsed() >= Duration::from_millis(300));
    let end = Instant::now() + WAIT;
    while player.loaded.last().unwrap().0 < TICKS {
        assert!(Instant::now() < end, "the last tick never came");
        player.follow(1);
    }
    let round_trip = player.client.clock().unwrap().round_trip();
    assert!(round_trip >= 300_000, "a round trip of {round_trip} µs");

    // The server waits for the last tick to reach the player before it stops.
    let stopped = server.line_with("stopped after");
    let (tick, state) = *player.loaded.last().unwrap();
    assert_eq!(tick, TICKS);
    assert_eq!(
        stopped,
        format!("stopped after {TICKS} ticks, with the state hash {state:016x}")
    );
    let mut server = server;
    assert!(server.child.wait().unwrap().success());
}

#[test]
fn a_lagged_server_that_is_full_tells_the_player_why() {
    let server = Server::start(&["--port", "0", "--players", "1", "--lag", "150"]);
    let first = server.line_with("arena runs on");
    let url = first
        .split_whitespace()
        .nth(3)
        .unwrap()
        .trim_end_matches(',');
    let said = server.line_with("SHA-256");
    let hash = parse_hash(said.rsplit(' ').next().unwrap());
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    let mut first = Player::join(url, hash, &setup);
    first.follow(1);

    // The server refuses the second player at once, but the refusal takes 150 ms to arrive: it
    // must not be lost with the seat.
    let mut second = Player::join(url, hash, &setup);
    let end = Instant::now() + WAIT;
    let why = loop {
        assert!(Instant::now() < end, "no refusal");
        second.connection.wait(Duration::from_millis(100));
        // Before the receive: once the socket says it closed, what came before the close is
        // queued, so the receive sees it. Asked after, the close could come between the two.
        let closed = second.connection.is_closed();
        let now = second.now();
        let refused = second
            .client
            .receive(&mut second.connection, now)
            .into_iter()
            .find_map(|event| match event {
                ClientEvent::Refused(why) => Some(why),
                _ => None,
            });
        if let Some(why) = refused {
            break why;
        }
        assert!(!closed, "the server closed without the refusal");
    };
    assert_eq!(why, Refusal::Full);
}

/// The file of a client's hashes, as `kepler-player --join … --hashes` writes it.
fn restored(loaded: &[(u64, u64)]) -> String {
    let mut text =
        "# kepler-player: the state hash of each tick restored from the server\n".to_owned();
    for (tick, hash) in loaded {
        text.push_str(&format!("{tick} {hash:016x}\n"));
    }
    text
}

/// Demo 1 of M3: a driver and a watcher play a full round over 150 ms of lag and 2 % loss, and the
/// replay of the server has the hash of each tick that either restored (#829).
#[test]
fn the_replay_of_the_server_has_the_hashes_of_each_client() {
    let folder = support::Project::arena();
    let out = folder.root.join("run.replay");
    let server = Server::start(&[
        "--port",
        "0",
        "--lag",
        "150",
        "--loss",
        "2",
        "--out",
        out.to_str().unwrap(),
    ]);
    let first = server.line_with("arena runs on");
    let url = first
        .split_whitespace()
        .nth(3)
        .unwrap()
        .trim_end_matches(',');
    let said = server.line_with("SHA-256");
    let hash = parse_hash(said.rsplit(' ').next().unwrap());
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    let mut driver = Player::join(url, hash, &setup);
    driver.follow(1);
    let mut watcher = Player::join(url, hash, &setup);
    watcher.follow(1);

    // The hero walks into the lava and stops there, life after life, until the round is lost.
    // Each walk goes a quarter of a second ahead, past the 150 ms that it takes, and again until
    // it arrives.
    let mut sent = None;
    let end = Instant::now() + Duration::from_secs(300);
    while driver.arena.outcome().is_none() {
        assert!(Instant::now() < end, "the round never ended");
        let hero = driver.arena.actors().find(|actor| actor.is_player).unwrap();
        let in_lava = driver.arena.regions_of("player-1").contains(&"LavaPit");
        let walk = if in_lava { [0.0, 0.0] } else { [0.0, -1.0] };
        if !hero.is_down && sent != Some(walk) {
            let now = driver.now();
            let at = driver.client.clock().unwrap().server_tick(now) + 15;
            let bytes = serde_json::to_vec(&Input::Move(walk)).unwrap();
            driver.client.input(at, bytes).unwrap();
            sent = Some(walk);
        }
        driver.follow(1);
        watcher.follow(1);
    }
    assert_eq!(driver.arena.outcome(), Some(kepler_arena::Outcome::Lost));
    driver.follow(10);
    watcher.follow(10);

    support::signal(&server.child, "-INT");
    let stopped = server.line_with("stopped after");
    let mut server = server;
    assert!(server.child.wait().unwrap().success(), "{stopped}");

    let a = folder.root.join("driver.hashes");
    let b = folder.root.join("watcher.hashes");
    std::fs::write(&a, restored(&driver.loaded)).unwrap();
    std::fs::write(&b, restored(&watcher.loaded)).unwrap();
    let check = |files: &[&std::path::Path]| {
        let output = Command::new(env!("CARGO_BIN_EXE_kepler"))
            .args(["replay", "check"])
            .arg(&out)
            .arg("--hashes")
            .args(files)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stdout).into_owned();
        (output.status.code(), said)
    };
    let (code, said) = check(&[&a, &b]);
    assert_eq!(code, Some(0), "{said}");
    assert!(
        said.ends_with("each of the 2 clients has the server's hashes\n"),
        "{said}"
    );

    // A client that restored another state at one tick is named, with that tick.
    let mut wrong = watcher.loaded.clone();
    let middle = wrong.len() / 2;
    wrong[middle].1 ^= 1;
    std::fs::write(&b, restored(&wrong)).unwrap();
    let (code, said) = check(&[&a, &b]);
    assert_eq!(code, Some(1), "{said}");
    let tick = wrong[middle].0;
    let named = format!("watcher.hashes: differs first at tick {tick}, with the state hash");
    assert!(said.contains(&named), "{said}");
    assert!(
        said.ends_with("1 of the 2 clients differ from the server\n"),
        "{said}"
    );
}

fn call(claude: &Agent, request: &Value) -> Value {
    let (code, answer) = claude.send("call", request);
    assert_eq!(code, 0, "{request}: {answer}");
    answer["reply"].clone()
}

#[test]
fn a_hub_session_drives_a_goblin_that_a_lagged_client_sees() {
    const TICKS: u64 = 420;
    let project = Project::new(&[]);
    let member = json!({ "agent": "claude", "roles": ["player"], "writes": [] });
    project.write(".kepler/hub.json", &json!({ "members": [member] }));
    let out = project.root.join("run.replay");
    let ticks = TICKS.to_string();
    let args = [
        "--port", "0", "--hub", "--lag", "50", "--ticks", &ticks, "--out",
    ];
    let server = Server::start_in(
        &project.root,
        &[&args[..], &[out.to_str().unwrap()]].concat(),
    );
    let hub = server.line_with("the hub listens on");
    assert!(
        hub.ends_with("its player sessions drive the goblins"),
        "{hub}"
    );
    let first = server.line_with("arena runs on");
    let url = first
        .split_whitespace()
        .nth(3)
        .unwrap()
        .trim_end_matches(',');
    let said = server.line_with("SHA-256");
    let hash = parse_hash(said.rsplit(' ').next().unwrap());
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    let mut player = Player::join(url, hash, &setup);
    player.follow(1);

    let claude = Agent {
        project: &project,
        name: "claude",
    };
    claude.ok(&["open", "--role", "player", "play goblin-1"]);
    let drive = json!({ "type": "drive", "game": "arena", "character": "goblin-1" });
    assert_eq!(call(&claude, &drive)["deadline"], DEADLINE);
    let hero = json!({ "type": "drive", "game": "arena", "character": "player-1" });
    let (code, _) = claude.send("call", &hero);
    assert_ne!(code, 0, "a player drives the hero");
    let sensed = call(&claude, &json!({ "type": "sense" }));
    assert_eq!(sensed["sight"]["me"]["name"], "goblin-1", "{sensed}");

    let walk = json!({ "type": "act", "action": { "walk": [1.0, 0.0] } });
    let walked = call(&claude, &walk)["tick"].as_u64().unwrap();
    let say = json!({ "type": "act", "action": { "say": "Who goes there?" } });
    let said = call(&claude, &say)["tick"].as_u64().unwrap();
    let bad = json!({ "type": "act", "action": { "say": "two\nlines" } });
    assert_ne!(claude.send("call", &bad).0, 0, "words with a line break");

    // The client sees the goblin follow the session, through the simulated network.
    let goblin = |arena: &Arena| {
        let found = arena.actors().find(|a| a.name == Some("goblin-1"));
        let goblin = found.unwrap();
        (goblin.position.unwrap(), goblin.says.clone())
    };
    let end = Instant::now() + WAIT;
    while player.loaded.last().unwrap().0 <= said {
        assert!(Instant::now() < end, "the client never saw the words");
        player.follow(1);
    }
    let (at, says) = goblin(&player.arena);
    assert_eq!(says.as_deref(), Some("Who goes there?"));
    let sight = player.arena.sight("goblin-1").unwrap();
    assert_eq!(sight.decision, Some(Decision::Walk([1.0, 0.0])));
    let seen = player.loaded.last().unwrap().0;
    while player.loaded.last().unwrap().0 < seen + 30 {
        assert!(Instant::now() < end, "no more snapshots");
        player.follow(1);
    }
    let (later, _) = goblin(&player.arena);
    assert!(
        later.x > at.x,
        "the goblin walks along X: {at:?} to {later:?}"
    );
    claude.ok(&["close"]);

    // The client ends with the server's hash.
    while player.loaded.last().unwrap().0 < TICKS {
        assert!(Instant::now() < end, "the last tick never came");
        player.follow(1);
    }
    let stopped = server.line_with("stopped after");
    let (tick, state) = *player.loaded.last().unwrap();
    assert_eq!(tick, TICKS);
    assert_eq!(
        stopped,
        format!("stopped after {TICKS} ticks, with the state hash {state:016x}")
    );
    let mut server = server;
    assert!(server.child.wait().unwrap().success());

    // The replay has the decision and the words at their ticks, and plays without a session.
    let replay: Replay<Input> = Replay::from_bytes(&std::fs::read(&out).unwrap()).unwrap();
    let inputs: Vec<(u64, &Input)> = replay.inputs.iter().map(|t| (t.tick, &t.input)).collect();
    let decide = Input::Decide {
        character: "goblin-1".into(),
        decision: Decision::Walk([1.0, 0.0]),
    };
    let words = Input::Say {
        character: "goblin-1".into(),
        words: "Who goes there?".into(),
    };
    assert_eq!(inputs, [(walked, &decide), (said, &words)]);
    let again = kepler_replay::play(&replay, Arena::new(&setup, 7), || Arena::new(&setup, 7));
    assert_eq!(again.unwrap().world().hash().unwrap(), state);
}

/// An agent's player: `kepler play --join`, with a request on each line of its stdin and an
/// answer on each line of its stdout.
struct Joined {
    child: Child,
    answers: mpsc::Receiver<String>,
}

impl Joined {
    fn start(url: &str, hash: &str, args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_kepler"))
            .args(["play", "--join", url, "--cert-hash", hash])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (to, answers) = mpsc::channel();
        thread::spawn(move || {
            for line in stdout.lines() {
                if to.send(line.unwrap()).is_err() {
                    return;
                }
            }
        });
        Joined { child, answers }
    }

    /// The answer, or `None` once the run ended.
    fn ask(&mut self, request: &Value) -> Option<Value> {
        use std::io::Write;
        let stdin = self.child.stdin.as_mut().unwrap();
        // It may have left already, at the end of the run.
        writeln!(stdin, "{request}").ok()?;
        let line = match self.answers.recv_timeout(WAIT) {
            Ok(line) => line,
            Err(mpsc::RecvTimeoutError::Disconnected) => return None,
            Err(mpsc::RecvTimeoutError::Timeout) => panic!("no answer to {request}"),
        };
        let answer: Value = serde_json::from_str(&line).unwrap();
        if let Some(error) = answer["error"].as_str() {
            assert!(error.starts_with("the run ended"), "{request}: {answer}");
            return None;
        }
        Some(answer)
    }

    fn sense(&mut self) -> Option<Value> {
        self.ask(&json!({ "type": "sense" }))
    }

    fn act(&mut self, action: Value) -> Option<u64> {
        let answer = self.ask(&json!({ "type": "act", "action": action }))?;
        answer["tick"].as_u64()
    }

    /// Ends stdin, so that it leaves, and waits for it.
    fn leave(mut self) {
        drop(self.child.stdin.take());
        assert!(self.child.wait().unwrap().success());
    }
}

/// #866: two agents with fixed policies, no model, play arena against each other through `kepler
/// play --join`: one drives the hero, the other goblin-1. Their inputs are ordinary inputs on the
/// wire, so the server's replay has them, and plays to each agent's hashes with no agent running.
#[test]
fn two_agents_play_each_other_and_the_replay_needs_neither() {
    let folder = support::Project::arena();
    let out = folder.root.join("run.replay");
    let (a, b) = (
        folder.root.join("hero.hashes"),
        folder.root.join("goblin.hashes"),
    );
    let server = Server::start(&["--port", "0", "--out", out.to_str().unwrap()]);
    let first = server.line_with("arena runs on");
    let url = first
        .split_whitespace()
        .nth(3)
        .unwrap()
        .trim_end_matches(',');
    let said = server.line_with("SHA-256");
    let hash = said.rsplit(' ').next().unwrap();

    // The goblin's agent joins first, so it drives the hero until it asks for the goblin.
    let goblin_args = ["--as", "goblin-1", "--hashes", b.to_str().unwrap()];
    let mut goblin = Joined::start(url, hash, &goblin_args);
    let sensed = goblin.sense().unwrap();
    assert_eq!(sensed["character"], "goblin-1", "{sensed}");
    assert_eq!(sensed["sight"]["me"]["name"], "goblin-1", "{sensed}");
    assert!(server.line_with("joined from").ends_with("drives the hero"));
    assert_eq!(server.line_with("goblin-1"), "player 0 plays goblin-1");
    // Nobody else plays goblin-1 now.
    let mut other = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args([
            "play",
            "--join",
            url,
            "--cert-hash",
            hash,
            "--as",
            "goblin-1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        let mut stdin = other.stdin.take().unwrap();
        writeln!(stdin, "{}", json!({ "type": "sense" })).unwrap();
    }
    let output = other.wait_with_output().unwrap();
    let why = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{why}");
    assert!(
        why.contains("can't play goblin-1: another player plays goblin-1"),
        "{why}"
    );
    assert_eq!(server.line_with("left"), "player 1 left");

    let mut hero = Joined::start(url, hash, &["--hashes", a.to_str().unwrap()]);
    let sensed = hero.sense().unwrap();
    assert_eq!(sensed["character"], "player-1", "{sensed}");
    assert_eq!(sensed["watches"], false, "{sensed}");
    assert!(server.line_with("joined from").ends_with("drives the hero"));

    // The hero walks at goblin-1 and casts at it. The goblin chases the hero once it sees it, and
    // decides again before its decision runs out. They play until one of them goes down.
    let (mut walked, mut fired) = (0, 0);
    let mut until = 0;
    let down = loop {
        let Some(seen) = goblin.sense() else {
            panic!("the run ended before either went down")
        };
        let tick = seen["tick"].as_u64().unwrap();
        let sees = seen["sight"]["sees"].as_array().unwrap();
        let sees_hero = sees.iter().any(|seen| seen["name"] == "player-1");
        if tick + 30 >= until {
            let decision = if sees_hero {
                json!({ "chase": "player-1" })
            } else {
                json!("stand")
            };
            goblin.act(decision).unwrap();
            until = tick + DEADLINE;
        }
        let seen = hero.sense().unwrap();
        let tick = seen["tick"].as_u64().unwrap();
        let screen = seen["screen"].as_array().unwrap();
        let fallen = screen.iter().find(|actor| actor["down"] == true);
        if let Some(fallen) = fallen {
            break fallen["name"].as_str().unwrap().to_owned();
        }
        let at = |name: &str| {
            let actor = screen.iter().find(|a| a["name"] == name).unwrap();
            let p = &actor["position"];
            (p[0].as_f64().unwrap_or(0.0), p[2].as_f64().unwrap_or(0.0))
        };
        let ((hx, hz), (gx, gz)) = (at("player-1"), at("goblin-1"));
        if tick >= walked + 10 {
            let (dx, dz) = (gx - hx, gz - hz);
            let length = dx.hypot(dz).max(1e-3);
            // The scene's forward is -z.
            hero.act(json!({ "walk": [dx / length, -dz / length] }))
                .unwrap();
            walked = tick;
            if tick >= fired + 60 {
                hero.act(json!({ "press": "Fire" })).unwrap();
                fired = tick;
            }
        }
    };
    // The hero's fireballs usually win against the goblin's claws.
    assert!(["goblin-1", "player-1"].contains(&down.as_str()), "{down}");
    support::signal(&server.child, "-INT");
    let stopped = server.line_with("stopped after");
    goblin.leave();
    hero.leave();
    let mut server = server;
    assert!(server.child.wait().unwrap().success(), "{stopped}");

    // Each agent's inputs are in the server's replay.
    let replay: Replay<Input> = Replay::from_bytes(&std::fs::read(&out).unwrap()).unwrap();
    let inputs: Vec<&Input> = replay.inputs.iter().map(|timed| &timed.input).collect();
    let decided = |input: &&&Input| matches!(input, Input::Decide { character, .. } if character == "goblin-1");
    assert!(inputs.iter().any(|input| decided(&input)), "{inputs:?}");
    assert!(inputs.contains(&&Input::Press("Fire".into())), "{inputs:?}");
    assert!(inputs.iter().any(|input| matches!(input, Input::Move(_))));

    // The replay plays to the hashes that each agent saw, with no agent running.
    let output = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(["replay", "check"])
        .arg(&out)
        .arg("--hashes")
        .args([&a, &b])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout).into_owned();
    assert_eq!(output.status.code(), Some(0), "{said}");
    assert!(
        said.ends_with("each of the 2 clients has the server's hashes\n"),
        "{said}"
    );
}

/// A script that pipes its actions and closes stdin at once: the player stays until they reached
/// the server and ran. Before, it left after one send, and the server dropped the actions of a
/// player that left before their tick.
#[test]
fn a_player_whose_stdin_ends_stays_until_its_actions_ran() {
    let folder = support::Project::arena();
    let out = folder.root.join("run.replay");
    let server = Server::start(&["--port", "0", "--out", out.to_str().unwrap()]);
    let first = server.line_with("arena runs on");
    let url = first
        .split_whitespace()
        .nth(3)
        .unwrap()
        .trim_end_matches(',');
    let said = server.line_with("SHA-256");
    let hash = said.rsplit(' ').next().unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(["play", "--join", url, "--cert-hash", hash])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        let mut stdin = child.stdin.take().unwrap();
        for action in [json!({ "walk": [1, 0] }), json!({ "press": "Fire" })] {
            writeln!(stdin, "{}", json!({ "type": "act", "action": action })).unwrap();
        }
    }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let answers = String::from_utf8_lossy(&output.stdout);
    assert_eq!(answers.lines().count(), 2, "{answers}");
    assert!(
        answers.lines().all(|line| line.starts_with("{\"tick\":")),
        "{answers}"
    );
    assert_eq!(server.line_with("left"), "player 0 left");

    support::signal(&server.child, "-INT");
    let stopped = server.line_with("stopped after");
    let mut server = server;
    assert!(server.child.wait().unwrap().success(), "{stopped}");
    let replay: Replay<Input> = Replay::from_bytes(&std::fs::read(&out).unwrap()).unwrap();
    let inputs: Vec<&Input> = replay.inputs.iter().map(|timed| &timed.input).collect();
    assert!(inputs.contains(&&Input::Move([1.0, 0.0])), "{inputs:?}");
    assert!(inputs.contains(&&Input::Press("Fire".into())), "{inputs:?}");
}

/// 24 goblin words, each near the most bytes, fill a few datagrams. The client sends the oldest
/// that fit one until the server has them, so over 150 ms of lag the later ones leave round trips
/// later. Before, they all got ticks for the first round trip, came too late, and the server
/// refused them, while the agent heard ticks.
#[test]
fn a_batch_of_long_words_over_lag_reaches_the_replay_whole() {
    let folder = support::Project::arena();
    let out = folder.root.join("run.replay");
    let server = Server::start(&[
        "--port",
        "0",
        "--lag",
        "150",
        "--out",
        out.to_str().unwrap(),
    ]);
    let first = server.line_with("arena runs on");
    let url = first
        .split_whitespace()
        .nth(3)
        .unwrap()
        .trim_end_matches(',');
    let said = server.line_with("SHA-256");
    let hash = said.rsplit(' ').next().unwrap();

    let words: Vec<String> = (0..24)
        .map(|n| format!("{n:02} {}", "a".repeat(kepler_arena::MOST_WORDS - 3)))
        .collect();
    let mut child = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args([
            "play",
            "--join",
            url,
            "--cert-hash",
            hash,
            "--as",
            "goblin-1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        let mut stdin = child.stdin.take().unwrap();
        for say in &words {
            let action = json!({ "say": say });
            writeln!(stdin, "{}", json!({ "type": "act", "action": action })).unwrap();
        }
    }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let answers = String::from_utf8_lossy(&output.stdout);
    assert_eq!(answers.lines().count(), words.len(), "{answers}");
    assert!(
        answers.lines().all(|line| line.starts_with("{\"tick\":")),
        "{answers}"
    );
    assert_eq!(server.line_with("left"), "player 0 left");

    support::signal(&server.child, "-INT");
    let stopped = server.line_with("stopped after");
    let mut server = server;
    assert!(server.child.wait().unwrap().success(), "{stopped}");
    let replay: Replay<Input> = Replay::from_bytes(&std::fs::read(&out).unwrap()).unwrap();
    let said: Vec<&str> = replay
        .inputs
        .iter()
        .filter_map(|timed| match &timed.input {
            Input::Say { character, words } if character == "goblin-1" => Some(words.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(said.len(), words.len(), "{answers}");
    assert_eq!(said, words, "every word, in order");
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
    // Each push of the burst is in the journal, alone at the tick that the agent was given: the
    // runtime keeps one set of actions for each player and tick, so a second would replace it.
    let bytes = std::fs::read(&out).unwrap();
    let replay: Replay<kepler_runtime::Actions> = Replay::from_bytes(&bytes).unwrap();
    let ticks = [1, 2].map(|i| answers[i]["tick"].as_u64().unwrap());
    assert!(ticks[0] < ticks[1], "{answers:?}");
    for (tick, value) in ticks.into_iter().zip([1.0, 2.0]) {
        let pushed: Vec<_> = replay.inputs_at(tick).collect();
        let push = kepler_runtime::Actions {
            player: 0,
            values: [("Push".to_owned(), value)].into(),
        };
        assert_eq!(pushed, [&push], "at tick {tick}");
    }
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
    let replay: Replay<kepler_runtime::Actions> = Replay::from_bytes(&bytes).unwrap();
    for (answer, value) in answers.iter().zip(1..=PUSHES) {
        let tick = answer["tick"]
            .as_u64()
            .unwrap_or_else(|| panic!("{answer}"));
        let push = kepler_runtime::Actions {
            player: 0,
            values: [("Push".to_owned(), value as f64)].into(),
        };
        let pushed: Vec<_> = replay.inputs_at(tick).collect();
        assert_eq!(pushed, [&push], "push {value} at tick {tick}");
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
    assert!(
        said.contains("--hub doesn't host a project's run"),
        "{said}"
    );

    let server = Server::start(&[folder, "--port", "0", "--lag", "50"]);
    let first = server.line_with("still-field runs on");
    let url = first
        .split_whitespace()
        .nth(3)
        .unwrap()
        .trim_end_matches(',');
    let said = server.line_with("SHA-256");
    let hash = said.rsplit(' ').next().unwrap();

    let pilot = project_agent(
        folder,
        url,
        hash,
        &[
            r#"{"type": "sense"}"#,
            r#"{"type": "act", "action": {"Push": "hard"}}"#,
        ],
    );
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
    assert!(server.line_with("takes").ends_with("takes watch"));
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
