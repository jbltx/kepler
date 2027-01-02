//! `kepler play arena --hub`: runs arena in real time, hosts the hub with arena as its stage, and
//! serves the web player that plays the hero.
//!
//! The host owns the run. Each input goes into the journal at the tick when it comes: those of the
//! page for the hero, and the decisions of player sessions for the goblins. A page gets the state
//! once and then each tick with its inputs and hash, see [`kepler_replay::live`]. At the end the
//! journal is a replay that plays without host, page or session.
//!
//! **Who gets in.** The page and its WebSocket are on one port, on 127.0.0.1 unless `--bind` says
//! otherwise. A request must name this host, so that a web page under another name can't reach it
//! through the browser. A WebSocket must come from a page of this host: browsers send its `Origin`.

use std::{
    collections::BTreeMap,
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

use kepler_arena::{Arena, DEADLINE, DOCUMENTS, Decision, Input, NotTaken, Setup};
use kepler_hub::{Found, Limits, Others, Server, Stage};
use kepler_protocol::{
    GameId,
    hub::{Code, Refusal},
};
use kepler_replay::{
    Game, Recorder,
    live::{Start, Step},
};
use serde_json::Value;
use tungstenite::{
    Message, WebSocket,
    handshake::derive_accept_key,
    protocol::{Role, WebSocketConfig},
};

use crate::{
    audit,
    hub::find_project,
    play::{DONE, EVERY, FAILED, Failure, may_replace, write},
    player,
};

/// Every live run starts the same.
pub const SEED: u64 = 7;
/// Where `apps/player/web/run.mjs` serves the page too.
pub const PORT: u16 = 8114;
/// The path of the WebSocket.
const PATH: &str = "/live";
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
    pub project: Option<PathBuf>,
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
            project: None,
            bind: Ipv4Addr::LOCALHOST.into(),
            port: PORT,
            page: None,
            ticks: None,
            out: PathBuf::from("arena-live.replay"),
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

/// What a session hears when the game doesn't take its input.
pub fn refusal_of(refused: &NotTaken) -> Refusal {
    match refused {
        NotTaken::Undriven(_) => refusal(Code::NotAllowed, "nobody can decide for that one"),
        NotTaken::Unseen { .. } => refusal(Code::BadRequest, "it doesn't see that one"),
        NotTaken::Down(_) => refusal(Code::BadRequest, "that one is down"),
        NotTaken::Walk(_) => refusal(Code::BadRequest, "walk takes two numbers from -1 to 1"),
        NotTaken::Action(_) => refusal(Code::BadRequest, "no ability has that input"),
        NotTaken::Words(_) => refusal(Code::BadRequest, &refused.to_string()),
    }
}

/// The run, and who hears of it.
struct Live {
    game: GameId,
    /// `None` once the run ended.
    recorder: Option<Recorder<Arena>>,
    /// The inputs of the tick that comes next, in the order in which they came.
    inputs: Vec<Input>,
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
    fn new(setup: &Arc<Setup>) -> Self {
        Self {
            game: GameId(Arena::NAME.into()),
            recorder: Some(Recorder::new(
                Arena::new(setup, SEED),
                setup.header(SEED),
                EVERY,
            )),
            inputs: vec![],
            pages: vec![],
            joining: vec![],
        }
    }

    fn recorder(&mut self) -> Result<&mut Recorder<Arena>, Refusal> {
        let ended = || refusal(Code::NotFound, "the run ended");
        self.recorder.as_mut().ok_or_else(ended)
    }

    fn arena(&mut self, game: &GameId, character: &str) -> Result<&Arena, Refusal> {
        let is_mine = *game == self.game;
        let arena = self.recorder()?.game();
        let found = arena.actors().find(|actor| actor.name == Some(character));
        match found {
            Some(_) if is_mine => Ok(arena),
            _ => Err(refusal(Code::NotFound, "no such game or character")),
        }
    }

    /// Into the journal at this tick, and to the pages with the next step.
    fn input(&mut self, input: Input) -> Result<u64, Refusal> {
        let recorder = self.recorder()?;
        let tick = recorder.tick();
        recorder
            .input(input.clone())
            .map_err(|refused| refusal_of(&refused))?;
        self.inputs.push(input);
        Ok(tick)
    }

    /// What a page sends: keys of the hero, and Enter's new round, never a decision for another
    /// character.
    fn hero(&mut self, inputs: Vec<Input>) {
        for input in inputs {
            if !matches!(input, Input::Decide { .. }) {
                // The page shows the hero as it is, so it sees itself what didn't work.
                let _ = self.input(input);
            }
        }
    }

    /// Runs the last tick, tells the pages and ends the run, all in one step.
    fn last_tick(&mut self) -> Result<Recorder<Arena>, String> {
        self.tick()?;
        self.end()
    }

    /// Ends the run. Their threads close the connections, so the pages know that it ended.
    fn end(&mut self) -> Result<Recorder<Arena>, String> {
        self.pages.clear();
        self.joining.clear();
        self.recorder
            .take()
            .ok_or_else(|| "the run ended twice".into())
    }

    /// Runs a tick, and tells the pages.
    fn tick(&mut self) -> Result<u64, String> {
        let recorder = self.recorder.as_mut().ok_or("the run ended")?;
        let tick = recorder.tick();
        recorder.advance(1).map_err(|e| e.to_string())?;
        let world = recorder.game().world();
        let hash = world.hash().map_err(|e| e.to_string())?;
        let inputs = mem::take(&mut self.inputs);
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

impl Stage for Live {
    fn drive(&mut self, game: &GameId, character: &str) -> Result<u64, Refusal> {
        let arena = self.arena(game, character)?;
        let mut actors = arena.actors();
        // The page plays the hero.
        if actors.any(|actor| actor.name == Some(character) && actor.is_player) {
            return Err(refusal(Code::NotAllowed, "nobody can decide for that one"));
        }
        Ok(DEADLINE)
    }

    fn sense(&mut self, game: &GameId, character: &str) -> Result<(u64, Value), Refusal> {
        let sight = self.arena(game, character)?.sight(character);
        let sight = sight.ok_or_else(|| refusal(Code::NotFound, "it stands nowhere"))?;
        let value = serde_json::to_value(&sight).map_err(|_| refusal(Code::Internal, "no JSON"))?;
        Ok((sight.tick, value))
    }

    fn act(&mut self, game: &GameId, character: &str, action: &Value) -> Result<u64, Refusal> {
        self.arena(game, character)?;
        let decision: Decision = serde_json::from_value(action.clone()).map_err(|_| {
            let says = r#"an action is {"walk": [x, z]}, {"chase": <name>} or "stand""#;
            refusal(Code::BadRequest, says)
        })?;
        let input = Input::Decide {
            character: character.into(),
            decision,
        };
        self.input(input)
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
        .name("arena".into())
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
    let project = find_project(options.project.clone()).map_err(failed)?;
    let page = match &options.page {
        Some(page) => page.clone(),
        None => std::env::var_os("CARGO_TARGET_DIR")
            .map_or_else(|| PathBuf::from("target"), PathBuf::from)
            .join("player-web"),
    };
    let files = Files::read(&page)?;
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).map_err(failed)?);
    let live = Arc::new(Mutex::new(Live::new(&setup)));

    let limits = Limits {
        by_address: !options.shared_address,
        ..Limits::default()
    };
    let playtests = player::playtests(&project).map_err(failed)?;
    let found = Server::start(&project, limits, playtests).map_err(failed)?;
    let Found::Here(mut server) = found else {
        let why = "a hub of this project runs already. Stop it, so that this one can host arena";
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
    println!("arena runs live on http://{shown}/?live");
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
    let (replay, arena) = recorder.finish().map_err(failed)?;
    write(out, &replay)?;
    let hash = arena.world().hash().map_err(failed)?;
    let decisions = replay.inputs.iter();
    let decisions = decisions.filter(|timed| matches!(timed.input, Input::Decide { .. }));
    let decisions = decisions.count();
    println!(
        "recorded {} ticks in {}, with {} inputs for the hero and {decisions} decisions. The state \
         hash at the end is {hash:016x}",
        replay.ticks(),
        out.display(),
        replay.inputs.len() - decisions,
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

/// The files of the built page, by name. Read again for each request, so a new build needs no new
/// host.
struct Files {
    folder: PathBuf,
    names: Vec<String>,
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
        })
    }

    fn get(&self, name: &str) -> Option<Vec<u8>> {
        let name = self.names.iter().find(|known| *known == name)?;
        fs::read(self.folder.join(name)).ok()
    }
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
    let Some(bytes) = door.files.get(name) else {
        return answer(&mut stream, "404 Not Found");
    };
    let kind = content_type(name).unwrap_or("application/octet-stream");
    // Or the browser keeps the old build.
    let text = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
         Connection: close\r\n\r\n",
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
    let mut walks = false;
    let result = talk(&mut socket, &steps, live, &mut walks);
    // Or the hero walks on with nobody at its keys. Through the journal, so the replay stops too.
    if walks {
        lock(live).hero(vec![Input::Move([0.0, 0.0])]);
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
    walks: &mut bool,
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
                let inputs: Vec<Input> = serde_json::from_str(&text)
                    .map_err(|e| io::Error::new(ErrorKind::InvalidData, e))?;
                if inputs.len() > INPUTS {
                    return Err(ErrorKind::InvalidData.into());
                }
                for input in &inputs {
                    if let Input::Move(way) = input {
                        *walks = *way != [0.0, 0.0];
                    }
                }
                lock(live).hero(inputs);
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

    fn door(bind: IpAddr) -> Door {
        let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        Door {
            address: SocketAddr::new(bind, 8114),
            is_open: !bind.is_loopback(),
            files: Files {
                folder: PathBuf::new(),
                names: vec![],
            },
            live: Arc::new(Mutex::new(Live::new(&setup))),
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
            if !live.inputs.is_empty() {
                live.tick().unwrap();
                return;
            }
            drop(live);
            thread::yield_now();
        }
    }

    /// A door on a free port, that serves a page from `folder`.
    fn serve(folder: &Temp) -> Arc<Door> {
        fs::write(folder.0.join("index.html"), "<p>arena</p>").unwrap();
        let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let door = Arc::new(Door {
            address: listener.local_addr().unwrap(),
            is_open: false,
            files: Files::read(&folder.0).unwrap(),
            live: Arc::new(Mutex::new(Live::new(&setup))),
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

    fn hero_at(live: &mut Live) -> String {
        let arena = live.recorder().unwrap().game();
        let hero = arena.actors().find(|actor| actor.is_player).unwrap();
        format!("{:?}", hero.position)
    }

    #[test]
    fn a_page_that_goes_lets_go_of_the_hero() {
        let folder = Temp::new("gone");
        let door = serve(&folder);
        let (mut socket, _) = join(&door);
        socket
            .send(Message::text(r#"[{"Move": [0.0, 1.0]}]"#))
            .unwrap();
        tick_with_inputs(&door.live);
        // Mid-walk.
        socket.close(None).unwrap();
        while socket.read().is_ok() {}
        drop(socket);
        while door.open.load(SeqCst) > 0 {
            thread::yield_now();
        }
        let mut live = lock(&door.live);
        // It may take a few ticks to come to a stop.
        for _ in 0..60 {
            live.tick().unwrap();
        }
        let stopped = hero_at(&mut live);
        live.tick().unwrap();
        assert_eq!(hero_at(&mut live), stopped);
        let (replay, arena) = live.recorder.take().unwrap().finish().unwrap();
        drop(live);
        let walks = replay.inputs.iter().map(|timed| &timed.input);
        assert_eq!(
            walks.collect::<Vec<_>>(),
            [&Input::Move([0.0, 1.0]), &Input::Move([0.0, 0.0])]
        );
        let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        let fresh = || Arena::new(&setup, SEED);
        let played = kepler_replay::play(&replay, fresh(), fresh).unwrap();
        assert_eq!(
            played.world().hash().unwrap(),
            arena.world().hash().unwrap()
        );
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
            page.starts_with("HTTP/1.1 200 OK") && page.ends_with("<p>arena</p>"),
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
        assert!(get(format!("POST / HTTP/1.1\r\n{host}\r\n")).contains("405"));
        assert!(get("GET / HTTP/1.1\r\nHost: evil.example\r\n\r\n".into()).contains("421"));
        assert!(get(format!("GET /live HTTP/1.1\r\n{host}\r\n")).contains("403"));

        let (mut socket, start) = join(&door);

        // The hero's keys go into the journal at the host's tick, and come back in its step.
        socket
            .send(Message::text(r#"[{"Move": [0.0, 1.0]}]"#))
            .unwrap();
        tick_with_inputs(&door.live);
        let Message::Text(step) = socket.read().unwrap() else {
            panic!("no step");
        };
        let step: Step<Input> = serde_json::from_str(&step).unwrap();
        assert_eq!(step.tick, start.start);
        assert_eq!(step.inputs, vec![Input::Move([0.0, 1.0])]);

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
        let arena = GameId("arena".into());
        assert_eq!(
            live.drive(&arena, "goblin-1").unwrap_err().code,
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
        live.hero(vec![Input::Move([0.0, 1.0])]);
        let recorder = live.last_tick().unwrap();
        // The step of the last tick carried its input, and nothing more comes.
        let mut steps = vec![];
        self::steps(&heard, &mut steps);
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].inputs, vec![Input::Move([0.0, 1.0])]);
        assert!(live.pages.is_empty());
        let arena = GameId("arena".into());
        let decision = serde_json::json!("stand");
        assert_eq!(
            live.act(&arena, "goblin-1", &decision).unwrap_err().code,
            Code::NotFound
        );
        live.hero(vec![Input::Move([1.0, 0.0])]);
        drop(live);
        let (replay, _) = recorder.finish().unwrap();
        assert_eq!(replay.inputs.len(), 1);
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
        let hub = r#"{"members": [{"agent": "claude", "roles": ["player"], "writes": []}]}"#;
        fs::create_dir_all(project.0.join(".kepler")).unwrap();
        fs::write(project.0.join(".kepler/hub.json"), hub).unwrap();
        fs::write(project.0.join("index.html"), "<p>arena</p>").unwrap();
        let options = Options {
            project: Some(project.0.clone()),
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
        assert!(page.ends_with("<p>arena</p>"), "{page}");
        assert!(!opened.stop.load(SeqCst));
        drop(opened);

        // The port is taken, by the page of the host before.
        let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = taken.local_addr().unwrap().port();
        let why = open(&Options { port, ..options }).err().unwrap().1;
        assert!(why.contains("can't listen"), "{why}");

        let unbuilt = Options {
            project: Some(project.0.clone()),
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
        let arena = GameId("arena".into());
        let (tick, sight) = live.sense(&arena, "goblin-1").unwrap();
        assert_eq!(
            (tick, &sight["me"]["name"]),
            (0, &serde_json::json!("goblin-1"))
        );
        let stand = serde_json::json!("stand");
        assert_eq!(live.act(&arena, "goblin-1", &stand), Ok(0));
        for (action, want) in [
            (serde_json::json!({ "fly": true }), Code::BadRequest),
            (serde_json::json!({ "walk": [3.0, 0.0] }), Code::BadRequest),
            (serde_json::json!({ "chase": "nobody" }), Code::BadRequest),
        ] {
            let refused = live.act(&arena, "goblin-1", &action).unwrap_err();
            assert_eq!(refused.code, want, "{action}");
        }
        assert_eq!(
            live.act(&arena, "player-1", &stand).unwrap_err().code,
            Code::NotAllowed
        );
        assert_eq!(live.inputs.len(), 1);
        assert_eq!(
            live.input(Input::Press("Nothing".into())).unwrap_err().code,
            Code::BadRequest
        );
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
    fn a_page_drives_only_the_hero() {
        let door = door(Ipv4Addr::LOCALHOST.into());
        let mut live = lock(&door.live);
        let decide = Input::Decide {
            character: "goblin-1".into(),
            decision: Decision::Stand,
        };
        live.hero(vec![
            decide,
            Input::Move([0.0, 1.0]),
            Input::Move([3.0, 0.0]),
        ]);
        assert_eq!(live.inputs, vec![Input::Move([0.0, 1.0])]);
    }

    #[test]
    fn a_session_can_not_drive_the_hero() {
        let door = door(Ipv4Addr::LOCALHOST.into());
        let mut live = lock(&door.live);
        let arena = GameId("arena".into());
        assert_eq!(live.drive(&arena, "goblin-1"), Ok(DEADLINE));
        assert_eq!(
            live.drive(&arena, "player-1").unwrap_err().code,
            Code::NotAllowed
        );
        assert_eq!(
            live.drive(&arena, "nobody").unwrap_err().code,
            Code::NotFound
        );
        let other = GameId("other".into());
        assert_eq!(
            live.drive(&other, "goblin-1").unwrap_err().code,
            Code::NotFound
        );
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

    /// Walks the hero into the lava, and keeps it there, until the round ends.
    fn lose(live: &mut Live, heard: &Receiver<Message>, seen: &mut Vec<Step<Input>>) {
        let mut walks = false;
        for _ in 0..10_000 {
            let arena = live.recorder().unwrap().game();
            if arena.outcome().is_some() {
                return;
            }
            let hero = arena.actors().find(|actor| actor.is_player).unwrap();
            let in_lava = arena.regions_of("player-1").contains(&"LavaPit");
            if !hero.is_down && !walks && !in_lava {
                live.hero(vec![Input::Move([0.0, -1.0])]);
                walks = true;
            } else if walks && in_lava {
                live.hero(vec![Input::Move([0.0, 0.0])]);
                walks = false;
            }
            live.tick().unwrap();
            steps(heard, seen);
        }
        panic!("the round never ended");
    }

    #[test]
    fn the_hero_starts_a_new_round_and_the_replay_plays_through_it() {
        let door = door(Ipv4Addr::LOCALHOST.into());
        let mut live = lock(&door.live);
        let arena = GameId("arena".into());
        let (sender, heard) = sync_channel(QUEUE);
        live.joining.push(sender);
        let mut seen = vec![];
        live.tick().unwrap();
        let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        let mut page = Arena::new(&setup, SEED);
        let (Ok(Message::Text(_)), Ok(Message::Binary(bytes))) =
            (heard.try_recv(), heard.try_recv())
        else {
            panic!("no state");
        };
        page.world_mut().load(&bytes).unwrap();
        assert_eq!(live.drive(&arena, "goblin-1"), Ok(DEADLINE));
        let walk = serde_json::json!({ "walk": [1.0, 0.0] });
        live.act(&arena, "goblin-1", &walk).unwrap();
        lose(&mut live, &heard, &mut seen);
        let game = live.recorder().unwrap().game();
        assert_eq!(game.outcome(), Some(kepler_arena::Outcome::Lost));
        // The session can tell a lost round from losing sight.
        let round = |live: &mut Live| live.sense(&arena, "goblin-1").unwrap().1["round"].clone();
        assert_eq!(round(&mut live), "lost");
        for _ in 0..30 {
            live.tick().unwrap();
        }

        // Enter on the page. The tick goes on, and so does the session.
        let restart = live.recorder().unwrap().tick();
        live.hero(vec![Input::Restart]);
        assert_eq!(live.inputs, [Input::Restart]);
        live.tick().unwrap();
        let game = live.recorder().unwrap().game();
        assert_eq!(game.outcome(), None);
        assert_eq!(game.world().tick(), restart + 1);
        assert_eq!(round(&mut live), "running");
        assert_eq!(live.drive(&arena, "goblin-1"), Ok(DEADLINE));
        assert_eq!(live.act(&arena, "goblin-1", &walk), Ok(restart + 1));
        live.hero(vec![Input::Move([0.0, 1.0])]);
        for _ in 0..60 {
            live.tick().unwrap();
        }

        // A page that comes now sees the new round.
        let (sender, late) = sync_channel(QUEUE);
        live.joining.push(sender);
        let hash = live.tick().unwrap();
        let Ok(Message::Text(start)) = late.try_recv() else {
            panic!("no start");
        };
        let start: Start = serde_json::from_str(&start).unwrap();
        let Ok(Message::Binary(bytes)) = late.try_recv() else {
            panic!("no state");
        };
        let mut joined = Arena::new(&setup, SEED);
        joined.world_mut().load(&bytes).unwrap();
        assert_eq!(start.hash, hash);
        assert_eq!(joined.world().hash().unwrap(), hash);
        assert_eq!(joined.outcome(), None);
        for _ in 0..30 {
            live.tick().unwrap();
        }
        steps(&heard, &mut seen);

        // The replay plays through the restart, with the hashes that the page saw.
        let (replay, arena) = live.recorder.take().unwrap().finish().unwrap();
        drop(live);
        let restarts = replay.inputs.iter().filter(|t| t.input == Input::Restart);
        assert_eq!(restarts.map(|t| t.tick).collect::<Vec<_>>(), [restart]);
        assert_eq!(seen.first().map(|step| step.tick), Some(1));
        // Each tick after the first, up to the end.
        assert_eq!(seen.len() as u64, replay.last() - 1);
        assert_eq!(seen.last().map(|step| step.tick + 1), Some(replay.last()));
        // A recorded hash is after the inputs of its tick, and a step's before them.
        let quiet = seen
            .iter()
            .filter(|s| replay.inputs_at(s.tick + 1).next().is_none());
        for step in quiet {
            let at = usize::try_from(step.tick + 1).unwrap();
            assert_eq!(replay.hashes[at], step.hash, "tick {}", step.tick);
        }
        // The page ran the same ticks, the restart too.
        for step in &seen {
            assert_eq!(step.tick, page.world().tick());
            for input in &step.inputs {
                page.input(input).unwrap();
            }
            page.tick().unwrap();
            assert_eq!(
                page.world().hash().unwrap(),
                step.hash,
                "tick {}",
                step.tick
            );
        }
        let fresh = || Arena::new(&setup, SEED);
        let played = kepler_replay::play(&replay, fresh(), fresh).unwrap();
        let hash = arena.world().hash().unwrap();
        assert_eq!(played.world().hash().unwrap(), hash);
        assert_eq!(page.world().hash().unwrap(), hash);
    }

    #[test]
    fn a_page_that_joins_gets_the_state_before_the_inputs_of_its_tick() {
        let door = door(Ipv4Addr::LOCALHOST.into());
        let mut live = lock(&door.live);
        live.tick().unwrap();
        let (sender, heard) = sync_channel(QUEUE);
        live.joining.push(sender);
        let hash = live.tick().unwrap();
        live.input(Input::Move([1.0, 0.0])).unwrap();
        live.tick().unwrap();
        let Message::Text(start) = heard.try_recv().unwrap() else {
            panic!("no start");
        };
        let start: Start = serde_json::from_str(&start).unwrap();
        assert_eq!(start, Start { start: 2, hash });
        let Message::Binary(bytes) = heard.try_recv().unwrap() else {
            panic!("no state");
        };
        let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        let mut arena = Arena::new(&setup, SEED);
        arena.world_mut().load(&bytes).unwrap();
        assert_eq!(arena.world().hash().unwrap(), hash);
        let Message::Text(step) = heard.try_recv().unwrap() else {
            panic!("no step");
        };
        let step: Step<Input> = serde_json::from_str(&step).unwrap();
        assert_eq!((step.tick, step.inputs.len()), (2, 1));
        for input in &step.inputs {
            arena.input(input).unwrap();
        }
        arena.tick().unwrap();
        assert_eq!(arena.world().hash().unwrap(), step.hash);
    }
}
