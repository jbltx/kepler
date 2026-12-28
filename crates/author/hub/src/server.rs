//! The hub on this machine's own network address, for the programs of one user, and on another one
//! for agents on other machines.
//!
//! Everything goes over a WebSocket: a client sends a [`Call`] as text and gets a [`FromHub`]. It
//! can send the next one after the answer.
//!
//! **Who gets in.** Only programs that can read the project's `.kepler/local/address.json`, so those
//! of the same user. Web pages can call this address too, also under a name of their own that leads
//! here. So the hub refuses a request with an `Origin`, which browsers always send with a
//! WebSocket, and one for another `Host`. There is no answer to other HTTP requests.
//!
//! That file's token doesn't say which agent somebody is. The agents of one user could take each
//! other's name, as they could change each other's files.
//!
//! **Agents with a token of their own**, see [`Tokens`], get in as that agent only. They can't open a
//! session with another name, and can't use another agent's session, even if they know its id. Once
//! their token is withdrawn, nothing more is done or said for them, and their connection ends.
//!
//! **Other machines** reach a second address, see [`Server::let_others_in`]. It speaks only TLS and
//! takes only tokens of agents, never the one of the file. What strangers do there can't take the
//! places of this machine's programs. One address may only have a few connections without a token, and
//! one agent only a few with it. An agent that sends too much waits for its answers. The time that
//! the hub spends on its calls counts too.
//!
//! **One call at a time.** All callers take turns, see [`Turns`], and the hub parses a call only in
//! its turn. So a few large calls don't take the memory of many, and an agent with many connections
//! holds up nobody longer than one with a single connection.
//!
//! **Lost clients.** The id of a session is its key. If the client that opened one breaks off without
//! a goodbye, which is WebSocket's close message, maybe nobody has the key. So the session ends,
//! unless somebody called with it by then. Any other session outlives its connections.
//!
//! **Slow clients.** Each connection has its own thread, and each step has a time limit. The hub
//! itself is on the [owner](crate::owner)'s thread, which never waits for one of them.

use std::{
    collections::BTreeMap,
    io::ErrorKind,
    net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

use kepler_protocol::{
    AgentId, SessionId, VERSION,
    hub::{Call, Code, FromHub, Question, Refusal, Reply},
};
use rustls::ServerConfig;
use serde::Deserialize;
use tungstenite::{
    Error, Message, WebSocket, accept_hdr_with_config,
    error::ProtocolError,
    handshake::server::{ErrorResponse, Request, Response},
    http::{HeaderValue, StatusCode, header},
    protocol::WebSocketConfig,
};

use crate::{
    Client, Config, Folder, Hub, Past, Playtests, Stage,
    machine::Machine,
    owner::{Job, Order, Owner},
    players::Players,
    private::{ADDRESS, Address, is_same, secret, write_private},
    rate::{Debts, Rate, caller},
    timed::Timed,
    tls::{self, Fingerprint, Line},
    tokens::{Badge, Tokens},
    turns::{Turn, Turns},
};

/// The header with the hub's proof.
pub(crate) const PROOF: &str = "kepler-proof";
/// The most bytes in one message to the hub. An edit can hold a whole document, which has 4 MiB.
pub const MAX_MESSAGE: usize = 8 << 20;
/// How long a second hub looks for the first one, which maybe starts right now.
const SEARCH: Duration = Duration::from_secs(10);
/// How often the hub looks for connections whose token was withdrawn.
const LOOK: Duration = Duration::from_secs(1);

/// What a client may use up.
#[derive(Clone, Debug)]
pub struct Limits {
    /// Connections that didn't show the token yet. More of them wait in line.
    pub strangers: usize,
    /// How long one has to show it.
    pub handshake: Duration,
    /// Connections that did. More of them are refused.
    pub clients: usize,
    /// How long one may be silent, or take to send a message. A ping counts as one.
    pub idle: Duration,
    /// How long one may take to receive a reply.
    pub send: Duration,
    /// How long a [`Wait`](kepler_protocol::hub::Request::Wait) lasts at most. It is also never
    /// longer than half a lease.
    pub wait: Duration,
    /// Whether the two limits of one address below hold. Turn them off where all clients seem to
    /// come from one address, such as behind Docker Desktop or a NAT: there they would hold for all
    /// of them together.
    pub by_address: bool,
    /// Connections that one address on another machine may have before they show a token. More of
    /// them are closed.
    pub strangers_of_address: usize,
    /// New connections of one address on another machine. More of them are closed.
    pub address: Rate,
    /// Connections of one agent with a token. More of them are refused.
    pub clients_of_agent: usize,
    /// What one agent with a token may send and get: 1 for a message, and 1 more for each 64 KiB in
    /// it or in the reply. After that it waits.
    pub agent: Rate,
    /// What one second of the hub's own work on a call costs that agent, in the units of `agent`.
    /// Parsing the call counts too.
    pub work: f64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            strangers: 32,
            handshake: Duration::from_secs(5),
            clients: 128,
            idle: Duration::from_secs(60),
            send: Duration::from_secs(30),
            wait: Duration::from_secs(60),
            by_address: true,
            strangers_of_address: 8,
            // Each call of `kepler mcp` is a new connection, and many machines can share an address.
            address: Rate {
                each_second: 20.0,
                burst: 200.0,
            },
            clients_of_agent: 16,
            agent: Rate {
                each_second: 50.0,
                burst: 300.0,
            },
            // So one agent keeps the hub busy for a fifth of the time at most, after 1.2 s at once.
            work: 250.0,
        }
    }
}

/// The project's hub: this one, or one that runs already.
pub enum Found {
    Here(Box<Server>),
    There(SocketAddr),
}

/// A hub that listens, but doesn't answer before [`Server::run`].
pub struct Server {
    hub: Hub,
    address: SocketAddr,
    listener: TcpListener,
    door: Arc<Door>,
    others: Option<(TcpListener, Arc<Door>)>,
    project: PathBuf,
    playtests: Option<Playtests>,
}

/// Where agents on other machines get in. There is no way to leave a part of it out.
pub struct Others {
    pub address: SocketAddr,
    /// PEM files. Only the user may be able to read the key.
    pub certificate: PathBuf,
    pub key: PathBuf,
}

impl Server {
    /// Starts the hub of a project, unless one runs. Without `playtests` it can do everything else.
    ///
    /// # Errors
    /// If the project isn't ready for a hub, or one has it open and doesn't answer.
    pub fn start(
        project: &Path,
        limits: Limits,
        playtests: Option<Playtests>,
    ) -> Result<Found, String> {
        let config = Config::read(project)?;
        let end = Instant::now() + SEARCH;
        loop {
            // The lock decides which one is first. It goes away with its process, also in a crash.
            match Folder::open(project) {
                Ok(folder) => {
                    let mut server = Self::listen(project, folder, config, limits)?;
                    server.playtests = playtests;
                    return Ok(Found::Here(Box::new(server)));
                }
                Err(e) if e.kind() == ErrorKind::ResourceBusy => {}
                Err(e) => return Err(format!("the hub can't open {}: {e}", project.display())),
            }
            match Client::connect(project) {
                Ok(client) => return Ok(Found::There(client.address())),
                Err(e) if Instant::now() > end => {
                    return Err(format!("another hub has this project open, but: {e}"));
                }
                // It has the lock, and it doesn't listen yet.
                Err(_) => thread::sleep(Duration::from_millis(20)),
            }
        }
    }

    fn listen(
        project: &Path,
        folder: Folder,
        config: Config,
        limits: Limits,
    ) -> Result<Self, String> {
        let tokens = Tokens::of(project);
        // A damaged file is better heard of now than when nobody gets in.
        tokens.agents()?;
        let hub = Hub::open(Box::new(folder), Box::new(Machine), config).map_err(|e| e.message)?;
        let ready = || {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
            let address = Address {
                port: listener.local_addr()?.port(),
                token: secret()?,
                proof: secret()?,
            };
            // Last, because it says that the hub is ready.
            write_private(&project.join(ADDRESS), &serde_json::to_vec(&address)?)?;
            Ok((listener, address))
        };
        let (listener, address) =
            ready().map_err(|e: std::io::Error| format!("the hub can't listen: {e}"))?;
        Ok(Self {
            hub,
            address: (Ipv4Addr::LOCALHOST, address.port).into(),
            listener,
            others: None,
            project: project.into(),
            playtests: None,
            door: Arc::new(Door::new(
                Guard::Local(address),
                limits,
                tokens,
                Arc::default(),
            )),
        })
    }

    /// Also listens for agents on other machines, with TLS. Gives the address, and the fingerprint
    /// of the certificate.
    ///
    /// # Errors
    /// If no agent has a token, the certificate or the key isn't right, or the address is taken.
    pub fn let_others_in(&mut self, others: &Others) -> Result<(SocketAddr, Fingerprint), String> {
        let tokens = Tokens::of(&self.project);
        if tokens.agents()?.is_empty() {
            return Err(
                "no agent has a token, so nobody could join from another machine. Make \
                        one first: kepler hub token add <agent>"
                    .into(),
            );
        }
        let (config, fingerprint) = tls::server(&others.certificate, &others.key)?;
        let listener = TcpListener::bind(others.address);
        let bound = listener.and_then(|listener| Ok((listener.local_addr()?, listener)));
        let (address, listener) =
            bound.map_err(|e| format!("the hub can't listen on {}: {e}", others.address))?;
        let limits = self.door.limits.clone();
        // Both doors lead to the same thread.
        let turns = Arc::clone(&self.door.turns);
        let door = Door::new(Guard::Tls(config), limits, tokens, turns);
        self.others = Some((listener, Arc::new(door)));
        Ok((address, fingerprint))
    }

    /// Answers each [`Request::Look`](kepler_protocol::hub::Request::Look) with `look`, on the
    /// log as it is then.
    pub fn answer_looks(
        &mut self,
        look: impl Fn(&Past, &Question) -> Result<serde_json::Value, Refusal> + Send + 'static,
    ) {
        let project = self.project.clone();
        let looker = move |question: &Question| look(&Past::open(&project)?, question);
        self.hub.answer_looks(Box::new(looker));
    }

    /// Lets sessions with the role `player` drive characters in the games of `stage`.
    pub fn play_on(&mut self, stage: Box<dyn Stage>) {
        self.hub.play_on(stage);
    }

    /// The one for the programs of this machine.
    #[must_use]
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Answers calls until the process ends.
    ///
    /// # Errors
    /// If the machine has no thread for it.
    pub fn run(self) -> std::io::Result<()> {
        let Self {
            hub,
            listener,
            door,
            others,
            playtests,
            ..
        } = self;
        let (orders, received) = channel();
        let players = playtests.map(|playtests| Players::new(playtests, &orders));
        let owner = Owner::new(hub, door.limits.wait, players.transpose()?);
        for (listener, door) in [(listener, door)].into_iter().chain(others) {
            let watched = Arc::clone(&door);
            thread::Builder::new().spawn(move || {
                loop {
                    thread::sleep(LOOK);
                    watched.hang_up_on_withdrawn();
                }
            })?;
            let orders = orders.clone();
            thread::Builder::new().spawn(move || accept(&listener, &door, &orders))?;
        }
        drop(orders);
        // If the owner panics, the process must end with it, and so it has this thread.
        owner.run(&received);
        Ok(())
    }
}

fn accept(listener: &TcpListener, door: &Arc<Door>, orders: &Sender<Order>) {
    let strangers = Slots::new(door.limits.strangers);
    loop {
        let stranger = strangers.wait();
        let Ok((stream, from)) = listener.accept() else {
            // Usually too many open files. Some close soon.
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        let Some(guest) = door.greet(from.ip()) else {
            continue;
        };
        let (door, orders) = (Arc::clone(door), orders.clone());
        let client = move || {
            // An error means that the client is gone, or that it broke a rule. Its connection
            // closes, and that is all that it needs to know.
            let _ = serve(stream, (stranger, guest), &door, &orders);
        };
        // Without a thread for it, its connection closes too.
        let _ = thread::Builder::new().spawn(client);
    }
}

fn serve(
    stream: TcpStream,
    stranger: (Slot, Guest),
    door: &Door,
    orders: &Sender<Order>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut client = None;
    let mut badge = None;
    let mut watched = None;
    let mut line = Some(stream.try_clone()?);
    let check = |request: &Request, mut response: Response| {
        badge = door.check(request)?;
        client = door.clients.take();
        if client.is_none() {
            return Err(turn_away(StatusCode::SERVICE_UNAVAILABLE));
        }
        if let (Some(badge), Some(line)) = (&badge, line.take()) {
            let place = door.watch(badge.clone(), line);
            watched = Some(place.ok_or_else(|| turn_away(StatusCode::SERVICE_UNAVAILABLE))?);
        }
        // With the proof, an agent could play the hub for the user's programs after a crash.
        if let (None, Guard::Local(address)) = (&badge, &door.guard) {
            let proof = HeaderValue::from_str(&address.proof);
            let proof = proof.map_err(|_| turn_away(StatusCode::INTERNAL_SERVER_ERROR))?;
            response.headers_mut().insert(PROOF, proof);
        }
        Ok(response)
    };
    // The size is checked while the message comes in. The handshake has a limit of its own.
    let config = WebSocketConfig::default()
        .read_buffer_size(16 << 10)
        .max_message_size(Some(MAX_MESSAGE))
        .max_frame_size(Some(MAX_MESSAGE));
    let stream = Timed::new(stream, door.limits.handshake)?;
    let stream = match &door.guard {
        Guard::Local(_) => Line::Plain(stream),
        Guard::Tls(config) => tls::accept(stream, config)?,
    };
    let accepted = accept_hdr_with_config(stream, check, Some(config));
    let mut socket = accepted.map_err(|e| e.to_string())?;
    drop(stranger);

    let mut fresh = None;
    let ended = answer_calls(&mut socket, door, badge.as_ref(), orders, &mut fresh);
    if let Some(session) = fresh {
        orders.send(Order::Lost(session))?;
    }
    drop(watched);
    ended
}

/// Answers until the connection ends. Then `fresh` is a session that maybe nobody has the id of.
fn answer_calls(
    socket: &mut WebSocket<Line>,
    door: &Door,
    badge: Option<&Badge>,
    orders: &Sender<Order>,
    fresh: &mut Option<SessionId>,
) -> Result<(), Box<dyn std::error::Error>> {
    loop {
        socket.get_mut().allow(door.limits.idle);
        let message = socket.read();
        if let Ok(message) = &message {
            door.slow_down(badge, 1.0 + units(message.len()))?;
        }
        let is_open = match &message {
            // The library answers a ping, maybe before the client looked at the reply.
            Ok(Message::Ping(_) | Message::Pong(_)) => continue,
            Ok(_) => true,
            Err(Error::Io(e)) => e.kind() == ErrorKind::TimedOut,
            Err(Error::Protocol(ProtocolError::ResetWithoutClosingHandshake)) => false,
            // It broke a rule, so it is still there.
            Err(_) => true,
        };
        if is_open {
            *fresh = None;
        }
        let text = match message? {
            Message::Text(text) => text,
            Message::Binary(_) => return Err("the hub speaks JSON".into()),
            // The library answers a goodbye too, and then the next read fails.
            _ => continue,
        };
        let turn = door.take_turn(badge)?;
        let start = Instant::now();
        let reply = match serde_json::from_str::<Call>(&text) {
            Ok(call) => {
                let (reply, answer) = channel();
                let (done, is_done) = channel();
                let job = Job { call, reply };
                orders.send(match badge {
                    Some(badge) => Order::CallAs(badge.agent.clone(), job, done),
                    None => Order::Call(job, done),
                })?;
                // The owner says nothing, it drops `done`.
                let _ = is_done.recv();
                drop(turn);
                door.charge(badge, door.limits.work * start.elapsed().as_secs_f64());
                door.wait_for(&answer, badge)?
            }
            Err(_) => {
                // Parsing a broken call can take as long as a good one, so it counts the same.
                let reply = misunderstood(&text);
                drop(turn);
                door.charge(badge, door.limits.work * start.elapsed().as_secs_f64());
                reply?
            }
        };
        drop(text);
        // Before the reply goes out, because that can fail too.
        if let FromHub::Reply {
            result: Ok(Reply::Opened { session }),
            ..
        } = &reply
        {
            *fresh = Some(session.id.clone());
        }
        // A wait or a playtest can take minutes.
        door.check_again(badge)?;
        let reply = serde_json::to_string(&reply)?;
        door.charge(badge, units(reply.len()));
        socket.get_mut().allow(door.limits.send);
        socket.send(Message::text(reply))?;
    }
}

/// Answers a text that isn't a call. Without an id, nobody could tell what the answer is for.
fn misunderstood(text: &str) -> serde_json::Result<FromHub> {
    #[derive(Deserialize)]
    struct Id {
        id: u64,
    }
    let Id { id } = serde_json::from_str(text)?;
    Ok(FromHub::Reply {
        id,
        result: Err(Refusal {
            code: Code::BadRequest,
            message: format!("this isn't a call of version {VERSION} of the protocol"),
        }),
        inbox: vec![],
    })
}

/// What an agent pays for this many bytes.
fn units(bytes: usize) -> f64 {
    bytes as f64 / f64::from(64 << 10)
}

/// How somebody proves who they are.
enum Guard {
    /// With the secret of the file, or a token. Only on this machine.
    Local(Address),
    /// With a token over TLS.
    Tls(Arc<ServerConfig>),
}

/// Decides who gets in.
struct Door {
    guard: Guard,
    limits: Limits,
    clients: Arc<Slots>,
    tokens: Tokens,
    /// Connections of each address that didn't show a token yet.
    guests: Guests,
    addresses: Debts<IpAddr>,
    agents: Debts<AgentId>,
    /// Shared with the other door.
    turns: Arc<Turns>,
    /// The open connections of agents with a token.
    badges: Mutex<Badges>,
}

#[derive(Default)]
struct Badges {
    open: BTreeMap<u64, (Badge, TcpStream)>,
    next: u64,
}

/// How many connections each address has that didn't show a token yet.
type Guests = Arc<Mutex<BTreeMap<IpAddr, usize>>>;

/// A connection of an address that didn't show a token yet. `None` on this machine, and where
/// addresses have no limits.
struct Guest(Option<(Guests, IpAddr)>);

impl Drop for Guest {
    fn drop(&mut self) {
        let Some((guests, address)) = &self.0 else {
            return;
        };
        let mut guests = guests.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = guests.get_mut(address) {
            *count -= 1;
            if *count == 0 {
                guests.remove(address);
            }
        }
    }
}

/// Forgets a connection when it ends.
struct Watched<'a>(&'a Door, u64);

impl Drop for Watched<'_> {
    fn drop(&mut self) {
        self.0.badges().open.remove(&self.1);
    }
}

impl Door {
    fn new(guard: Guard, limits: Limits, tokens: Tokens, turns: Arc<Turns>) -> Self {
        Self {
            guard,
            clients: Slots::new(limits.clients),
            tokens,
            guests: Arc::default(),
            addresses: Debts::new(limits.address),
            agents: Debts::new(limits.agent),
            turns,
            badges: Mutex::default(),
            limits,
        }
    }

    /// Lets a connection try to prove who it is. `None` if its address has too many of them.
    fn greet(&self, address: IpAddr) -> Option<Guest> {
        if matches!(self.guard, Guard::Local(_)) || !self.limits.by_address {
            return Some(Guest(None));
        }
        let address = caller(address);
        if !self.addresses.try_pay(&address, Instant::now()) {
            return None;
        }
        let mut guests = self.guests.lock().unwrap_or_else(PoisonError::into_inner);
        let count = guests.entry(address).or_default();
        if *count >= self.limits.strangers_of_address {
            return None;
        }
        *count += 1;
        Some(Guest(Some((Arc::clone(&self.guests), address))))
    }

    /// An agent pays for what it does. Gives how long it must wait before it goes on.
    fn charge(&self, badge: Option<&Badge>, cost: f64) -> Duration {
        let Some(badge) = badge else {
            return Duration::ZERO;
        };
        let most = self.limits.wait;
        self.agents.pay(&badge.agent, cost, most, Instant::now())
    }

    /// Holds up only the connection's own thread, and no longer than the token is right.
    fn slow_down(&self, badge: Option<&Badge>, cost: f64) -> Result<(), &'static str> {
        let end = Instant::now() + self.charge(badge, cost);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            thread::sleep(left.min(LOOK));
            self.check_again(badge)?;
        }
    }

    /// Waits for the hub's answer. That can take minutes, so a withdrawn token ends it: otherwise its
    /// connection would keep its place.
    fn wait_for(
        &self,
        answer: &Receiver<FromHub>,
        badge: Option<&Badge>,
    ) -> Result<FromHub, &'static str> {
        loop {
            match answer.recv_timeout(LOOK) {
                Ok(reply) => return Ok(reply),
                Err(RecvTimeoutError::Timeout) => self.check_again(badge)?,
                Err(RecvTimeoutError::Disconnected) => return Err("the hub is gone"),
            }
        }
    }

    fn badges(&self) -> MutexGuard<'_, Badges> {
        self.badges.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `None` if the agent has too many connections.
    fn watch(&self, badge: Badge, line: TcpStream) -> Option<Watched<'_>> {
        let mut badges = self.badges();
        let same = |open: &&(Badge, TcpStream)| open.0.agent == badge.agent;
        if badges.open.values().filter(same).count() >= self.limits.clients_of_agent {
            return None;
        }
        let id = badges.next;
        badges.next += 1;
        badges.open.insert(id, (badge, line));
        Some(Watched(self, id))
    }

    /// Also ends those that wait for an answer, or say nothing. And those whose token the hub can't
    /// read any more, after a while.
    fn hang_up_on_withdrawn(&self) {
        for (badge, line) in self.badges().open.values() {
            if self.tokens.is_valid(badge).is_err() {
                // An error means that it is gone already.
                let _ = line.shutdown(Shutdown::Both);
            }
        }
    }

    /// Waits for the caller's turn. That can take long, so the token is checked after it too.
    fn take_turn(&self, badge: Option<&Badge>) -> Result<Turn<'_>, &'static str> {
        self.check_again(badge)?;
        let turn = self.turns.take(badge.map(|badge| badge.agent.clone()));
        self.check_again(badge)?;
        Ok(turn)
    }

    fn check_again(&self, badge: Option<&Badge>) -> Result<(), &'static str> {
        badge.map_or(Ok(()), |badge| self.tokens.is_valid(badge))
    }

    /// Gives the badge of an agent with a token of its own, or `None` for the user's programs.
    fn check(&self, request: &Request) -> Result<Option<Badge>, ErrorResponse> {
        let headers = request.headers();
        // Two of one kind are a trick.
        let only = |name| {
            let mut all = headers.get_all(name).iter();
            all.next().filter(|_| all.next().is_none())
        };
        // From other machines, the hub can have any name. No page knows a token.
        let is_right = match &self.guard {
            Guard::Local(address) => {
                let host = format!("{}:{}", Ipv4Addr::LOCALHOST, address.port);
                only(header::HOST).is_some_and(|found| *found == *host)
            }
            Guard::Tls(_) => true,
        };
        if !is_right || headers.contains_key(header::ORIGIN) {
            return Err(turn_away(StatusCode::FORBIDDEN));
        }
        let shown = only(header::AUTHORIZATION).and_then(|shown| shown.to_str().ok());
        let shown = shown.and_then(|shown| shown.strip_prefix("Bearer "));
        let shown = shown.ok_or_else(|| turn_away(StatusCode::UNAUTHORIZED))?;
        if let Guard::Local(address) = &self.guard
            && is_same(shown.as_bytes(), address.token.as_bytes())
        {
            return Ok(None);
        }
        let badge = self.tokens.check(shown);
        badge
            .map(Some)
            .ok_or_else(|| turn_away(StatusCode::UNAUTHORIZED))
    }
}

fn turn_away(status: StatusCode) -> ErrorResponse {
    let mut response = ErrorResponse::new(None);
    *response.status_mut() = status;
    response
}

/// Counts connections.
struct Slots {
    free: Mutex<usize>,
    freed: Condvar,
}

struct Slot(Arc<Slots>);

impl Slots {
    fn new(count: usize) -> Arc<Self> {
        Arc::new(Self {
            free: Mutex::new(count),
            freed: Condvar::new(),
        })
    }

    fn take(self: &Arc<Self>) -> Option<Slot> {
        let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        *free = free.checked_sub(1)?;
        Some(Slot(Arc::clone(self)))
    }

    fn wait(self: &Arc<Self>) -> Slot {
        let free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        let free = self.freed.wait_while(free, |free| *free == 0);
        *free.unwrap_or_else(PoisonError::into_inner) -= 1;
        Slot(Arc::clone(self))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        *self.0.free.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        self.0.freed.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn a_token_withdrawn_while_its_call_waits_for_a_turn_ends_the_call() {
        let project = std::env::temp_dir().join(format!("kepler-turn-{}", secret().unwrap()));
        let member =
            r#"{ "members": [{ "agent": "ada", "roles": ["author"], "writes": ["**"] }] }"#;
        fs::create_dir_all(project.join(".kepler")).unwrap();
        fs::write(project.join(".kepler/hub.json"), member).unwrap();
        let ada = AgentId("ada".into());
        let tokens = Tokens::of(&project);
        let token = tokens.add(&ada).unwrap();
        let badge = tokens.check(token.reveal()).unwrap();
        let address = Address {
            port: 0,
            token: String::new(),
            proof: String::new(),
        };
        let limits = Limits::default();
        let door = Door::new(
            Guard::Local(address),
            limits,
            Tokens::of(&project),
            Arc::default(),
        );

        let running = door.turns.take(None);
        thread::scope(|scope| {
            let waiting = scope.spawn(|| door.take_turn(Some(&badge)).map(drop));
            while !door.turns.has_waiting() {
                thread::yield_now();
            }
            tokens.remove(&ada).unwrap();
            drop(running);
            assert_eq!(waiting.join().unwrap(), Err("the token was withdrawn"));
        });
        fs::remove_dir_all(&project).unwrap();
    }
}
