//! `kepler play <project> --join <url> --cert-hash <hash>`: an agent plays a project that
//! `kepler serve-game <project>` runs, through the project's own actions and roles.
//!
//! It asks for a seat as an agent, see `serve/project.rs`. Then, a line of JSON each:
//!
//! - `{"type": "sense"}` gives the tick, the agent's player and role, the actions it may send, and
//!   a general view of the entities that its role controls, from the newest snapshot.
//! - `{"type": "act", "action": {"Push": 1}}` sends the values of actions for a tick soon, and
//!   gives that tick. An action it doesn't send is 0 at that tick.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    io::{self, Write},
    sync::mpsc,
    time::Instant,
};

use kepler_content::Kind;
use kepler_replay::Game;
use kepler_runtime::Actions;
use kepler_wire::{Client, ClientEvent, Transport, socket};
use serde_json::{Value, json};

use super::{LOOK, MARGIN, Options, Request, fits, lead, newer, read_lines, settled};
use crate::{
    games::Start,
    play::{DONE, FAILED, Failure, wrong},
    project::{self, Folder, Run},
    serve::project::{SEAT, TAKE, WATCH},
};

/// As `kepler serve-game`'s. The snapshots replace the whole world, so it matters only until the
/// first one came.
const SEED: u64 = crate::live::SEED;

/// What the server gave the agent.
#[derive(Debug, PartialEq)]
enum Seat {
    /// It asked, and waits for the answer.
    Asked,
    /// No role takes it.
    Watches,
    /// Its number in the runtime's actions, and its role.
    Plays(u32, String),
}

impl Seat {
    /// The seat after the server said `bytes`. Anything else it says is ignored.
    fn hears(self, bytes: &[u8]) -> Seat {
        let Ok(text) = std::str::from_utf8(bytes) else {
            return self;
        };
        if text == WATCH {
            return Seat::Watches;
        }
        let seat = text
            .strip_prefix(SEAT)
            .and_then(|rest| rest.split_once(' '));
        match seat.and_then(|(number, role)| Some((number.parse().ok()?, role))) {
            Some((number, role)) => Seat::Plays(number, role.to_owned()),
            None => self,
        }
    }
}

struct Player {
    folder: Folder,
    client: Client,
    connection: socket::Connection,
    start: Instant,
    run: Run,
    seat: Seat,
    /// The actions that its role may send.
    may_send: BTreeSet<String>,
    loaded: Vec<(u64, u64)>,
    last_tick: u64,
    unacked: VecDeque<kepler_wire::Input>,
}

pub fn run(options: &Options, folder: &std::path::Path) -> Result<u8, Failure> {
    let failed = |why: String| Failure(FAILED, why);
    if options.character.is_some() {
        return Err(wrong(
            "a project gives roles, not characters: leave out --as",
        ));
    }
    let folder = Folder::read(folder)?;
    let run = folder.start(SEED)?;
    let mut connection = socket::connect(&options.url, options.hash)
        .map_err(|e| failed(format!("can't join {}: {e}", options.url)))?;
    let mut client = Client::new();
    let start = Instant::now();
    client
        .join(&mut connection, 0)
        .map_err(|e| failed(e.to_string()))?;
    let mut player = Player {
        folder,
        client,
        connection,
        start,
        run,
        seat: Seat::Asked,
        may_send: BTreeSet::new(),
        loaded: vec![],
        last_tick: 0,
        unacked: VecDeque::new(),
    };

    let requests = read_lines();
    let mut waiting: Vec<String> = vec![];
    let mut out = io::stdout().lock();
    let mut said = |line: Value| -> Result<(), Failure> {
        writeln!(out, "{line}")
            .and_then(|()| out.flush())
            .map_err(|e| failed(e.to_string()))
    };
    let ended = loop {
        player.connection.wait(LOOK);
        if let Some(why) = player.receive()? {
            break Some(why);
        }
        let open = loop {
            match requests.try_recv() {
                Ok(line) => waiting.push(line),
                Err(mpsc::TryRecvError::Empty) => break true,
                Err(mpsc::TryRecvError::Disconnected) => break false,
            }
        };
        if player.ready() {
            while let Some(line) = waiting.first() {
                let Some(answer) = player.answer(line) else {
                    break;
                };
                said(answer)?;
                waiting.remove(0);
            }
        }
        let now = player.now();
        if player.client.welcome().is_some() {
            player
                .client
                .send(&mut player.connection, now)
                .map_err(|e| failed(e.to_string()))?;
        }
        if !open && waiting.is_empty() && player.settled() {
            break None;
        }
    };
    if let Some(path) = &options.hashes {
        let mut text =
            "# kepler play --join: the state hash of each tick from the server\n".to_owned();
        for (tick, hash) in &player.loaded {
            text.push_str(&format!("{tick} {hash:016x}\n"));
        }
        fs::write(path, text).map_err(|e| failed(format!("{}: {e}", path.display())))?;
    }
    if let Some(why) = ended {
        for _ in waiting.drain(..) {
            said(json!({ "error": format!("the run ended: {why}") }))?;
        }
        eprintln!("{why}");
    }
    Ok(DONE)
}

impl Player {
    fn now(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_micros()).unwrap_or(u64::MAX)
    }

    /// Whether it knows its seat and has seen the game once.
    fn ready(&self) -> bool {
        !self.loaded.is_empty() && self.seat != Seat::Asked
    }

    fn settled(&self) -> bool {
        let newest = self.loaded.last().map(|(tick, _)| *tick);
        settled(self.client.pending(), newest, self.last_tick)
    }

    /// Takes in what came. `Some` once the run can't be followed any more, and why.
    fn receive(&mut self) -> Result<Option<String>, Failure> {
        let failed = |why: String| Failure(FAILED, why);
        if self.connection.is_closed() {
            return Ok(Some("the server closed the connection".into()));
        }
        let now = self.now();
        for event in self.client.receive(&mut self.connection, now) {
            match event {
                ClientEvent::Welcome(_) => {
                    let ask = format!("{TAKE}agent").into_bytes();
                    self.client
                        .send_reliable(&mut self.connection, ask)
                        .map_err(|e| failed(e.to_string()))?;
                }
                ClientEvent::Refused(why) => {
                    return Err(failed(format!("the server refused the player: {why:?}")));
                }
                ClientEvent::Snapshot(rebuilt) if !newer(rebuilt.tick(), &self.loaded) => {}
                ClientEvent::Snapshot(rebuilt) => {
                    let world = self.run.world_mut();
                    world
                        .load(rebuilt.snapshot())
                        .map_err(|e| failed(e.to_string()))?;
                    let hash = world.hash().map_err(|e| failed(e.to_string()))?;
                    self.loaded.push((world.tick(), hash));
                    self.client
                        .keep(&mut self.connection, rebuilt)
                        .map_err(|e| failed(e.to_string()))?;
                }
                ClientEvent::Reliable(bytes) => {
                    let seat = std::mem::replace(&mut self.seat, Seat::Asked);
                    self.seat = seat.hears(&bytes);
                    self.may_send = self.role_actions();
                }
                ClientEvent::Dropped(_) => {}
            }
        }
        Ok(None)
    }

    /// The actions that the agent's role may send: those of its sets and its own.
    fn role_actions(&self) -> BTreeSet<String> {
        let Seat::Plays(_, role) = &self.seat else {
            return BTreeSet::new();
        };
        let project = self.folder.project();
        let Some(role) = project.roles.iter().find(|r| &r.name == role) else {
            return BTreeSet::new();
        };
        let mut actions: BTreeSet<String> = role.actions.iter().cloned().collect();
        let in_role = |name: &str| role.sets.iter().any(|set| set == name);
        let sets = project
            .game
            .documents
            .iter()
            .filter(|d| d.kind == Kind::InputActionSet);
        let sets = sets.filter(|d| d.name().is_some_and(in_role));
        let lists = sets.filter_map(|d| d.value.as_map()?.get("actions")?.as_list());
        let names = lists.flatten().filter_map(kepler_content::Value::as_text);
        actions.extend(names.map(str::to_owned));
        actions
    }

    /// The answer to a line. `None` while an action has to wait for those before it.
    fn answer(&mut self, line: &str) -> Option<Value> {
        let Ok(request) = serde_json::from_str::<Request>(line) else {
            let why = r#"a request is {"type": "sense"} or {"type": "act", "action": {<action>: <number>}}"#;
            return Some(json!({ "error": why }));
        };
        match request {
            Request::Sense => Some(self.sense()),
            Request::Act { action } => match self.act(action) {
                Ok(Some(tick)) => Some(json!({ "tick": tick })),
                Ok(None) => None,
                Err(why) => Some(json!({ "error": why })),
            },
        }
    }

    fn sense(&self) -> Value {
        let tick = self.run.world().tick();
        let Seat::Plays(number, role) = &self.seat else {
            return json!({ "tick": tick, "watches": true });
        };
        json!({
            "tick": tick,
            "player": number,
            "role": role,
            "actions": self.may_send,
            "controls": project::controlled(self.folder.project(), role, self.run.world()),
        })
    }

    /// Sends the values of actions, and gives their tick. `None` if it has to wait for the inputs
    /// before it.
    fn act(&mut self, action: Value) -> Result<Option<u64>, String> {
        let Seat::Plays(number, _) = &self.seat else {
            return Err("no role takes this player, so it watches".into());
        };
        let values: BTreeMap<String, f64> = serde_json::from_value(action)
            .map_err(|_| r#"an action is {<action>: <number>}, such as {"Push": 1}"#.to_owned())?;
        if let Some(name) = values.keys().find(|name| !self.may_send.contains(*name)) {
            return Err(format!("the role can't send {name}"));
        }
        let input = Actions {
            player: *number,
            values,
        };
        let bytes = serde_json::to_vec(&input).map_err(|e| e.to_string())?;
        let acked = self.unacked.len().saturating_sub(self.client.pending());
        self.unacked.drain(..acked);
        if !fits(&self.unacked, &bytes, self.connection.max_datagram())? {
            return Ok(None);
        }
        let now = self.now();
        let clock = self
            .client
            .clock()
            .ok_or("the server hasn't welcomed it yet")?;
        let lead = lead(clock.round_trip(), clock.tick_micros());
        let server_tick = clock.server_tick(now);
        let tick = next_tick(server_tick + lead, self.last_tick);
        if !in_window(tick, server_tick, clock.round_trip(), clock.tick_micros()) {
            return Ok(None);
        }
        self.client
            .input(tick, bytes.clone())
            .map_err(|e| e.to_string())?;
        self.unacked.push_back(kepler_wire::Input { tick, bytes });
        self.last_tick = tick;
        Ok(Some(tick))
    }
}

/// The tick of the next action: the tick it wants, but after the last one. The runtime keeps one
/// set of actions for each player and tick, so a second one at the same tick would replace the
/// first.
fn next_tick(wanted: u64, last_tick: u64) -> u64 {
    wanted.max(last_tick + 1)
}

/// Whether an action for `tick` reaches the server within the ticks it takes early. It gets there
/// half a round trip after `server_tick`, less [`MARGIN`] for the estimate of the clock. A burst
/// gives each action its own tick, so it can run ahead of the server: the next one waits.
fn in_window(tick: u64, server_tick: u64, round_trip: u64, tick_micros: u32) -> bool {
    let transit = (round_trip / 2) / u64::from(tick_micros.max(1));
    let early = kepler_server::Config::DEFAULT.early;
    tick <= (server_tick + transit + early).saturating_sub(MARGIN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_waits_for_the_servers_early_window() {
        let early = kepler_server::Config::DEFAULT.early;
        assert!(in_window(10 + early - MARGIN, 10, 0, 16_667));
        assert!(
            !in_window(10 + early - MARGIN + 1, 10, 0, 16_667),
            "too far ahead"
        );
        // 100 ms each way is 5 whole ticks on the way, which the server runs before it reads it.
        assert!(in_window(10 + early - MARGIN + 5, 10, 200_000, 16_667));
        assert!(!in_window(10 + early - MARGIN + 6, 10, 200_000, 16_667));
        // Whatever the lag, the tick that a lone action wants is in the window.
        for round_trip in [0, 150_000, 4_000_000] {
            assert!(in_window(
                10 + lead(round_trip, 16_667),
                10,
                round_trip,
                16_667
            ));
        }
    }

    #[test]
    fn each_action_has_its_own_tick() {
        assert_eq!(next_tick(10, 0), 10);
        assert_eq!(next_tick(10, 10), 11, "a burst never shares a tick");
        assert_eq!(next_tick(10, 11), 12);
        assert_eq!(next_tick(20, 12), 20, "a later tick as it wants");
    }

    #[test]
    fn a_project_gives_no_characters() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/projects/still");
        let options = Options {
            url: "https://127.0.0.1:1".into(),
            hash: [0; 32],
            character: Some("someone".into()),
            hashes: None,
            documents: None,
            project: Some(folder.clone()),
        };
        let Err(Failure(code, why)) = run(&options, &folder) else {
            panic!("--as with a project ran");
        };
        assert_eq!(code, crate::play::USED_WRONG);
        assert!(why.contains("leave out --as"), "{why}");
    }

    #[test]
    fn the_agent_hears_its_seat() {
        assert_eq!(
            Seat::Asked.hears(b"seat 0 pilot"),
            Seat::Plays(0, "pilot".into())
        );
        assert_eq!(Seat::Asked.hears(b"watch"), Seat::Watches);
        assert_eq!(Seat::Asked.hears(b"seat x pilot"), Seat::Asked);
        assert_eq!(Seat::Asked.hears(b"drive"), Seat::Asked);
    }
}
