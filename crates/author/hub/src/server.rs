//! The hub on this machine's own network address, for the programs of one user.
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
//! **Lost clients.** The id of a session is its key. If the client that opened one breaks off without
//! a goodbye, which is WebSocket's close message, maybe nobody has the key. So the session ends,
//! unless somebody called with it by then. Any other session outlives its connections.
//!
//! **Slow clients.** Each connection has its own thread, and each step has a time limit. The hub
//! itself is on the [owner](crate::owner)'s thread, which never waits for one of them.

use std::{
    collections::BTreeMap,
    io::ErrorKind,
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    path::Path,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        mpsc::{Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

use kepler_protocol::{
    SessionId, VERSION,
    hub::{Call, Code, FromHub, Refusal, Reply},
};
use serde::Deserialize;
use tungstenite::{
    Error, Message, WebSocket, accept_hdr_with_config,
    error::ProtocolError,
    handshake::server::{ErrorResponse, Request, Response},
    http::{HeaderValue, StatusCode, header},
    protocol::WebSocketConfig,
};

use crate::{
    Client, Config, Folder, Hub, Playtests,
    machine::Machine,
    owner::{Job, Order, Owner},
    players::Players,
    private::{ADDRESS, Address, is_same, secret, write_private},
    timed::Timed,
    tokens::{Badge, Tokens},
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
    listener: TcpListener,
    door: Arc<Door>,
    playtests: Option<Playtests>,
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
        let clients = Slots::new(limits.clients);
        Ok(Self {
            hub,
            listener,
            playtests: None,
            door: Arc::new(Door {
                address,
                limits,
                clients,
                tokens,
                badges: Mutex::default(),
            }),
        })
    }

    #[must_use]
    pub fn address(&self) -> SocketAddr {
        (Ipv4Addr::LOCALHOST, self.door.address.port).into()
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
            playtests,
        } = self;
        let (orders, received) = channel();
        let players = playtests.map(|playtests| Players::new(playtests, &orders));
        let owner = Owner::new(hub, door.limits.wait, players.transpose()?);
        let watched = Arc::clone(&door);
        thread::Builder::new().spawn(move || {
            loop {
                thread::sleep(LOOK);
                watched.hang_up_on_withdrawn();
            }
        })?;
        thread::Builder::new().spawn(move || accept(&listener, &door, &orders))?;
        // If the owner panics, the process must end with it, and so it has this thread.
        owner.run(&received);
        Ok(())
    }
}

fn accept(listener: &TcpListener, door: &Arc<Door>, orders: &Sender<Order>) {
    let strangers = Slots::new(door.limits.strangers);
    loop {
        let stranger = strangers.wait();
        let Ok((stream, _)) = listener.accept() else {
            // Usually too many open files. Some close soon.
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        let (door, orders) = (Arc::clone(door), orders.clone());
        let client = move || {
            // An error means that the client is gone, or that it broke a rule. Its connection
            // closes, and that is all that it needs to know.
            let _ = serve(stream, stranger, &door, &orders);
        };
        // Without a thread for it, its connection closes too.
        let _ = thread::Builder::new().spawn(client);
    }
}

fn serve(
    stream: TcpStream,
    stranger: Slot,
    door: &Door,
    orders: &Sender<Order>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut client = None;
    let mut badge = None;
    let line = stream.try_clone()?;
    let check = |request: &Request, mut response: Response| {
        badge = door.check(request)?;
        client = door.clients.take();
        if client.is_none() {
            return Err(turn_away(StatusCode::SERVICE_UNAVAILABLE));
        }
        // With the proof, an agent could play the hub for the user's programs after a crash.
        if badge.is_none() {
            let proof = HeaderValue::from_str(&door.address.proof);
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
    let accepted = accept_hdr_with_config(stream, check, Some(config));
    let mut socket = accepted.map_err(|e| e.to_string())?;
    drop(stranger);
    // Until this function ends.
    let _watched = badge.clone().map(|badge| door.watch(badge, line));

    let mut fresh = None;
    let ended = answer_calls(&mut socket, door, badge.as_ref(), orders, &mut fresh);
    if let Some(session) = fresh {
        orders.send(Order::Lost(session))?;
    }
    ended
}

/// Answers until the connection ends. Then `fresh` is a session that maybe nobody has the id of.
fn answer_calls(
    socket: &mut WebSocket<Timed>,
    door: &Door,
    badge: Option<&Badge>,
    orders: &Sender<Order>,
    fresh: &mut Option<SessionId>,
) -> Result<(), Box<dyn std::error::Error>> {
    loop {
        socket.get_mut().allow(door.limits.idle);
        let message = socket.read();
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
        door.check_again(badge)?;
        let reply = match serde_json::from_str::<Call>(&text) {
            Ok(call) => {
                let (reply, answer) = channel();
                let job = Job { call, reply };
                orders.send(match badge {
                    Some(badge) => Order::CallAs(badge.agent.clone(), job),
                    None => Order::Call(job),
                })?;
                answer.recv()?
            }
            Err(_) => misunderstood(&text)?,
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
        socket.get_mut().allow(door.limits.send);
        socket.send(Message::text(serde_json::to_string(&reply)?))?;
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

/// Decides who gets in.
struct Door {
    address: Address,
    limits: Limits,
    clients: Arc<Slots>,
    tokens: Tokens,
    /// The open connections of agents with a token.
    badges: Mutex<Badges>,
}

#[derive(Default)]
struct Badges {
    open: BTreeMap<u64, (Badge, TcpStream)>,
    next: u64,
}

/// Forgets a connection when it ends.
struct Watched<'a>(&'a Door, u64);

impl Drop for Watched<'_> {
    fn drop(&mut self) {
        self.0.badges().open.remove(&self.1);
    }
}

impl Door {
    fn badges(&self) -> MutexGuard<'_, Badges> {
        self.badges.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn watch(&self, badge: Badge, line: TcpStream) -> Watched<'_> {
        let mut badges = self.badges();
        let id = badges.next;
        badges.next += 1;
        badges.open.insert(id, (badge, line));
        Watched(self, id)
    }

    /// Also ends those that wait for an answer, or say nothing.
    fn hang_up_on_withdrawn(&self) {
        for (badge, line) in self.badges().open.values() {
            if !self.tokens.is_valid(badge) {
                // An error means that it is gone already.
                let _ = line.shutdown(Shutdown::Both);
            }
        }
    }

    fn check_again(&self, badge: Option<&Badge>) -> Result<(), &'static str> {
        match badge {
            Some(badge) if !self.tokens.is_valid(badge) => Err("the token was withdrawn"),
            _ => Ok(()),
        }
    }

    /// Gives the badge of an agent with a token of its own, or `None` for the user's programs.
    fn check(&self, request: &Request) -> Result<Option<Badge>, ErrorResponse> {
        let headers = request.headers();
        // Two of one kind are a trick.
        let only = |name| {
            let mut all = headers.get_all(name).iter();
            all.next().filter(|_| all.next().is_none())
        };
        let host = format!("{}:{}", Ipv4Addr::LOCALHOST, self.address.port);
        let is_here = only(header::HOST).is_some_and(|found| *found == *host);
        if !is_here || headers.contains_key(header::ORIGIN) {
            return Err(turn_away(StatusCode::FORBIDDEN));
        }
        let shown = only(header::AUTHORIZATION).and_then(|shown| shown.to_str().ok());
        let shown = shown.and_then(|shown| shown.strip_prefix("Bearer "));
        let shown = shown.ok_or_else(|| turn_away(StatusCode::UNAUTHORIZED))?;
        if is_same(shown.as_bytes(), self.address.token.as_bytes()) {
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
