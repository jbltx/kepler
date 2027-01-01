//! `kepler play --join <url> --cert-hash <hash>`: a player of `kepler serve-game` that an agent
//! drives, through lines of JSON on stdin and stdout. It sends the same messages as a person's
//! player: its inputs are ordinary inputs on the wire, so they go into the server's journal, and
//! the replay of the run needs no agent.
//!
//! Each line on stdin is a request, and each gets one line on stdout:
//!
//! - `{"type": "sense"}` gives what the character sees, from the newest snapshot.
//! - `{"type": "act", "action": …}` sends an action for a tick soon, and gives that tick.

use std::{
    collections::VecDeque,
    fs,
    io::{self, BufRead, Write},
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

use kepler_arena::{Action, Arena, Input, Setup};
use kepler_replay::Game;
use kepler_wire::{Client, ClientEvent, MAX_INPUT, Message, Transport, socket};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::play::{DONE, FAILED, Failure, wrong};

mod project;

/// What `kepler serve-game` sends reliably: see its `WATCH`, `DRIVE`, `PLAY` and `NOT`.
const WATCH: &[u8] = b"watch";
const DRIVE: &[u8] = b"drive";
const PLAY: &str = "play ";
const NOT: &str = "not ";
/// The seed of `kepler serve-game`. The snapshots replace the whole world, so it matters only
/// until the first one came.
const SEED: u64 = crate::live::SEED;
/// How long the player waits for the server at most before it looks at its requests again.
const LOOK: Duration = Duration::from_millis(5);
/// Ticks that an action goes ahead on top of the way to the server.
const MARGIN: u64 = 2;
/// The most inputs that the server takes from one player for one tick. A later one goes a tick on.
const PER_TICK: usize = kepler_server::Config::DEFAULT.inputs_per_tick;

#[derive(Debug, PartialEq)]
pub struct Options {
    pub url: String,
    pub hash: [u8; 32],
    /// The character it plays. Without it, the hero, if the server lets it drive.
    pub character: Option<String>,
    /// Where the tick and state hash of each snapshot go when it ends.
    pub hashes: Option<PathBuf>,
    pub documents: Option<PathBuf>,
    /// A project folder: the run is of that project, through the runtime.
    pub project: Option<PathBuf>,
}

/// What the hero does, as `kepler-player`'s keys would: `{"walk": [x, z]}`, `{"press": "Fire"}`
/// or `"restart"`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Hero {
    Walk([f32; 2]),
    Press(String),
    Restart,
}

impl Hero {
    fn input(self) -> Input {
        match self {
            Hero::Walk(walk) => Input::Move(walk),
            Hero::Press(action) => Input::Press(action),
            Hero::Restart => Input::Restart,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Request {
    Sense,
    Act { action: Value },
}

/// The SHA-256 of a certificate, as `kepler serve-game` prints it: 64 hex digits.
pub fn parse_hash(text: &str) -> Result<[u8; 32], Failure> {
    let why = || wrong("--cert-hash takes the 64 hex digits that `kepler serve-game` prints");
    if text.len() != 64 || !text.is_ascii() {
        return Err(why());
    }
    let mut hash = [0; 32];
    for (i, byte) in hash.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).map_err(|_| why())?;
    }
    Ok(hash)
}

/// Whom the player plays, as the server said.
#[derive(Debug, PartialEq)]
enum Role {
    /// Before the server said whether it drives the hero or watches. Its first snapshot may come
    /// before the word: they travel apart.
    Joining,
    Hero,
    Watches,
    /// It asked for the goblin, and waits for the answer.
    Asked(String),
    Goblin(String),
}

impl Role {
    /// Whether the player knows what it plays.
    fn known(&self) -> bool {
        !matches!(self, Role::Joining | Role::Asked(_))
    }

    /// The role after the server said `bytes`. The server says `watch` only when the player
    /// joins, and `drive` then or later. Each comes on a stream of its own, so `drive` may come
    /// first: a `watch` after it is old, and the player keeps driving.
    fn hears(self, bytes: &[u8]) -> Result<Role, String> {
        if let Role::Asked(name) | Role::Goblin(name) = &self {
            let text = String::from_utf8_lossy(bytes);
            if let Some(why) = text.strip_prefix(NOT) {
                return Err(format!("can't play {name}: {why}"));
            }
            if text.strip_prefix(PLAY) == Some(name.as_str()) {
                return Ok(Role::Goblin(name.clone()));
            }
            return Ok(self);
        }
        match self {
            Role::Joining | Role::Watches if bytes == WATCH => Ok(Role::Watches),
            Role::Joining | Role::Hero | Role::Watches if bytes == DRIVE => Ok(Role::Hero),
            role => Ok(role),
        }
    }
}

struct Player {
    client: Client,
    connection: socket::Connection,
    start: Instant,
    arena: Arena,
    role: Role,
    /// The tick and the state hash of each snapshot that it loaded.
    loaded: Vec<(u64, u64)>,
    /// The tick of the last action: the next never goes earlier.
    last_tick: u64,
    /// How many actions it sent for `last_tick`.
    at_last_tick: usize,
    /// The inputs that it sent, the newest last, as many as the server hasn't acknowledged.
    unacked: VecDeque<kepler_wire::Input>,
}

pub fn run(options: &Options) -> Result<u8, Failure> {
    if let Some(folder) = &options.project {
        return project::run(options, folder);
    }
    let failed = |why: String| Failure(FAILED, why);
    let setup = match &options.documents {
        Some(folder) => {
            let loaded = kepler_content::load_folder(folder)
                .map_err(|e| wrong(format!("{}: {e}", folder.display())))?;
            Setup::new(loaded).map_err(|e| wrong(format!("{}: {e}", folder.display())))?
        }
        None => Setup::from_texts(&kepler_arena::DOCUMENTS).expect("arena has its own"),
    };
    let arena = Arena::new(&Arc::new(setup), SEED);
    let hero = arena.actors().find(|actor| actor.is_player);
    let hero = hero.and_then(|actor| actor.name).map(str::to_owned);
    let role = match &options.character {
        Some(name) if Some(name) == hero.as_ref() => Role::Joining,
        Some(name) => match arena.actors().find(|actor| actor.name == Some(name)) {
            Some(_) => Role::Asked(name.clone()),
            None => return Err(wrong(format!("arena has no {name}"))),
        },
        None => Role::Joining,
    };
    let hero = hero.ok_or_else(|| failed("arena has no hero".into()))?;

    let mut connection = socket::connect(&options.url, options.hash)
        .map_err(|e| failed(format!("can't join {}: {e}", options.url)))?;
    let mut client = Client::new();
    let start = Instant::now();
    client
        .join(&mut connection, 0)
        .map_err(|e| failed(e.to_string()))?;
    let mut player = Player {
        client,
        connection,
        start,
        arena,
        role,
        loaded: vec![],
        last_tick: 0,
        at_last_tick: 0,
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
        // A request waits until the player knows what it plays and has seen the game once.
        // An action waits, and those after it, until it can go with the datagram on its way.
        if player.ready() {
            while let Some(line) = waiting.first() {
                let Some(answer) = player.answer(line, &hero) else {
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
        // At the end of stdin, the actions it sent still have to reach the server and run.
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
        if !player.settled() {
            eprintln!(
                "the actions up to tick {} may not have run: the run ended first",
                player.last_tick
            );
        }
        // Each request that waits hears that the run ended.
        for _ in waiting.drain(..) {
            said(json!({ "error": format!("the run ended: {why}") }))?;
        }
        eprintln!("{why}");
    }
    Ok(DONE)
}

/// Whether the actions are done: the server acknowledged each, and the newest snapshot comes after
/// the tick of the last, `last_tick`, which is 0 before the first.
fn settled(pending: usize, newest: Option<u64>, last_tick: u64) -> bool {
    pending == 0 && (last_tick == 0 || newest.is_some_and(|tick| tick > last_tick))
}

/// The tick of the next action, and how many go to it then: the tick it wants, but never before
/// the last one, and a tick on once the last one has as many as the server takes from one player.
fn schedule(wanted: u64, last_tick: u64, at_last_tick: usize) -> (u64, usize) {
    match wanted.max(last_tick) {
        tick if tick > last_tick => (tick, 1),
        tick if at_last_tick < PER_TICK => (tick, at_last_tick + 1),
        tick => (tick + 1, 1),
    }
}

/// How many ticks ahead of the server's an action goes: the way there, half the round trip, and a
/// tick and [`MARGIN`] on top. It reaches the server those few ticks early, whatever the lag:
/// the server takes an input at most `Config::early` ticks early.
fn lead(round_trip: u64, tick_micros: u32) -> u64 {
    (round_trip / 2).div_ceil(u64::from(tick_micros.max(1))) + 1 + MARGIN
}

/// Whether an input of `bytes` goes in the same datagram as the inputs that wait, `unacked`.
/// [`Client::send`] sends only the oldest that fit one datagram until the server has them, so a
/// later one would leave a round trip later, and come too late for its tick.
///
/// An input longer than [`MAX_INPUT`] is an error: the server never takes it, and encoding it
/// with the others would panic.
fn fits(
    unacked: &VecDeque<kepler_wire::Input>,
    bytes: &[u8],
    max_datagram: usize,
) -> Result<bool, String> {
    if bytes.len() > MAX_INPUT {
        return Err(kepler_wire::Error::InputTooLong { len: bytes.len() }.to_string());
    }
    if unacked.is_empty() {
        return Ok(true);
    }
    let mut inputs: Vec<kepler_wire::Input> = unacked.iter().cloned().collect();
    inputs.push(kepler_wire::Input {
        tick: u64::MAX,
        bytes: bytes.to_vec(),
    });
    Ok(Message::Inputs { first: 0, inputs }.encode().len() <= max_datagram)
}

/// Whether a snapshot of `tick` is newer than the newest one that the player loaded. A batch of
/// datagrams may bring them out of order, and the client filters only against the ones it kept.
fn newer(tick: u64, loaded: &[(u64, u64)]) -> bool {
    loaded.last().is_none_or(|(newest, _)| tick > *newest)
}

/// The lines of stdin, on a thread of their own. The channel closes at the end of stdin.
fn read_lines() -> mpsc::Receiver<String> {
    let (to, from) = mpsc::channel();
    thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            let Ok(line) = line else { return };
            if !line.trim().is_empty() && to.send(line).is_err() {
                return;
            }
        }
    });
    from
}

impl Player {
    fn now(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_micros()).unwrap_or(u64::MAX)
    }

    fn ready(&self) -> bool {
        !self.loaded.is_empty() && self.role.known()
    }

    /// Whether every action it sent reached the server and its tick ran.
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
                    if let Role::Asked(name) = &self.role {
                        let ask = format!("{PLAY}{name}").into_bytes();
                        self.client
                            .send_reliable(&mut self.connection, ask)
                            .map_err(|e| failed(e.to_string()))?;
                    }
                }
                ClientEvent::Refused(why) => {
                    return Err(failed(format!("the server refused the player: {why:?}")));
                }
                ClientEvent::Snapshot(rebuilt) if !newer(rebuilt.tick(), &self.loaded) => {}
                ClientEvent::Snapshot(rebuilt) => {
                    let world = self.arena.world_mut();
                    world
                        .load(rebuilt.snapshot())
                        .map_err(|e| failed(e.to_string()))?;
                    let hash = world.hash().map_err(|e| failed(e.to_string()))?;
                    self.loaded.push((world.tick(), hash));
                    self.client
                        .keep(&mut self.connection, rebuilt)
                        .map_err(|e| failed(e.to_string()))?;
                }
                ClientEvent::Reliable(bytes) => self.told(&bytes)?,
                ClientEvent::Dropped(_) => {}
            }
        }
        Ok(None)
    }

    fn told(&mut self, bytes: &[u8]) -> Result<(), Failure> {
        let role = std::mem::replace(&mut self.role, Role::Joining);
        self.role = role.hears(bytes).map_err(|why| Failure(FAILED, why))?;
        Ok(())
    }

    /// The answer to a line of a request. `None` while an action has to wait for those before it.
    fn answer(&mut self, line: &str, hero: &str) -> Option<Value> {
        let request = match serde_json::from_str::<Request>(line) {
            Ok(request) => request,
            Err(_) => {
                let why = r#"a request is {"type": "sense"} or {"type": "act", "action": …}"#;
                return Some(json!({ "error": why }));
            }
        };
        let character = match &self.role {
            Role::Goblin(name) => name.clone(),
            _ => hero.to_owned(),
        };
        match request {
            Request::Sense => Some(self.sense(&character)),
            Request::Act { action } => match self.act(&character, action) {
                Ok(Some(tick)) => Some(json!({ "tick": tick })),
                Ok(None) => None,
                Err(why) => Some(json!({ "error": why })),
            },
        }
    }

    fn sense(&self, character: &str) -> Value {
        let Some(sight) = self.arena.sight(character) else {
            return json!({ "error": format!("{character} stands nowhere") });
        };
        // A person sees the whole arena on the screen, so the hero's player does too. A goblin's
        // sees only what it saw, as a hub session does.
        let screen: Vec<Value> = match self.role {
            Role::Goblin(_) => vec![],
            _ => self
                .arena
                .actors()
                .map(|actor| {
                    let at = actor.position.map(|p| [p.x, p.y, p.z]);
                    json!({
                        "name": actor.name,
                        "team": actor.team,
                        "position": at,
                        "health": actor.health,
                        "down": actor.is_down,
                    })
                })
                .collect(),
        };
        let mut answer = json!({
            "tick": sight.tick,
            "character": character,
            "watches": self.role == Role::Watches,
            "sight": sight,
        });
        if !screen.is_empty() {
            answer["screen"] = Value::Array(screen);
        }
        answer
    }

    /// Sends an action, and gives its tick. `None` if it has to wait for the inputs before it.
    fn act(&mut self, character: &str, action: Value) -> Result<Option<u64>, String> {
        let input = match &self.role {
            Role::Goblin(_) => serde_json::from_value::<Action>(action)
                .map_err(|_| {
                    r#"a goblin's action is {"walk": [x, z]}, {"chase": <name>}, "stand" or {"say": <words>}"#
                        .to_owned()
                })?
                .input(character),
            Role::Watches => {
                return Err("another player drives the hero, so this one watches".into());
            }
            _ => serde_json::from_value::<Hero>(action)
                .map_err(|_| {
                    r#"the hero's action is {"walk": [x, z]}, {"press": <action>} or "restart""#
                        .to_owned()
                })?
                .input(),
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
        let (tick, at_tick) = schedule(
            clock.server_tick(now) + lead,
            self.last_tick,
            self.at_last_tick,
        );
        self.client
            .input(tick, bytes.clone())
            .map_err(|e| e.to_string())?;
        self.unacked.push_back(kepler_wire::Input { tick, bytes });
        (self.last_tick, self.at_last_tick) = (tick, at_tick);
        Ok(Some(tick))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cert_hash_has_64_hex_digits() {
        let hash = parse_hash(&"ab".repeat(32)).unwrap();
        assert_eq!(hash, [0xab; 32]);
        assert!(parse_hash("ab12").is_err());
        assert!(parse_hash(&"zz".repeat(32)).is_err());
    }

    #[test]
    fn a_player_waits_for_the_word_of_the_server_not_for_a_snapshot() {
        assert!(!Role::Joining.known(), "a snapshot came first, no word yet");
        assert!(!Role::Asked("goblin-1".into()).known());
        assert!(Role::Hero.known());
        assert!(Role::Watches.known());
        assert!(Role::Goblin("goblin-1".into()).known());
    }

    #[test]
    fn a_watch_that_comes_after_drive_is_old() {
        let heard = |words: &[&[u8]]| {
            words
                .iter()
                .try_fold(Role::Joining, |role, word| role.hears(word))
                .unwrap()
        };
        assert_eq!(heard(&[WATCH, DRIVE]), Role::Hero, "the hero left");
        assert_eq!(heard(&[DRIVE, WATCH]), Role::Hero, "the streams overtook");
        assert_eq!(heard(&[WATCH]), Role::Watches);
        let goblin = Role::Asked("goblin-1".into());
        assert_eq!(
            goblin.hears(b"play goblin-1"),
            Ok(Role::Goblin("goblin-1".into()))
        );
        let goblin = Role::Goblin("goblin-1".into());
        assert_eq!(goblin.hears(DRIVE), Ok(Role::Goblin("goblin-1".into())));
        assert!(Role::Asked("goblin-1".into()).hears(b"not taken").is_err());
    }

    #[test]
    fn no_tick_gets_more_actions_than_the_server_takes() {
        let (mut tick, mut at) = (0, 0);
        let mut ticks = vec![];
        for _ in 0..PER_TICK + 2 {
            (tick, at) = schedule(10, tick, at);
            ticks.push(tick);
        }
        assert_eq!(ticks.iter().filter(|t| **t == 10).count(), PER_TICK);
        assert_eq!(ticks[PER_TICK..], [11, 11]);
        assert_eq!(schedule(20, 11, 2), (20, 1), "a later tick starts again");
        assert_eq!(schedule(5, 11, 2), (11, 3), "never earlier than the last");
    }

    #[test]
    fn an_action_reaches_the_server_within_its_early_window() {
        // 60 ticks a second and 3 s each way, as `serve-game --lag 3000`: 180 ticks there. The
        // whole round trip on top of the tick now would reach the server 180 ticks early.
        let lead = lead(6_000_000, 16_667);
        assert_eq!(lead, 180 + 1 + MARGIN);
        assert!(lead - 180 <= kepler_server::Config::DEFAULT.early);
        assert_eq!(super::lead(0, 16_667), 1 + MARGIN);
    }

    #[test]
    fn an_action_waits_until_it_fits_the_datagram_on_its_way() {
        let input = |n: usize| kepler_wire::Input {
            tick: 10,
            bytes: vec![b'x'; n],
        };
        let mut unacked = VecDeque::new();
        assert_eq!(fits(&unacked, &[0; 450], 1200), Ok(true), "nothing waits");
        unacked.push_back(input(450));
        assert_eq!(fits(&unacked, &[0; 450], 1200), Ok(true));
        unacked.push_back(input(450));
        assert_eq!(
            fits(&unacked, &[0; 450], 1200),
            Ok(false),
            "a third goes a round trip later"
        );
        assert_eq!(fits(&unacked, &[0; 100], 1200), Ok(true));
    }

    #[test]
    fn an_action_too_long_is_an_error_also_behind_one_that_waits() {
        let mut unacked = VecDeque::new();
        let long = vec![b'x'; MAX_INPUT + 1];
        assert!(fits(&unacked, &long, 1200).is_err(), "nothing waits");
        unacked.push_back(kepler_wire::Input {
            tick: 10,
            bytes: vec![b'x'; 20],
        });
        // Encoding it with the one that waits would panic.
        let error = fits(&unacked, &long, 1200).unwrap_err();
        assert!(error.contains(&format!("{}", MAX_INPUT + 1)), "{error}");
        assert_eq!(fits(&unacked, &[b'x'; MAX_INPUT], 1200), Ok(true));
    }

    #[test]
    fn an_older_snapshot_in_the_same_batch_is_skipped() {
        assert!(newer(101, &[]));
        assert!(newer(102, &[(101, 0)]));
        assert!(!newer(101, &[(102, 0)]), "102 came first in the batch");
        assert!(!newer(102, &[(102, 0)]));
    }

    #[test]
    fn it_leaves_once_its_actions_ran() {
        assert!(settled(0, None, 0), "it sent nothing");
        assert!(!settled(1, Some(20), 10), "the server doesn't have one yet");
        assert!(!settled(0, Some(10), 10), "tick 10 hasn't run");
        assert!(!settled(0, None, 10));
        assert!(settled(0, Some(11), 10));
    }

    #[test]
    fn the_hero_walks_presses_and_restarts() {
        let hero = |text: &str| serde_json::from_str::<Hero>(text).unwrap().input();
        assert_eq!(hero(r#"{"walk": [1, 0]}"#), Input::Move([1.0, 0.0]));
        assert_eq!(hero(r#"{"press": "Fire"}"#), Input::Press("Fire".into()));
        assert_eq!(hero(r#""restart""#), Input::Restart);
        assert!(serde_json::from_str::<Hero>(r#"{"chase": "goblin-1"}"#).is_err());
    }
}
