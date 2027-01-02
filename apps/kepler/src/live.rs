//! `kepler play <project> --hub`: runs a project in real time, hosts the hub with the project as its
//! stage, and serves the web player to the people who play.
//!
//! The host owns the run. People and player sessions take seats of the project's roles and send the
//! actions of their role, as with `kepler serve-game <project>`. An action keeps its value until its
//! player sends another, as a key stays down. A session's holds for [`HOLD`] ticks at most, so that
//! a model that thinks long lets go.
//!
//! A page asks for a seat with `take person`, and the host answers `seat 0 pilot` or `watch`, see
//! `serve/project.rs`. It gets the state once and then each tick with its inputs and hash, see
//! [`kepler_replay::live`], and sends its actions as a list of the runtime's [`Actions`]. A seat that
//! somebody takes or gives back is an [`Input`] of its tick too, so the world, the pages and the
//! replay all have it. At the end the journal is a replay that plays without host, page or session.
//!
//! **Who gets in.** The page and its WebSocket are on one port, on 127.0.0.1 unless `--bind` says
//! otherwise. Beside the page it serves the files of the project that the page needs to play it, and
//! no others, see `web.rs`. A request must name this host, so that a web page under another name can't reach it
//! through the browser. A WebSocket must come from a page of this host: browsers send its `Origin`.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, ErrorKind, Read, Write},
    mem,
    net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
        mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};

use kepler_hub::{Found, Limits, Others, Server, Stage};
use kepler_project::Project;
use kepler_protocol::{
    GameId,
    hub::{Code, Refusal},
};
use kepler_replay::{
    Game, Recorder,
    live::{Start, Step},
};
use kepler_runtime::{Actions, Input, Seat, Seats, Taker};
use serde_json::{Value, json};
use tungstenite::{
    Message, WebSocket,
    handshake::derive_accept_key,
    protocol::{Role, WebSocketConfig},
};

use crate::{
    audit,
    games::Start as _,
    play::{DONE, EVERY, FAILED, Failure, may_replace, write},
    player,
    project::{self, Folder, Run},
    serve::project::{SEAT, TAKE, WATCH},
    web,
};

/// Every live run starts the same.
pub const SEED: u64 = 7;
/// Where `apps/player/web/run.mjs` serves the page too.
pub const PORT: u16 = 8114;
/// The path of the WebSocket.
const PATH: &str = "/live";
/// How many ticks the actions of a session hold: two seconds.
const HOLD: u64 = 120;
/// A tick, in nanoseconds times 60. It is no whole number of nanoseconds.
const SECOND: u64 = 1_000_000_000;
/// Behind by more than this, the host doesn't catch up. The machine slept, or somebody stopped it.
const BREAK: Duration = Duration::from_millis(500);
/// Ticks that wait for a page. A page that is further behind is dropped: it can load again.
const QUEUE: usize = 600;
/// Connections to the page at once. More wait.
const CONNECTIONS: usize = 64;
/// The most bytes of a request's head, and of a message from a page.
const HEAD: usize = 16 << 10;
const MESSAGE: usize = 64 << 10;
/// Inputs in one message from a page. A person presses a few keys in a tick.
const INPUTS: usize = 32;
/// How long a page waits for its next step, at most, before it reads again.
const POLL: Duration = Duration::from_millis(5);
/// How long a page has to close its connection once the run ended. A page without a graphics card
/// can take seconds for a frame.
const CLOSE: Duration = Duration::from_secs(10);
/// How long the host waits for pages to hear that the run ended.
const GOODBYE: Duration = Duration::from_secs(12);

pub struct Options {
    pub project: PathBuf,
    pub bind: IpAddr,
    pub port: u16,
    /// The built page: `node apps/player/web/run.mjs build` writes it.
    pub page: Option<PathBuf>,
    pub ticks: Option<u64>,
    pub out: PathBuf,
    pub others: Option<Others>,
    pub shared_address: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            project: PathBuf::new(),
            bind: Ipv4Addr::LOCALHOST.into(),
            port: PORT,
            page: None,
            ticks: None,
            out: PathBuf::from("live.replay"),
            others: None,
            shared_address: false,
        }
    }
}

fn failed(why: impl ToString) -> Failure {
    Failure(FAILED, why.to_string())
}

fn refusal(code: Code, message: &str) -> Refusal {
    Refusal {
        code,
        message: message.into(),
    }
}

type Values = BTreeMap<String, f64>;

/// What a player sends, tick after tick.
#[derive(Default)]
struct Held {
    values: Values,
    /// Came before a tick ran with [`values`](Self::values). They wait for the tick after it, or a
    /// press and its release that the network brings together would do nothing.
    next: Option<Values>,
    /// Whether no tick ran with `values` yet.
    is_new: bool,
    /// From this tick on, the player sends nothing any more.
    until: Option<u64>,
}

impl Held {
    /// Holds these from `tick` on, or from the one after it. Returns which.
    fn set(&mut self, values: Values, tick: u64) -> u64 {
        if self.is_new {
            self.next = Some(values);
            return tick + 1;
        }
        self.values = values;
        self.is_new = true;
        tick
    }

    /// The values that the newest input gave.
    fn newest(&self) -> &Values {
        self.next.as_ref().unwrap_or(&self.values)
    }
}

/// The run, who plays and who hears of it.
struct Live {
    project: Project,
    /// `None` once the run ended.
    recorder: Option<Recorder<Run>>,
    seats: Seats,
    /// By player: the role to give them in the world, and from which tick on.
    given: BTreeMap<u32, (u64, Option<String>)>,
    /// The player of each role that a session drove. The hub says which session drives it now.
    agents: BTreeMap<String, u32>,
    /// By player.
    held: BTreeMap<u32, Held>,
    pages: Vec<SyncSender<Message>>,
    /// They get the state after the next tick, before its inputs.
    joining: Vec<SyncSender<Message>>,
}

type Shared = Arc<Mutex<Live>>;

fn lock(live: &Mutex<Live>) -> MutexGuard<'_, Live> {
    // A page thread that panicked left the run as it was: each change is one call.
    live.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Live {
    fn new(folder: &Folder) -> Result<Self, Failure> {
        let (game, header) = (folder.start(SEED)?, folder.header(SEED)?);
        let project = folder.project().clone();
        Ok(Self {
            recorder: Some(Recorder::new(game, header, EVERY)),
            seats: Seats::new(&project),
            project,
            given: BTreeMap::new(),
            agents: BTreeMap::new(),
            held: BTreeMap::new(),
            pages: vec![],
            joining: vec![],
        })
    }

    /// The next tick, and the run.
    fn run(&self) -> Result<(u64, &Run), Refusal> {
        let ended = || refusal(Code::NotFound, "the run ended");
        let recorder = self.recorder.as_ref().ok_or_else(ended)?;
        Ok((recorder.tick(), recorder.game()))
    }

    /// The player of a role that a session drives.
    fn agent(&self, game: &GameId, role: &str) -> Result<u32, Refusal> {
        let player = self
            .agents
            .get(role)
            .filter(|_| game.0 == self.project.name);
        player.copied().ok_or_else(unknown)
    }

    /// The first role that takes a person, `""` in a project without roles. `None` for one who
    /// watches.
    fn take_seat(&mut self) -> Option<(u32, String)> {
        let (player, _) = self.seats.join(Taker::Person);
        let Some(role) = self.seats.plays(player).map(str::to_owned) else {
            self.seats.leave(player);
            return None;
        };
        self.give(player, &role);
        Some((player, role))
    }

    /// The player has this role in the world from the next tick on.
    fn give(&mut self, player: u32, role: &str) {
        let role = Some(role.to_owned()).filter(|role| !role.is_empty());
        self.given.insert(player, (0, role));
    }

    /// Nobody is at the keys any more: the next tick lets go of them, in the journal too. The role
    /// stays for that tick, so that its entity gets the release, unless the next player of this
    /// number has one by then.
    fn leave(&mut self, player: u32) {
        self.seats.leave(player);
        if let Ok((tick, _)) = self.run() {
            self.given.insert(player, (tick + 1, None));
            if let Some(held) = self.held.get_mut(&player) {
                *held = Held::default();
                held.set(Values::new(), tick);
            }
        }
    }

    /// Holds the actions from the next tick on, or refuses one that the player's role can't send.
    fn send(&mut self, player: u32, input: Actions) -> Result<u64, Refusal> {
        let (tick, _) = self.run()?;
        if !self.seats.allows(player, &input) {
            return Err(refusal(Code::BadRequest, "the role can't send that action"));
        }
        let held = self.held.entry(player).or_default();
        held.until = None;
        Ok(held.set(input.values, tick))
    }

    /// The seats to give for `tick`, then what each player sends for it. The runtime forgets the
    /// actions after each tick, so all that is held goes into the journal again. An empty one lets
    /// go, once.
    fn inputs(&mut self, tick: u64) -> Vec<Input> {
        let mut inputs = vec![];
        self.given.retain(|seat, (from, role)| {
            let waits = *from > tick;
            if !waits {
                let role = role.take();
                inputs.push(Input::Seat(Seat { seat: *seat, role }));
            }
            waits
        });
        for (player, held) in &mut self.held {
            if held.until.is_some_and(|until| until <= tick) {
                *held = Held::default();
            }
            inputs.push(Input::Actions(Actions {
                player: *player,
                values: held.values.clone(),
            }));
            held.is_new = held.next.is_some();
            if let Some(next) = held.next.take() {
                held.values = next;
            }
        }
        // An action that nobody sends is 0.
        let sends = |held: &Held| held.values.values().any(|value| *value != 0.0);
        self.held.retain(|_, held| held.is_new || sends(held));
        inputs
    }

    /// Runs the last tick, tells the pages and ends the run, all in one step.
    fn last_tick(&mut self) -> Result<Recorder<Run>, String> {
        self.tick()?;
        self.end()
    }

    /// Ends the run. Their threads close the connections, so the pages know that it ended.
    fn end(&mut self) -> Result<Recorder<Run>, String> {
        self.pages.clear();
        self.joining.clear();
        self.recorder
            .take()
            .ok_or_else(|| "the run ended twice".into())
    }

    /// Runs a tick, and tells the pages.
    fn tick(&mut self) -> Result<u64, String> {
        let tick = self.run().map_err(|ended| ended.message)?.0;
        let inputs = self.inputs(tick);
        let recorder = self.recorder.as_mut().ok_or("the run ended")?;
        for input in &inputs {
            recorder.input(input.clone()).map_err(|e| e.to_string())?;
        }
        recorder.advance(1).map_err(|e| e.to_string())?;
        if let Some(first) = recorder.game().failures().first() {
            return Err(first.clone());
        }
        let world = recorder.game().world();
        let hash = world.hash().map_err(|e| e.to_string())?;
        let step = Step { tick, inputs, hash };
        let text = serde_json::to_string(&step).expect("inputs are JSON");
        let message = Message::text(text);
        // A page that can't keep up goes. Its thread sees that and closes the connection.
        self.pages
            .retain(|page| match page.try_send(message.clone()) {
                Ok(()) => true,
                Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
            });
        if !self.joining.is_empty() {
            let start = Start {
                start: tick + 1,
                hash,
            };
            let start = Message::text(serde_json::to_string(&start).expect("numbers are JSON"));
            let bytes = Message::binary(world.save().map_err(|e| e.to_string())?);
            for page in mem::take(&mut self.joining) {
                if page.try_send(start.clone()).is_ok() && page.try_send(bytes.clone()).is_ok() {
                    self.pages.push(page);
                }
            }
        }
        Ok(hash)
    }
}

fn unknown() -> Refusal {
    refusal(Code::NotFound, "no such game or role")
}

/// A session drives a role of the project: that is the `character` of the hub's requests.
impl Stage for Live {
    fn drive(&mut self, game: &GameId, role: &str) -> Result<u64, Refusal> {
        self.run()?;
        let is_role = self.project.roles.iter().any(|known| known.name == role);
        if game.0 != self.project.name || !is_role {
            return Err(unknown());
        }
        // Another session may have driven it before. It had the same seat.
        if !self.agents.contains_key(role) {
            let none = || refusal(Code::NotAllowed, "that role has no free seat for an agent");
            let player = self.seats.join_as(Taker::Agent, role).ok_or_else(none)?;
            self.agents.insert(role.into(), player);
            self.give(player, role);
        }
        Ok(HOLD)
    }

    fn sense(&mut self, game: &GameId, role: &str) -> Result<(u64, Value), Refusal> {
        let player = self.agent(game, role)?;
        let (tick, run) = self.run()?;
        let mut sight = project::sight(&self.project, (player, role), run.world());
        let held = self.held.get(&player);
        let held = held.filter(|held| held.until.is_some_and(|until| until > tick));
        sight["held"] = json!(held.map(Held::newest));
        sight["until"] = json!(held.and_then(|held| held.until));
        Ok((tick, sight))
    }

    fn act(&mut self, game: &GameId, role: &str, action: &Value) -> Result<u64, Refusal> {
        let player = self.agent(game, role)?;
        let values = serde_json::from_value(action.clone()).map_err(|_| {
            let says = r#"an action is {<action>: <number>}, such as {"Push": 1}"#;
            refusal(Code::BadRequest, says)
        })?;
        let tick = self.send(player, Actions { player, values })?;
        if let Some(held) = self.held.get_mut(&player) {
            held.until = Some(tick + HOLD);
        }
        Ok(tick)
    }
}

/// Runs until `--ticks`, or until somebody stops it. Then writes the replay and ends the process,
/// with the hub.
pub fn run(options: Options) -> Result<u8, Failure> {
    let Opened {
        server,
        live,
        door,
        stop,
    } = open(&options)?;
    let out = options.out.clone();
    let ticks = options.ticks;
    thread::Builder::new()
        .name("run".into())
        .spawn(move || {
            let code =
                play(&live, ticks, &stop, &out, &door).unwrap_or_else(|Failure(code, why)| {
                    eprintln!("{why}");
                    code
                });
            // The hub ends with the process. A session's lease ends with it too.
            std::process::exit(code.into());
        })
        .map_err(failed)?;
    server.run().map_err(failed)?;
    Ok(DONE)
}

/// A host that serves the page and listens for the hub, but runs no tick yet.
struct Opened {
    server: Box<Server>,
    live: Shared,
    door: Arc<Door>,
    stop: Arc<AtomicBool>,
}

fn open(options: &Options) -> Result<Opened, Failure> {
    may_replace(&options.out)?;
    let project = &options.project;
    let folder = Folder::read(project)?;
    let page = match &options.page {
        Some(page) => page.clone(),
        None => std::env::var_os("CARGO_TARGET_DIR")
            .map_or_else(|| PathBuf::from("target"), PathBuf::from)
            .join("player-web"),
    };
    let files = Files::read(&page)?.with_project(&web::files(project, &folder)?);
    let live = Arc::new(Mutex::new(Live::new(&folder)?));

    let limits = Limits {
        by_address: !options.shared_address,
        ..Limits::default()
    };
    let playtests = player::playtests(project).map_err(failed)?;
    let found = Server::start(project, limits, playtests).map_err(failed)?;
    let Found::Here(mut server) = found else {
        let why = "a hub of this project runs already. Stop it, so that this one can host the run";
        return Err(failed(why));
    };
    let outside = match &options.others {
        Some(others) => Some(server.let_others_in(others).map_err(failed)?),
        None => None,
    };
    server.answer_looks(audit::answer);
    server.play_on(Box::new(Arc::clone(&live)));

    let listener = TcpListener::bind((options.bind, options.port)).map_err(|e| {
        failed(format!(
            "can't listen on {}:{}: {e}",
            options.bind, options.port
        ))
    })?;
    let address = listener.local_addr().map_err(failed)?;
    let door = Arc::new(Door {
        address,
        is_open: !options.bind.is_loopback(),
        files,
        live: Arc::clone(&live),
        open: AtomicUsize::new(0),
    });

    let shown = if address.ip().is_unspecified() {
        SocketAddr::new(Ipv4Addr::LOCALHOST.into(), address.port())
    } else {
        address
    };
    println!(
        "{} runs live on http://{shown}/?live",
        folder.project().name
    );
    println!("the hub listens on {}", server.address());
    if let Some((address, fingerprint)) = outside {
        println!("other machines reach the hub on {address}, with the fingerprint {fingerprint}");
    }
    let stop = Arc::new(AtomicBool::new(false));
    stop_on_signal(&stop).map_err(failed)?;
    let accepting = Arc::clone(&door);
    thread::Builder::new()
        .name("pages".into())
        .spawn(move || accept(&listener, &accepting))
        .map_err(failed)?;
    Ok(Opened {
        server,
        live,
        door,
        stop,
    })
}

/// Ticks in real time, 60 a second.
fn play(
    live: &Shared,
    ticks: Option<u64>,
    stop: &AtomicBool,
    out: &Path,
    door: &Door,
) -> Result<u8, Failure> {
    let mut start = Instant::now();
    let mut done: u64 = 0;
    let recorder = loop {
        // Only `--ticks 0` ends here.
        if ticks == Some(done) {
            break lock(live).end();
        }
        let due = start + Duration::from_nanos(done * SECOND / 60);
        let now = Instant::now();
        if due > now {
            thread::sleep(due - now);
        } else if now - due > BREAK {
            start = now - Duration::from_nanos(done * SECOND / 60);
        }
        let mut live = lock(live);
        // Asked with the lock held: no input comes between the last tick and the end, where no
        // step would carry it to the pages.
        if stop.load(SeqCst) || ticks == Some(done + 1) {
            break live.last_tick();
        }
        live.tick().map_err(failed)?;
        done += 1;
    }
    .map_err(failed)?;
    let (replay, run) = recorder.finish().map_err(failed)?;
    write(out, &replay)?;
    let hash = run.world().hash().map_err(failed)?;
    let players: BTreeSet<u32> = (replay.inputs.iter())
        .filter_map(|timed| match &timed.input {
            Input::Actions(actions) => Some(actions.player),
            Input::Seat(_) => None,
        })
        .collect();
    println!(
        "recorded {} ticks in {}, with {} inputs of {} players. The state hash at the end is \
         {hash:016x}",
        replay.ticks(),
        out.display(),
        replay.inputs.len(),
        players.len(),
    );
    let end = Instant::now() + GOODBYE;
    while door.open.load(SeqCst) > 0 && Instant::now() < end {
        thread::sleep(Duration::from_millis(10));
    }
    Ok(DONE)
}

/// Ctrl+C too, also on Windows, so that the run still writes its replay.
fn stop_on_signal(stop: &Arc<AtomicBool>) -> io::Result<()> {
    for signal in signal_hook::consts::TERM_SIGNALS {
        signal_hook::flag::register(*signal, Arc::clone(stop))?;
    }
    Ok(())
}

/// The files of the built page, by name, and those of the project.
struct Files {
    folder: PathBuf,
    /// Read again for each request, so a new build of the page needs no new host.
    names: Vec<String>,
    /// The project's list and files, by their paths on the host. In memory, as the host read them:
    /// the page plays what the host plays, also when somebody edits the project meanwhile.
    project: BTreeMap<String, Vec<u8>>,
}

impl Files {
    fn read(folder: &Path) -> Result<Self, Failure> {
        let entries = fs::read_dir(folder).map_err(|e| {
            failed(format!(
                "{}: {e}. Build the page first: node apps/player/web/run.mjs build, or name its \
                 folder with --page",
                folder.display()
            ))
        })?;
        let mut names = vec![];
        for entry in entries {
            let entry = entry.map_err(failed)?;
            if entry.file_type().map_err(failed)?.is_file()
                && let Some(name) = entry.file_name().to_str()
                && content_type(name).is_some()
            {
                names.push(name.to_owned());
            }
        }
        if !names.iter().any(|name| name == "index.html") {
            return Err(failed(format!("{}: no index.html", folder.display())));
        }
        Ok(Self {
            folder: folder.into(),
            names,
            project: BTreeMap::new(),
        })
    }

    /// With the files that the page plays.
    fn with_project(mut self, files: &BTreeMap<String, Vec<u8>>) -> Self {
        self.project = files
            .iter()
            .map(|(name, bytes)| (format!("{}/{name}", web::FILES), bytes.clone()))
            .collect();
        self.project
            .insert(web::LIST.into(), web::list(files).into_bytes());
        self
    }

    /// The file `name` of a request, with its type. Only a known name has one, so no name leads
    /// out of the two folders.
    fn get(&self, name: &str) -> Option<(Vec<u8>, &'static str)> {
        if let Some(name) = decoded(name)
            && let Some(bytes) = self.project.get(&name)
        {
            // Never a type that a browser runs: these are for the page to read.
            let kind = if name == web::LIST {
                "application/json"
            } else {
                BYTES
            };
            return Some((bytes.clone(), kind));
        }
        let name = self.names.iter().find(|known| *known == name)?;
        let bytes = fs::read(self.folder.join(name)).ok()?;
        Some((bytes, content_type(name).unwrap_or(BYTES)))
    }
}

/// The type of a file that is only bytes.
const BYTES: &str = "application/octet-stream";

/// A path of a request with its `%` escapes read.
fn decoded(path: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let [first, after @ ..] = rest {
        rest = after;
        if *first != b'%' {
            bytes.push(*first);
            continue;
        }
        let (digits, after) = after.split_at_checked(2)?;
        let digit = |at: usize| char::from(digits[at]).to_digit(16);
        bytes.push(u8::try_from(digit(0)? * 16 + digit(1)?).ok()?);
        rest = after;
    }
    String::from_utf8(bytes).ok()
}

fn content_type(name: &str) -> Option<&'static str> {
    let (_, extension) = name.rsplit_once('.')?;
    Some(match extension {
        "html" => "text/html",
        "js" => "text/javascript",
        "json" => "application/json",
        "wasm" => "application/wasm",
        _ => return None,
    })
}

struct Door {
    address: SocketAddr,
    /// Bound to another interface than loopback, so any name of this host is right.
    is_open: bool,
    files: Files,
    live: Shared,
    /// Connections now.
    open: AtomicUsize,
}

fn accept(listener: &TcpListener, door: &Arc<Door>) {
    loop {
        let Ok((stream, _)) = listener.accept() else {
            // Usually too many open files. Some close soon.
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        if door.open.fetch_add(1, SeqCst) >= CONNECTIONS {
            door.open.fetch_sub(1, SeqCst);
            continue;
        }
        let mine = Arc::clone(door);
        let visit = move || {
            // An error means that the browser went away, or broke a rule. Either way it is over.
            let _ = visit(stream, &mine);
            mine.open.fetch_sub(1, SeqCst);
        };
        if thread::Builder::new().spawn(visit).is_err() {
            door.open.fetch_sub(1, SeqCst);
        }
    }
}

/// The head of an HTTP request.
#[derive(Debug, Default, PartialEq)]
struct Head {
    method: String,
    path: String,
    /// With lower-case names.
    headers: BTreeMap<String, String>,
}

impl Head {
    /// Reads up to the empty line. Returns what came after it too.
    fn read(stream: &mut impl Read) -> io::Result<(Self, Vec<u8>)> {
        let mut bytes = Vec::new();
        let mut chunk = [0; 2048];
        let end = loop {
            let read = stream.read(&mut chunk)?;
            if read == 0 {
                return Err(ErrorKind::UnexpectedEof.into());
            }
            let from = bytes.len().saturating_sub(3);
            bytes.extend_from_slice(&chunk[..read]);
            if let Some(at) = bytes[from..].windows(4).position(|w| w == b"\r\n\r\n") {
                break from + at + 4;
            }
            if bytes.len() > HEAD {
                return Err(ErrorKind::InvalidData.into());
            }
        };
        let rest = bytes.split_off(end);
        let text = std::str::from_utf8(&bytes).map_err(|_| ErrorKind::InvalidData)?;
        Self::parse(text)
            .map(|head| (head, rest))
            .ok_or_else(|| ErrorKind::InvalidData.into())
    }

    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.split("\r\n");
        let mut first = lines.next()?.split(' ');
        let (method, path) = (first.next()?, first.next()?);
        let mut headers = BTreeMap::new();
        for line in lines.filter(|line| !line.is_empty()) {
            let (name, value) = line.split_once(':')?;
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
        Some(Self {
            method: method.into(),
            path: path.into(),
            headers,
        })
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }

    /// Without the query.
    fn file(&self) -> &str {
        self.path.split('?').next().unwrap_or_default()
    }

    fn is_websocket(&self) -> bool {
        let has = |name, word: &str| {
            self.header(name).is_some_and(|value| {
                value
                    .split(',')
                    .any(|part| part.trim().eq_ignore_ascii_case(word))
            })
        };
        has("upgrade", "websocket") && has("connection", "upgrade")
    }
}

impl Door {
    /// Whether the request names this host. A page under another name that leads here, through
    /// its DNS, must not get in with the browser of somebody here.
    fn is_for_me(&self, head: &Head) -> bool {
        let Some(host) = head.header("host") else {
            return false;
        };
        if self.is_open {
            return true;
        }
        let port = self.address.port();
        ["localhost", "127.0.0.1", "[::1]"]
            .iter()
            .any(|name| host == format!("{name}:{port}"))
    }

    /// Whether a WebSocket comes from a page of this host. Only browsers send an `Origin`, and they
    /// always do.
    fn is_from_me(head: &Head) -> bool {
        match (head.header("origin"), head.header("host")) {
            (Some(origin), Some(host)) => origin == format!("http://{host}"),
            _ => false,
        }
    }
}

fn visit(mut stream: TcpStream, door: &Door) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    let (head, rest) = Head::read(&mut stream)?;
    let answer = |stream: &mut TcpStream, status: &str| {
        let text = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        stream.write_all(text.as_bytes())
    };
    if !door.is_for_me(&head) {
        return answer(&mut stream, "421 Misdirected Request");
    }
    if head.file() == PATH {
        let key = head.header("sec-websocket-key");
        let (true, true, Some(key)) = (head.is_websocket(), Door::is_from_me(&head), key) else {
            return answer(&mut stream, "403 Forbidden");
        };
        let accept = derive_accept_key(key.as_bytes());
        let text = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Accept: {accept}\r\n\r\n"
        );
        stream.write_all(text.as_bytes())?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(MESSAGE))
            .max_frame_size(Some(MESSAGE));
        let socket = WebSocket::from_partially_read(stream, rest, Role::Server, Some(config));
        return follow(socket, &door.live);
    }
    if head.method != "GET" {
        return answer(&mut stream, "405 Method Not Allowed");
    }
    let name = head.file().trim_start_matches('/');
    let name = if name.is_empty() { "index.html" } else { name };
    let Some((bytes, kind)) = door.files.get(name) else {
        return answer(&mut stream, "404 Not Found");
    };
    // Or the browser keeps the old build.
    let text = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        bytes.len()
    );
    stream.write_all(text.as_bytes())?;
    stream.write_all(&bytes)
}

/// Sends a page the run, and takes its inputs, until one of them goes.
fn follow(mut socket: WebSocket<TcpStream>, live: &Shared) -> io::Result<()> {
    let (sender, steps) = sync_channel(QUEUE);
    lock(live).joining.push(sender);
    socket.get_mut().set_read_timeout(Some(POLL))?;
    let mut seat = None;
    let result = talk(&mut socket, &steps, live, &mut seat);
    if let Some((player, _)) = seat {
        lock(live).leave(player);
    }
    let _ = socket.close(None);
    // Until the browser answers the close, or the time is up.
    let end = Instant::now() + CLOSE;
    while socket.can_read() && Instant::now() < end {
        match socket.read() {
            Err(tungstenite::Error::Io(e)) if is_quiet(&e) => {}
            Err(_) => break,
            Ok(_) => {}
        }
    }
    // Bytes that nobody read would make the system reset the connection, and the browser could
    // lose the last steps. So the browser ends it.
    let stream = socket.get_mut();
    let _ = stream.shutdown(Shutdown::Write);
    let mut rest = [0; 1024];
    while Instant::now() < end {
        match stream.read(&mut rest) {
            Ok(0) => break,
            Err(e) if !is_quiet(&e) => break,
            _ => {}
        }
    }
    result
}

/// Nothing came within [`POLL`].
fn is_quiet(e: &io::Error) -> bool {
    matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
}

fn talk(
    socket: &mut WebSocket<TcpStream>,
    steps: &Receiver<Message>,
    live: &Shared,
    seat: &mut Option<(u32, String)>,
) -> io::Result<()> {
    let broken = |e: tungstenite::Error| io::Error::other(e.to_string());
    let mut quiet_since = Instant::now();
    loop {
        loop {
            match steps.try_recv() {
                Ok(message) => socket.write(message).map_err(broken)?,
                Err(TryRecvError::Empty) => break,
                // Too slow, or the run ended.
                Err(TryRecvError::Disconnected) => {
                    socket.flush().map_err(broken)?;
                    return Ok(());
                }
            }
        }
        socket.flush().map_err(broken)?;
        match socket.read() {
            Ok(Message::Text(text)) => {
                quiet_since = Instant::now();
                if let Some(taker) = text.strip_prefix(TAKE) {
                    // A session takes its role through the hub.
                    if taker != "person" {
                        return Err(ErrorKind::InvalidData.into());
                    }
                    if seat.is_none() {
                        *seat = lock(live).take_seat();
                    }
                    let answer = seat.as_ref().map_or_else(
                        || WATCH.to_owned(),
                        |(player, role)| format!("{SEAT}{player} {role}"),
                    );
                    socket.write(Message::text(answer)).map_err(broken)?;
                    continue;
                }
                let inputs: Vec<Actions> = serde_json::from_str(&text)
                    .map_err(|e| io::Error::new(ErrorKind::InvalidData, e))?;
                if inputs.len() > INPUTS {
                    return Err(ErrorKind::InvalidData.into());
                }
                let Some((player, _)) = seat else {
                    continue;
                };
                let mut live = lock(live);
                for input in inputs {
                    // The page sees in the steps what the host didn't take.
                    let _ = live.send(*player, input);
                }
            }
            Ok(Message::Close(_)) => return Ok(()),
            Ok(_) => quiet_since = Instant::now(),
            Err(tungstenite::Error::Io(e)) if is_quiet(&e) => {
                // A page that is open sends nothing while nobody presses a key. Browsers answer
                // pings by themselves.
                if quiet_since.elapsed() > Duration::from_secs(20) {
                    socket
                        .send(Message::Ping(Vec::new().into()))
                        .map_err(broken)?;
                    quiet_since = Instant::now();
                }
            }
            Err(e) => return Err(broken(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(text: &str) -> Head {
        Head::parse(text).unwrap()
    }

    const STILL: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/projects/still");

    /// Writes the neutral project into `folder`, with a role that only sessions take.
    fn write_still(folder: &Path) {
        for file in ["project.toml", "entities/field.yaml", "input/actions.yaml"] {
            let to = folder.join(file);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            let mut text = fs::read_to_string(Path::new(STILL).join(file)).unwrap();
            if file == "project.toml" {
                text += include_str!("../tests/live/helper.toml");
            }
            fs::write(to, text).unwrap();
        }
    }

    fn still() -> Folder {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let folder = Temp::new(&format!("still-{}", NEXT.fetch_add(1, SeqCst)));
        write_still(&folder.0);
        Folder::read(&folder.0).unwrap()
    }

    fn game() -> GameId {
        GameId("still-field".into())
    }

    fn push(player: u32, value: f64) -> Actions {
        let values = BTreeMap::from([("Push".to_owned(), value)]);
        Actions { player, values }
    }

    fn nothing(player: u32) -> Actions {
        Actions {
            player,
            ..Actions::default()
        }
    }

    fn seated(seat: u32, role: Option<&str>) -> Input {
        let role = role.map(str::to_owned);
        Input::Seat(Seat { seat, role })
    }

    /// The actions among these inputs.
    fn actions(inputs: Vec<Input>) -> Vec<Actions> {
        let actions = inputs.into_iter().filter_map(|input| match input {
            Input::Actions(actions) => Some(actions),
            Input::Seat(_) => None,
        });
        actions.collect()
    }

    /// The actions that the next tick runs with.
    fn tick(live: &mut Live) -> Vec<Actions> {
        actions(tick_inputs(live))
    }

    /// What the next tick runs with.
    fn tick_inputs(live: &mut Live) -> Vec<Input> {
        let (sender, heard) = sync_channel(QUEUE);
        live.pages.push(sender);
        live.tick().unwrap();
        live.pages.pop();
        let mut seen = vec![];
        steps(&heard, &mut seen);
        seen.remove(0).inputs
    }

    fn door(bind: IpAddr) -> Door {
        Door {
            address: SocketAddr::new(bind, 8114),
            is_open: !bind.is_loopback(),
            files: Files {
                folder: PathBuf::new(),
                names: vec![],
                project: BTreeMap::new(),
            },
            live: Arc::new(Mutex::new(Live::new(&still()).unwrap())),
            open: AtomicUsize::new(0),
        }
    }

    /// A folder that goes away with the test.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("kepler-live-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn ask(address: SocketAddr, head: &str) -> String {
        let mut stream = TcpStream::connect(address).unwrap();
        stream.write_all(head.as_bytes()).unwrap();
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer);
        answer
    }

    /// Runs ticks until a page joined, so that the next one sends it the state.
    fn tick_until_joined(live: &Shared) {
        loop {
            let mut live = lock(live);
            if !live.joining.is_empty() {
                live.tick().unwrap();
                return;
            }
            drop(live);
            thread::yield_now();
        }
    }

    /// Runs a tick once inputs came for it.
    fn tick_with_inputs(live: &Shared) {
        loop {
            let mut live = lock(live);
            if !live.held.is_empty() {
                live.tick().unwrap();
                return;
            }
            drop(live);
            thread::yield_now();
        }
    }

    /// A door on a free port, that serves a page from `folder`.
    fn serve(folder: &Temp) -> Arc<Door> {
        fs::write(folder.0.join("index.html"), "<p>page</p>").unwrap();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let door = Arc::new(Door {
            address: listener.local_addr().unwrap(),
            is_open: false,
            files: Files::read(&folder.0)
                .unwrap()
                .with_project(&BTreeMap::from([("ui/a b.html".into(), b"<p>".to_vec())])),
            live: Arc::new(Mutex::new(Live::new(&still()).unwrap())),
            open: AtomicUsize::new(0),
        });
        let accepting = Arc::clone(&door);
        thread::spawn(move || accept(&listener, &accepting));
        door
    }

    /// A page that follows the run, once it got the state.
    fn join(door: &Door) -> (WebSocket<TcpStream>, Start) {
        let port = door.address.port();
        let mut request = tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://127.0.0.1:{port}/live"
        ))
        .unwrap();
        let origin = format!("http://127.0.0.1:{port}");
        request
            .headers_mut()
            .insert("Origin", origin.parse().unwrap());
        let (mut socket, _) =
            tungstenite::client(request, TcpStream::connect(door.address).unwrap()).unwrap();
        tick_until_joined(&door.live);
        let Message::Text(start) = socket.read().unwrap() else {
            panic!("no start");
        };
        let start: Start = serde_json::from_str(&start).unwrap();
        assert!(matches!(socket.read().unwrap(), Message::Binary(_)));
        (socket, start)
    }

    /// What the host answers to a page that asks for a seat. Steps may come first.
    fn seat(socket: &mut WebSocket<TcpStream>) -> String {
        socket.send(Message::text("take person")).unwrap();
        loop {
            if let Message::Text(text) = socket.read().unwrap()
                && !text.starts_with('{')
            {
                return text.to_string();
            }
        }
    }

    #[test]
    fn a_page_that_goes_lets_go_of_its_actions_and_its_seat() {
        let folder = Temp::new("gone");
        let door = serve(&folder);
        let (mut socket, _) = join(&door);
        assert_eq!(seat(&mut socket), "seat 0 pilot");
        // Asking again takes no other.
        assert_eq!(seat(&mut socket), "seat 0 pilot");
        let (mut other, _) = join(&door);
        assert_eq!(seat(&mut other), "seat 1 watcher");
        let pushes = serde_json::to_string(&[push(0, 1.0)]).unwrap();
        socket.send(Message::text(pushes)).unwrap();
        tick_with_inputs(&door.live);
        // With the key down.
        socket.close(None).unwrap();
        while socket.read().is_ok() {}
        drop(socket);
        while door.open.load(SeqCst) > 1 {
            thread::yield_now();
        }
        let mut live = lock(&door.live);
        assert_eq!(tick_inputs(&mut live), [nothing(0).into()]);
        assert_eq!(tick_inputs(&mut live), [seated(0, None)]);
        assert_eq!(tick_inputs(&mut live), []);
        assert_eq!(live.take_seat(), Some((0, "pilot".into())));
        let (replay, run) = live.end().unwrap().finish().unwrap();
        drop(live);
        let journal = replay.inputs.iter().map(|timed| &timed.input);
        let want = [
            seated(0, Some("pilot")),
            seated(1, Some("watcher")),
            push(0, 1.0).into(),
            nothing(0).into(),
            seated(0, None),
        ];
        assert_eq!(journal.collect::<Vec<_>>(), want.each_ref());
        let fresh = || still().start(SEED).unwrap();
        let played = kepler_replay::play(&replay, fresh(), fresh).unwrap();
        assert_eq!(played.world().hash().unwrap(), run.world().hash().unwrap());
    }

    #[test]
    fn the_door_serves_the_page_and_a_page_follows_the_run() {
        let folder = Temp::new("door");
        fs::write(folder.0.join("notes.txt"), "not served").unwrap();
        let door = serve(&folder);
        let address = door.address;

        let host = format!("Host: 127.0.0.1:{}\r\n", address.port());
        let page = ask(address, &format!("GET /?live HTTP/1.1\r\n{host}\r\n"));
        assert!(
            page.starts_with("HTTP/1.1 200 OK") && page.ends_with("<p>page</p>"),
            "{page}"
        );
        assert!(page.contains("Content-Type: text/html"));
        let get = |head: String| {
            ask(address, &head)
                .lines()
                .next()
                .unwrap_or_default()
                .to_owned()
        };
        assert!(get(format!("GET /notes.txt HTTP/1.1\r\n{host}\r\n")).contains("404"));
        // The project's files, and nothing beside them.
        let list = ask(
            address,
            &format!("GET /project.json HTTP/1.1\r\n{host}\r\n"),
        );
        assert!(list.ends_with(r#"["ui/a b.html"]"#), "{list}");
        let file = ask(
            address,
            &format!("GET /project/ui/a%20b.html HTTP/1.1\r\n{host}\r\n"),
        );
        assert!(file.contains("200 OK") && file.ends_with("<p>"), "{file}");
        assert!(
            file.contains("Content-Type: application/octet-stream"),
            "{file}"
        );
        for bad in [
            "project/ui",
            "project/../notes.txt",
            "project/%2e%2e/notes.txt",
            "project/ui/a%2",
            "project//ui/a%20b.html",
        ] {
            assert!(
                get(format!("GET /{bad} HTTP/1.1\r\n{host}\r\n")).contains("404"),
                "{bad}"
            );
        }
        assert!(get(format!("POST / HTTP/1.1\r\n{host}\r\n")).contains("405"));
        assert!(get("GET / HTTP/1.1\r\nHost: evil.example\r\n\r\n".into()).contains("421"));
        assert!(get(format!("GET /live HTTP/1.1\r\n{host}\r\n")).contains("403"));

        let (mut socket, start) = join(&door);

        // A page without a seat only watches. With one, its actions go into the journal at the
        // host's tick, and come back in its step.
        let pushes = serde_json::to_string(&[push(0, 1.0)]).unwrap();
        socket.send(Message::text(pushes.clone())).unwrap();
        assert_eq!(seat(&mut socket), "seat 0 pilot");
        assert!(lock(&door.live).held.is_empty());
        socket.send(Message::text(pushes)).unwrap();
        tick_with_inputs(&door.live);
        let Message::Text(step) = socket.read().unwrap() else {
            panic!("no step");
        };
        let step: Step<Input> = serde_json::from_str(&step).unwrap();
        assert_eq!(step.tick, start.start);
        let want = [seated(0, Some("pilot")), push(0, 1.0).into()];
        assert_eq!(step.inputs, want);

        // Something else than inputs ends the connection.
        socket.send(Message::text("hello")).unwrap();
        let ended = loop {
            match socket.read() {
                Ok(Message::Close(_)) | Err(_) => break true,
                Ok(_) => {}
            }
        };
        assert!(ended);
    }

    #[test]
    fn a_run_ends_with_its_replay_and_tells_the_pages() {
        let folder = Temp::new("end");
        let out = folder.0.join("live.replay");
        let door = door(Ipv4Addr::LOCALHOST.into());
        let (sender, heard) = sync_channel(QUEUE);
        lock(&door.live).joining.push(sender);
        let stop = AtomicBool::new(false);
        assert_eq!(play(&door.live, Some(3), &stop, &out, &door).unwrap(), DONE);
        let replay = kepler_replay::Replay::<Input>::from_bytes(&fs::read(&out).unwrap()).unwrap();
        assert_eq!(replay.hashes.len(), 4);
        // The page got the state after the first tick, then two steps, and then nothing more.
        let messages: Vec<_> = heard.try_iter().collect();
        assert_eq!(messages.len(), 4);
        assert!(heard.try_recv().is_err());
        let mut live = lock(&door.live);
        assert!(live.tick().is_err());
        assert_eq!(
            live.drive(&game(), "helper").unwrap_err().code,
            Code::NotFound
        );
        drop(live);
        // Stopped before the first tick: that one is the last.
        let door = self::door(Ipv4Addr::LOCALHOST.into());
        stop.store(true, SeqCst);
        play(&door.live, None, &stop, &out, &door).unwrap();
        let replay = kepler_replay::Replay::<Input>::from_bytes(&fs::read(&out).unwrap()).unwrap();
        assert_eq!(replay.hashes.len(), 2);
        // `--ticks 0`.
        let door = self::door(Ipv4Addr::LOCALHOST.into());
        play(&door.live, Some(0), &AtomicBool::new(false), &out, &door).unwrap();
        let replay = kepler_replay::Replay::<Input>::from_bytes(&fs::read(&out).unwrap()).unwrap();
        assert_eq!(replay.hashes.len(), 1);
    }

    #[test]
    fn no_input_comes_after_the_last_step() {
        let door = door(Ipv4Addr::LOCALHOST.into());
        let (sender, heard) = sync_channel(QUEUE);
        let mut live = lock(&door.live);
        live.tick().unwrap();
        live.pages.push(sender);
        live.drive(&game(), "helper").unwrap();
        let (player, _) = live.take_seat().unwrap();
        live.send(player, push(player, 1.0)).unwrap();
        let recorder = live.last_tick().unwrap();
        // The step of the last tick carried its input, and nothing more comes.
        let mut steps = vec![];
        self::steps(&heard, &mut steps);
        assert_eq!(steps.len(), 1);
        assert_eq!(actions(steps.remove(0).inputs), [push(player, 1.0)]);
        assert!(live.pages.is_empty());
        let action = json!({ "Push": 1 });
        assert_eq!(
            live.act(&game(), "helper", &action).unwrap_err().code,
            Code::NotFound
        );
        assert!(live.send(player, push(player, 2.0)).is_err());
        drop(live);
        let (replay, _) = recorder.finish().unwrap();
        assert_eq!(replay.inputs.len(), 3, "two seats and a push");
        assert!(replay.inputs.iter().all(|timed| timed.tick < replay.last()));
    }

    /// Ctrl+C is SIGINT, on Windows too. A signal reaches every handler of the process, so the
    /// test raises it in a process of its own: here it would stop the hosts of other tests.
    #[test]
    fn ctrl_c_stops_the_run_so_that_it_writes_its_replay() {
        const ALONE: &str = "KEPLER_TEST_CTRL_C_ALONE";
        let stop = Arc::new(AtomicBool::new(false));
        stop_on_signal(&stop).unwrap();
        if std::env::var_os(ALONE).is_some() {
            signal_hook::low_level::raise(signal_hook::consts::SIGINT).unwrap();
            assert!(stop.load(SeqCst));
            return;
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "live::tests::ctrl_c_stops_the_run_so_that_it_writes_its_replay",
            ])
            .env(ALONE, "1")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{text}");
        assert!(text.contains("1 passed"), "{text}");
        // Stands for the host of another test in this process.
        assert!(!stop.load(SeqCst));
    }

    #[test]
    fn a_host_opens_the_hub_and_the_page_of_its_project() {
        let project = Temp::new("open");
        write_still(&project.0);
        let hub = r#"{"members": [{"agent": "claude", "roles": ["player"], "writes": []}]}"#;
        fs::create_dir_all(project.0.join(".kepler")).unwrap();
        fs::write(project.0.join(".kepler/hub.json"), hub).unwrap();
        fs::write(project.0.join("index.html"), "<p>page</p>").unwrap();
        let options = Options {
            project: project.0.clone(),
            port: 0,
            page: Some(project.0.clone()),
            out: project.0.join("live.replay"),
            ..Options::default()
        };
        let opened = open(&options).unwrap();
        let address = opened.door.address;
        assert!(address.ip().is_loopback() && !opened.door.is_open);
        let host = format!("Host: 127.0.0.1:{}\r\n", address.port());
        let page = ask(address, &format!("GET / HTTP/1.1\r\n{host}\r\n"));
        assert!(page.ends_with("<p>page</p>"), "{page}");
        // The page gets the project, without what the folder holds besides it.
        let list = ask(
            address,
            &format!("GET /project.json HTTP/1.1\r\n{host}\r\n"),
        );
        assert!(list.contains(r#""project.toml""#), "{list}");
        assert!(!list.contains("hub.json"), "{list}");
        assert!(!opened.stop.load(SeqCst));
        drop(opened);

        // The port is taken, by the page of the host before.
        let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = taken.local_addr().unwrap().port();
        let why = open(&Options { port, ..options }).err().unwrap().1;
        assert!(why.contains("can't listen"), "{why}");

        let unbuilt = Options {
            project: project.0.clone(),
            page: Some(project.0.join("nothing")),
            ..Options::default()
        };
        assert!(open(&unbuilt).err().unwrap().1.contains("run.mjs build"));
    }

    #[test]
    fn the_page_must_be_built_first() {
        let folder = Temp::new("files");
        let missing = Files::read(&folder.0.join("nothing")).err().unwrap();
        assert!(missing.1.contains("run.mjs build"), "{}", missing.1);
        let empty = Files::read(&folder.0).err().unwrap();
        assert!(empty.1.contains("no index.html"), "{}", empty.1);
        assert_eq!(
            content_type("kepler-player_bg.wasm"),
            Some("application/wasm")
        );
        assert_eq!(content_type("check.js"), Some("text/javascript"));
        assert_eq!(content_type("package.json"), Some("application/json"));
        assert_eq!(content_type("README"), None);
    }

    #[test]
    fn a_session_acts_and_senses_through_the_stage() {
        let door = door(Ipv4Addr::LOCALHOST.into());
        let mut live = lock(&door.live);
        // Nobody drives it yet.
        let early = live.sense(&game(), "helper").unwrap_err();
        assert_eq!(early.code, Code::NotFound);
        assert_eq!(live.drive(&game(), "helper"), Ok(HOLD));
        let (tick, sight) = live.sense(&game(), "helper").unwrap();
        let controls = json!([
            { "instance": "thing-2", "controller": "Thing", "attributes": { "Speed": 1.0 } }
        ]);
        let want = json!({
            "tick": 0, "player": 0, "role": "helper", "actions": ["Push"], "controls": controls,
            "held": null, "until": null,
        });
        assert_eq!((tick, &sight), (0, &want));
        let pushes = json!({ "Push": 1 });
        assert_eq!(live.act(&game(), "helper", &pushes), Ok(0));
        for action in [
            json!({ "Jump": 1 }),
            json!({ "Push": "far" }),
            json!("Push"),
        ] {
            let refused = live.act(&game(), "helper", &action).unwrap_err();
            assert_eq!(refused.code, Code::BadRequest, "{action}");
        }
        assert_eq!(tick_all(&mut live, 1), [push(0, 1.0)]);
        let (_, sight) = live.sense(&game(), "helper").unwrap();
        assert_eq!(
            (&sight["held"], &sight["until"]),
            (&json!({ "Push": 1.0 }), &json!(HOLD))
        );
    }

    /// The inputs of so many ticks.
    fn tick_all(live: &mut Live, ticks: u64) -> Vec<Actions> {
        (0..ticks).flat_map(|_| tick(live)).collect()
    }

    #[test]
    fn the_actions_of_a_silent_session_end() {
        let door = door(Ipv4Addr::LOCALHOST.into());
        let mut live = lock(&door.live);
        live.drive(&game(), "helper").unwrap();
        let pushes = json!({ "Push": 1 });
        live.act(&game(), "helper", &pushes).unwrap();
        let held = tick_all(&mut live, HOLD);
        assert_eq!(held, vec![push(0, 1.0); usize::try_from(HOLD).unwrap()]);
        let (_, sight) = live.sense(&game(), "helper").unwrap();
        assert_eq!(
            (&sight["held"], &sight["until"]),
            (&json!(null), &json!(null))
        );
        assert_eq!(tick_all(&mut live, 2), [nothing(0)]);
        // A late one counts from its own tick.
        assert_eq!(live.act(&game(), "helper", &pushes), Ok(HOLD + 2));
        assert_eq!(tick_all(&mut live, 1), [push(0, 1.0)]);
        // What a person holds doesn't end by itself.
        let (player, _) = live.take_seat().unwrap();
        live.send(player, push(player, 1.0)).unwrap();
        tick_all(&mut live, 2 * HOLD);
        assert_eq!(tick(&mut live), [push(player, 1.0)]);
    }

    #[test]
    fn a_press_and_its_release_in_one_tick_both_reach_the_run() {
        let door = door(Ipv4Addr::LOCALHOST.into());
        let mut live = lock(&door.live);
        let (player, _) = live.take_seat().unwrap();
        assert_eq!(live.send(player, push(player, 1.0)), Ok(0));
        assert_eq!(live.send(player, push(player, 0.0)), Ok(1));
        assert_eq!(tick(&mut live), [push(player, 1.0)]);
        assert_eq!(tick(&mut live), [push(player, 0.0)]);
        assert_eq!(tick(&mut live), []);
    }

    #[test]
    fn a_head_has_its_path_and_headers() {
        let mut bytes: &[u8] =
            b"GET /live?x=1 HTTP/1.1\r\nHost: localhost:8114\r\nUpgrade: WebSocket\r\n\
              Connection: keep-alive, Upgrade\r\n\r\nrest";
        let (head, rest) = Head::read(&mut bytes).unwrap();
        assert_eq!(head.file(), "/live");
        assert_eq!(head.header("host"), Some("localhost:8114"));
        assert!(head.is_websocket());
        assert_eq!(rest, b"rest");
        let mut long = vec![b'a'; HEAD + 10];
        long.extend_from_slice(b"\r\n\r\n");
        assert!(Head::read(&mut long.as_slice()).is_err());
        assert!(Head::read(&mut &b"GET / HTTP/1.1\r\n"[..]).is_err());
    }

    #[test]
    fn only_pages_of_this_host_get_in() {
        let local = door(Ipv4Addr::LOCALHOST.into());
        let request = |host: &str, origin: &str| {
            head(&format!(
                "GET /live HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\n\r\n"
            ))
        };
        let mine = request("localhost:8114", "http://localhost:8114");
        assert!(local.is_for_me(&mine) && Door::is_from_me(&mine));
        // Through a name that somebody pointed at 127.0.0.1.
        let rebound = request("evil.example:8114", "http://evil.example:8114");
        assert!(!local.is_for_me(&rebound));
        // Another site, in the same browser.
        let other = request("localhost:8114", "https://evil.example");
        assert!(local.is_for_me(&other) && !Door::is_from_me(&other));
        assert!(!local.is_for_me(&head("GET / HTTP/1.1\r\n\r\n")));
        assert!(!local.is_for_me(&request("localhost:9999", "http://localhost:9999")));

        let open = door(Ipv4Addr::UNSPECIFIED.into());
        let far = request("host:8114", "http://host:8114");
        assert!(open.is_for_me(&far) && Door::is_from_me(&far));
        assert!(!Door::is_from_me(&request(
            "host:8114",
            "http://other:8114"
        )));
    }

    #[test]
    fn a_player_sends_only_the_actions_of_its_role() {
        let door = door(Ipv4Addr::LOCALHOST.into());
        let mut live = lock(&door.live);
        live.drive(&game(), "helper").unwrap();
        let (pilot, role) = live.take_seat().unwrap();
        assert_eq!((pilot, &role[..]), (1, "pilot"));
        let (watcher, role) = live.take_seat().unwrap();
        assert_eq!((watcher, &role[..]), (2, "watcher"));
        // For another player, and an action that its role lacks.
        assert!(live.send(pilot, push(0, 1.0)).is_err());
        assert!(live.send(watcher, push(watcher, 1.0)).is_err());
        assert!(live.held.is_empty());
    }

    #[test]
    fn a_session_drives_a_free_role_that_takes_agents() {
        let door = door(Ipv4Addr::LOCALHOST.into());
        let mut live = lock(&door.live);
        let (_, role) = live.take_seat().unwrap();
        assert_eq!(role, "pilot");
        let taken = live.drive(&game(), "pilot").unwrap_err();
        assert_eq!(taken.code, Code::NotAllowed);
        assert_eq!(live.drive(&game(), "helper"), Ok(HOLD));
        // The next session that drives it has the same seat.
        assert_eq!(live.drive(&game(), "helper"), Ok(HOLD));
        let other = GameId("other".into());
        for (game, role) in [(&game(), "nobody"), (&other, "helper")] {
            assert_eq!(live.drive(game, role).unwrap_err().code, Code::NotFound);
        }
    }

    /// Without roles in the project, everybody plays, until the runtime takes no more.
    #[test]
    fn everybody_plays_a_project_without_roles() {
        let mut live = Live::new(&still()).unwrap();
        live.project.roles.clear();
        live.seats = Seats::new(&live.project);
        for player in 0..16 {
            assert_eq!(live.take_seat(), Some((player, String::new())));
        }
        assert_eq!(live.take_seat(), None);
        live.send(1, push(1, 1.0)).unwrap();
        let inputs = live.inputs(0);
        assert!(inputs.contains(&Input::Seat(Seat {
            seat: 1,
            role: None
        })));
    }

    #[test]
    fn who_finds_no_role_watches_and_takes_no_number() {
        let mut live = Live::new(&still()).unwrap();
        live.project.roles.truncate(1);
        live.seats = Seats::new(&live.project);
        assert_eq!(live.take_seat(), Some((0, "pilot".into())));
        for _ in 0..40 {
            assert_eq!(live.take_seat(), None);
        }
        live.leave(0);
        assert_eq!(live.take_seat(), Some((0, "pilot".into())));
    }

    /// A role controls an entity that no `playerIndex` names, and its action runs an ability there.
    /// A person, a page that joins later, a session and the replay all play through the seats in the
    /// world.
    #[test]
    fn a_seat_controls_its_entity_in_the_host_the_pages_and_the_replay() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/projects/seated");
        let folder = Folder::read(&folder).unwrap_or_else(|Failure(_, why)| panic!("{why}"));
        let start = || folder.start(SEED).unwrap();
        let hum = |value: f64| Actions {
            player: 0,
            values: BTreeMap::from([("Hum".to_owned(), value)]),
        };
        let hums = |run: &Run| {
            let controlled = project::controlled(folder.project(), "pilot", run.world());
            controlled[0]["attributes"]["Hums"].as_f64().unwrap()
        };
        let mut live = Live::new(&folder).unwrap();
        assert_eq!(live.take_seat(), Some((0, "pilot".into())));
        live.send(0, hum(1.0)).unwrap();
        (0..3).for_each(|_| _ = live.tick().unwrap());
        assert_eq!(hums(live.run().unwrap().1), 3.0);

        // A page that joins now never hears of the seat: it's in the state.
        let (sender, heard) = sync_channel(QUEUE);
        live.joining.push(sender);
        live.tick().unwrap();
        let mut page = start();
        let _start = heard.try_recv().unwrap();
        let Message::Binary(state) = heard.try_recv().unwrap() else {
            panic!("no state");
        };
        page.world_mut().load(&state).unwrap();
        live.tick().unwrap();
        // The person goes, and the seat after the release. The next one takes it at once.
        live.leave(0);
        live.tick().unwrap();
        live.tick().unwrap();
        assert_eq!(hums(live.run().unwrap().1), 5.0);
        let follow = |page: &mut Run| {
            let mut steps = vec![];
            self::steps(&heard, &mut steps);
            for step in &steps {
                step.inputs.iter().for_each(|i| page.input(i).unwrap());
                page.tick().unwrap();
                assert_eq!(page.world().hash().unwrap(), step.hash, "{}", step.tick);
            }
            steps
                .into_iter()
                .map(|step| step.inputs)
                .collect::<Vec<_>>()
        };
        let want: [Vec<Input>; 3] = [
            vec![hum(1.0).into()],
            vec![nothing(0).into()],
            vec![seated(0, None)],
        ];
        assert_eq!(follow(&mut page), want);
        // Whoever has no seat controls nothing.
        let mut nobody = start();
        nobody
            .world_mut()
            .load(&page.world().save().unwrap())
            .unwrap();
        nobody.input(&hum(1.0).into()).unwrap();
        nobody.tick().unwrap();
        assert_eq!(hums(&nobody), 5.0);

        // A session drives the role.
        let game = GameId("seated-hum".into());
        live.drive(&game, "pilot").unwrap();
        live.act(&game, "pilot", &json!({ "Hum": 1 })).unwrap();
        live.tick().unwrap();
        assert_eq!(
            follow(&mut page),
            [vec![seated(0, Some("pilot")), hum(1.0).into()]]
        );
        assert_eq!(hums(&page), 6.0);

        let (replay, run) = live.end().unwrap().finish().unwrap();
        let played = kepler_replay::play(&replay, start(), start).unwrap();
        assert_eq!(played.world().hash().unwrap(), run.world().hash().unwrap());
        assert_eq!(hums(&played), 6.0);
    }

    #[test]
    fn who_takes_a_seat_as_another_leaves_keeps_it() {
        let mut live = Live::new(&still()).unwrap();
        live.take_seat().unwrap();
        live.send(0, push(0, 1.0)).unwrap();
        live.tick().unwrap();
        live.leave(0);
        assert_eq!(live.take_seat(), Some((0, "pilot".into())));
        live.send(0, push(0, 2.0)).unwrap();
        let pilot = seated(0, Some("pilot"));
        assert_eq!(tick_inputs(&mut live), [pilot, nothing(0).into()]);
        assert_eq!(tick_inputs(&mut live), [push(0, 2.0).into()]);
    }

    /// The steps that a page got, in order.
    fn steps(heard: &Receiver<Message>, steps: &mut Vec<Step<Input>>) {
        for message in heard.try_iter() {
            if let Message::Text(text) = message
                && let Ok(step) = serde_json::from_str(&text)
            {
                steps.push(step);
            }
        }
    }

    #[test]
    fn a_page_that_joins_gets_the_state_before_the_inputs_of_its_tick() {
        let door = door(Ipv4Addr::LOCALHOST.into());
        let mut live = lock(&door.live);
        live.tick().unwrap();
        let (sender, heard) = sync_channel(QUEUE);
        live.joining.push(sender);
        let hash = live.tick().unwrap();
        let (player, _) = live.take_seat().unwrap();
        live.send(player, push(player, 1.0)).unwrap();
        live.tick().unwrap();
        let Message::Text(start) = heard.try_recv().unwrap() else {
            panic!("no start");
        };
        let start: Start = serde_json::from_str(&start).unwrap();
        assert_eq!(start, Start { start: 2, hash });
        let Message::Binary(bytes) = heard.try_recv().unwrap() else {
            panic!("no state");
        };
        let mut run = still().start(SEED).unwrap();
        run.world_mut().load(&bytes).unwrap();
        assert_eq!(run.world().hash().unwrap(), hash);
        let Message::Text(step) = heard.try_recv().unwrap() else {
            panic!("no step");
        };
        let step: Step<Input> = serde_json::from_str(&step).unwrap();
        assert_eq!((step.tick, step.inputs.len()), (2, 2));
        for input in &step.inputs {
            run.input(input).unwrap();
        }
        run.tick().unwrap();
        assert_eq!(run.world().hash().unwrap(), step.hash);
    }
}
