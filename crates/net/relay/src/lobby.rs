//! A lobby joined by code, with no accounts. A player creates a match and gets a short code, such
//! as `K7-PQ2`. Others join with it, each says whether it is ready, and the creator starts once
//! all are. The start gives each the same seed, settings and peers, and a [`Room`] of the relay,
//! where each joins as the [`PeerId`] the lobby gave it. Peers that reach a hub instead use the
//! same seed and settings there.
//!
//! A code has five signs of [`ALPHABET`], which has no 0, O, 1 or I, so none can be read as
//! another. It works for [`LobbyLimits::code_for`]: then the lobby closes and the code says that
//! it expired. A code also expires once its match started, or its creator left.
//!
//! ```text
//! client → lobby  Create   C, name length u8, name, settings
//!                 Join     J, code 5 bytes, name length u8, name
//!                 Ready    Y, ready u8
//!                 Start    G
//! lobby → client  Members  M, code 5 bytes, you u32, creator u32, count u32,
//!                          then id u32, ready u8, name length u8, name for each
//!                 Refused  R, why u8
//!                 Started  G, you u32, seed u64, room u64, settings length u32, settings,
//!                          count u32, then id u32, name length u8, name for each
//! ```
//!
//! Each message goes on the ordered channel. Numbers are little-endian. Like [`Relay`](crate::Relay),
//! [`Lobby`] does no I/O and reads no clock: the caller hands it each connection and the time.
//! Codes, seeds and rooms come from the operating system's randomness, each drawn on its own, so
//! that what one player sees tells nothing of the next code or room. Tests hand it a source of
//! their own with [`Lobby::with_random`].
//!
//! A connection that was refused, or whose match started, can create or join again. One that sits
//! in no lobby for [`LobbyLimits::join_within`] is let go. A lobby that ends gives its members
//! back, but never more than [`LobbyLimits::pending`] connections sit in no lobby: those over it
//! are refused with [`LobbyRefusal::Full`] whatever they send, and let go after `join_within`,
//! which leaves them the time to read how their lobby ended. Those are bounded too: when more
//! leave, the oldest are let go first.

use crate::{Channel, Link, PeerId, Received, Room, SendError, Time, Transport};
use std::collections::BTreeMap;
use std::fmt;

/// The signs of a code: digits and capitals, without 0, O, 1 and I.
pub const ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
/// The signs of a code.
pub const CODE_LEN: usize = 5;

const CREATE: u8 = b'C';
const JOIN: u8 = b'J';
const READY: u8 = b'Y';
const START: u8 = b'G';
const MEMBERS: u8 = b'M';
const REFUSED: u8 = b'R';
const STARTED: u8 = b'G';
/// How many messages one connection may hand over in one [`Lobby::pump`].
const PER_PUMP: usize = 16;

/// The code of a lobby, shown as `K7-PQ2`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Code([u8; CODE_LEN]);

impl Code {
    /// Reads a code as a person types it: any case, with or without the dash and spaces.
    pub fn parse(text: &str) -> Result<Code, BadCode> {
        let mut signs = [0; CODE_LEN];
        let mut len = 0;
        for c in text.chars().filter(|c| *c != '-' && !c.is_whitespace()) {
            let sign = u8::try_from(c.to_ascii_uppercase()).map_err(|_| BadCode::Sign(c))?;
            if !ALPHABET.contains(&sign) {
                return Err(BadCode::Sign(c));
            }
            *signs.get_mut(len).ok_or(BadCode::Length)? = sign;
            len += 1;
        }
        if len != CODE_LEN {
            return Err(BadCode::Length);
        }
        Ok(Code(signs))
    }

    fn from_bytes(bytes: &[u8]) -> Option<Code> {
        let signs: [u8; CODE_LEN] = bytes.try_into().ok()?;
        signs
            .iter()
            .all(|sign| ALPHABET.contains(sign))
            .then_some(Code(signs))
    }

    /// The code of 25 bits of `bits`.
    fn from_bits(bits: u64) -> Code {
        let mut signs = [0; CODE_LEN];
        for (i, sign) in signs.iter_mut().enumerate() {
            *sign = ALPHABET[((bits >> (5 * i)) & 31) as usize];
        }
        Code(signs)
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = |signs: &[u8]| signs.iter().map(|s| char::from(*s)).collect::<String>();
        write!(f, "{}-{}", text(&self.0[..2]), text(&self.0[2..]))
    }
}

/// Why a typed code isn't one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadCode {
    /// Not five signs.
    Length,
    /// A sign that no code has, such as 0, O, 1 or I.
    Sign(char),
}

impl fmt::Display for BadCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BadCode::Length => write!(f, "a code has {CODE_LEN} signs, such as K7-PQ2"),
            BadCode::Sign(c) => write!(f, "no code has {c:?}: codes have no 0, O, 1 or I"),
        }
    }
}

impl std::error::Error for BadCode {}

/// Why the lobby refused, or closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LobbyRefusal {
    /// No lobby has this code.
    WrongCode,
    /// The code expired, or its match started, or its creator left.
    Expired,
    /// The lobby has [`LobbyLimits::members`] members.
    LobbyFull,
    /// The server has [`LobbyLimits::lobbies`] lobbies.
    Full,
    /// Only the creator starts.
    NotCreator,
    /// A member isn't ready.
    NotReady,
    /// A name or the settings are longer than [`LobbyLimits`] allows.
    TooLong,
    /// The connection is in a lobby already, or in none, for what it asked.
    Wrong,
}

impl LobbyRefusal {
    const ALL: [LobbyRefusal; 8] = [
        LobbyRefusal::WrongCode,
        LobbyRefusal::Expired,
        LobbyRefusal::LobbyFull,
        LobbyRefusal::Full,
        LobbyRefusal::NotCreator,
        LobbyRefusal::NotReady,
        LobbyRefusal::TooLong,
        LobbyRefusal::Wrong,
    ];

    fn code(self) -> u8 {
        self as u8 + 1
    }

    fn from_code(code: u8) -> Option<LobbyRefusal> {
        Self::ALL.get(usize::from(code.checked_sub(1)?)).copied()
    }
}

impl fmt::Display for LobbyRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            LobbyRefusal::WrongCode => "no match has this code",
            LobbyRefusal::Expired => "the code expired, or its match started or closed",
            LobbyRefusal::LobbyFull => "the match is full",
            LobbyRefusal::Full => "the server has no room for another match",
            LobbyRefusal::NotCreator => "only the player who created the match starts it",
            LobbyRefusal::NotReady => "a player isn't ready",
            LobbyRefusal::TooLong => "the name or the settings are too long",
            LobbyRefusal::Wrong => "that doesn't fit where the player stands",
        })
    }
}

impl std::error::Error for LobbyRefusal {}

/// How much the lobby allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LobbyLimits {
    pub lobbies: usize,
    pub members: usize,
    /// The most connections in no lobby. As many again, or `members` if that is more, may sit
    /// there only to read how their lobby ended: the oldest of those are let go first.
    pub pending: usize,
    /// How long a connection may sit in no lobby, in microseconds.
    pub join_within: Time,
    /// How long a code works, in microseconds. The lobby closes then, unless it started.
    pub code_for: Time,
    /// The most bytes of a name.
    pub name: usize,
    /// The most bytes of the settings.
    pub settings: usize,
}

impl LobbyLimits {
    /// 1024 lobbies of 16 members, whose codes work 10 minutes. 256 connections may sit in
    /// none for 10 seconds. Names of 32 bytes, settings of 4 KiB.
    pub const DEFAULT: LobbyLimits = LobbyLimits {
        lobbies: 1024,
        members: 16,
        pending: 256,
        join_within: 10_000_000,
        code_for: 600_000_000,
        name: 32,
        settings: 4 << 10,
    };
}

impl Default for LobbyLimits {
    fn default() -> Self {
        LobbyLimits::DEFAULT
    }
}

/// A member of a lobby.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub id: PeerId,
    pub name: String,
    pub ready: bool,
}

/// A lobby as one of its members sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub code: Code,
    pub you: PeerId,
    pub creator: PeerId,
    /// In the order of their ids.
    pub members: Vec<Member>,
}

/// What each member gets when the creator starts. Only `you` differs between them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start {
    pub you: PeerId,
    pub seed: u64,
    /// The room of the relay, where each joins as its id.
    pub room: Room,
    pub settings: Vec<u8>,
    /// Each member's id and name, in the order of their ids.
    pub peers: Vec<(PeerId, String)>,
}

struct Conn<T> {
    transport: T,
    lobby: Option<Code>,
    /// Since when it sits in no lobby.
    idle: Time,
    /// It came back from a lobby when [`LobbyLimits::pending`] connections sat in none: it may
    /// only read how its lobby ended, then it is let go.
    leaving: bool,
    /// When it left a lobby, counted in departures: members of lobbies that end in the same
    /// pump share `idle`, but not this.
    left: u64,
}

struct Open {
    created: Time,
    creator: PeerId,
    settings: Vec<u8>,
    next: PeerId,
    members: BTreeMap<PeerId, (Link, Member)>,
}

/// The lobbies of a server, on connections. See the module's documentation.
pub struct Lobby<T> {
    limits: LobbyLimits,
    random: Random,
    next: u64,
    /// The departures from lobbies so far.
    departures: u64,
    links: BTreeMap<Link, Conn<T>>,
    lobbies: BTreeMap<Code, Open>,
    /// Codes that stopped working, and since when, so that they say they expired.
    expired: BTreeMap<Code, Time>,
}

/// Where codes, seeds and rooms come from: each call gives 64 fresh bits.
type Random = Box<dyn FnMut() -> u64 + Send>;

/// 64 bits of the operating system's randomness.
#[cfg(not(target_arch = "wasm32"))]
fn os_random() -> u64 {
    // Linux, Windows and macOS give it once they booted: without it no code is safe to give.
    getrandom::u64().expect("the operating system gives randomness")
}

impl<T: Transport> Lobby<T> {
    /// Draws codes, seeds and rooms from the operating system's randomness. Not on wasm32, where
    /// a browser runs only the [`LobbyClient`]: a server there hands its own source to
    /// [`Lobby::with_random`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new(limits: LobbyLimits) -> Self {
        Lobby::with_random(limits, os_random)
    }

    /// Draws codes, seeds and rooms from `random`, such as a counter in a test. Outside tests it
    /// must be unpredictable: a player who can guess the next code joins a stranger's match.
    pub fn with_random(limits: LobbyLimits, random: impl FnMut() -> u64 + Send + 'static) -> Self {
        Lobby {
            limits,
            random: Box::new(random),
            next: 0,
            departures: 0,
            links: BTreeMap::new(),
            lobbies: BTreeMap::new(),
            expired: BTreeMap::new(),
        }
    }

    /// Takes a new connection. None, and the connection dropped, if [`LobbyLimits::pending`]
    /// connections sit in no lobby.
    pub fn add(&mut self, transport: T, now: Time) -> Option<Link> {
        if self.pending() >= self.limits.pending {
            return None;
        }
        let link = Link(self.next);
        self.next += 1;
        self.links.insert(
            link,
            Conn {
                transport,
                lobby: None,
                idle: now,
                leaving: false,
                left: 0,
            },
        );
        Some(link)
    }

    /// The connections in no lobby that may create or join one.
    pub fn pending(&self) -> usize {
        self.links
            .values()
            .filter(|c| c.lobby.is_none() && !c.leaving)
            .count()
    }

    pub fn connections(&self) -> usize {
        self.links.len()
    }

    /// The open lobbies.
    pub fn lobbies(&self) -> usize {
        self.lobbies.len()
    }

    /// Lets a connection go, and its member leave its lobby. The lobby closes if it created it.
    pub fn remove(&mut self, link: Link, now: Time) -> Option<T> {
        let conn = self.links.remove(&link)?;
        if let Some(code) = conn.lobby
            && let Some(open) = self.lobbies.get_mut(&code)
        {
            let gone = open.members.iter().find(|(_, (l, _))| *l == link);
            if let Some((&id, _)) = gone {
                open.members.remove(&id);
                if id == open.creator {
                    self.close(code, LobbyRefusal::Expired, now);
                } else {
                    self.tell_members(code);
                }
            }
        }
        Some(conn.transport)
    }

    /// Lets go each connection for which `keep` says false, such as those that closed.
    pub fn retain(&mut self, mut keep: impl FnMut(&T) -> bool, now: Time) {
        let gone: Vec<Link> = self
            .links
            .iter()
            .filter(|(_, c)| !keep(&c.transport))
            .map(|(link, _)| *link)
            .collect();
        for link in gone {
            self.remove(link, now);
        }
    }

    /// Reads what each connection sent and answers it. Closes the lobbies whose code expired,
    /// and lets go the connections that sat in none for too long.
    pub fn pump(&mut self, now: Time) {
        let old: Vec<Code> = self
            .lobbies
            .iter()
            .filter(|(_, open)| now.saturating_sub(open.created) >= self.limits.code_for)
            .map(|(code, _)| *code)
            .collect();
        for code in old {
            self.close(code, LobbyRefusal::Expired, now);
        }
        let code_for = self.limits.code_for;
        self.expired
            .retain(|_, since| now.saturating_sub(*since) < code_for);
        let idle: Vec<Link> = self
            .links
            .iter()
            .filter(|(_, c)| {
                c.lobby.is_none() && now.saturating_sub(c.idle) > self.limits.join_within
            })
            .map(|(link, _)| *link)
            .collect();
        for link in idle {
            self.remove(link, now);
        }
        let links: Vec<Link> = self.links.keys().copied().collect();
        for link in links {
            for _ in 0..PER_PUMP {
                let Some(conn) = self.links.get_mut(&link) else {
                    break;
                };
                let Some(received) = conn.transport.receive() else {
                    break;
                };
                if let Err(refusal) = self.handle(link, received, now) {
                    self.send(link, vec![REFUSED, refusal.code()]);
                }
            }
        }
    }

    fn handle(&mut self, link: Link, received: Received, now: Time) -> Result<(), LobbyRefusal> {
        let conn = self.links.get(&link).ok_or(LobbyRefusal::Wrong)?;
        if conn.leaving {
            return Err(LobbyRefusal::Full);
        }
        let lobby = conn.lobby;
        if received.channel != Channel::Ordered {
            return Err(LobbyRefusal::Wrong);
        }
        let mut read = Reader(&received.bytes);
        match (read.byte(), lobby) {
            (Some(CREATE), None) => {
                let name = self.name(&mut read)?;
                let settings = read.rest().to_vec();
                if settings.len() > self.limits.settings {
                    return Err(LobbyRefusal::TooLong);
                }
                if self.lobbies.len() >= self.limits.lobbies || self.limits.members == 0 {
                    return Err(LobbyRefusal::Full);
                }
                let code = self.fresh_code();
                let mut open = Open {
                    created: now,
                    creator: 0,
                    settings,
                    next: 1,
                    members: BTreeMap::new(),
                };
                let me = Member {
                    id: 0,
                    name,
                    ready: false,
                };
                open.members.insert(0, (link, me));
                self.lobbies.insert(code, open);
                self.seat(link, code, now);
                self.tell_members(code);
                Ok(())
            }
            (Some(JOIN), None) => {
                let code = read.take(CODE_LEN).and_then(Code::from_bytes);
                let name = self.name(&mut read)?;
                let code = code.ok_or(LobbyRefusal::WrongCode)?;
                let Some(open) = self.lobbies.get_mut(&code) else {
                    return Err(match self.expired.contains_key(&code) {
                        true => LobbyRefusal::Expired,
                        false => LobbyRefusal::WrongCode,
                    });
                };
                if open.members.len() >= self.limits.members {
                    return Err(LobbyRefusal::LobbyFull);
                }
                let id = open.next;
                open.next += 1;
                let ready = false;
                open.members.insert(id, (link, Member { id, name, ready }));
                self.seat(link, code, now);
                self.tell_members(code);
                Ok(())
            }
            (Some(READY), Some(code)) => {
                let ready = match (read.byte(), read.rest()) {
                    (Some(ready @ (0 | 1)), []) => ready == 1,
                    _ => return Err(LobbyRefusal::Wrong),
                };
                let open = self.lobbies.get_mut(&code).ok_or(LobbyRefusal::Wrong)?;
                for (l, member) in open.members.values_mut() {
                    if *l == link {
                        member.ready = ready;
                    }
                }
                self.tell_members(code);
                Ok(())
            }
            (Some(START), Some(code)) if read.rest().is_empty() => self.start(link, code, now),
            _ => Err(LobbyRefusal::Wrong),
        }
    }

    fn name(&self, read: &mut Reader) -> Result<String, LobbyRefusal> {
        let len = read.byte().ok_or(LobbyRefusal::Wrong)?;
        let name = read.take(usize::from(len)).ok_or(LobbyRefusal::Wrong)?;
        let name = String::from_utf8(name.to_vec()).map_err(|_| LobbyRefusal::Wrong)?;
        if name.len() > self.limits.name {
            return Err(LobbyRefusal::TooLong);
        }
        Ok(name)
    }

    fn start(&mut self, link: Link, code: Code, now: Time) -> Result<(), LobbyRefusal> {
        let open = self.lobbies.get(&code).ok_or(LobbyRefusal::Wrong)?;
        let creator = open.members.get(&open.creator).map(|(l, _)| *l);
        if creator != Some(link) {
            return Err(LobbyRefusal::NotCreator);
        }
        if open.members.values().any(|(_, m)| !m.ready) {
            return Err(LobbyRefusal::NotReady);
        }
        let seed = self.draw();
        let room = self.draw();
        let open = self.lobbies.remove(&code).expect("just found");
        self.expire(code, now);
        let mut tail = vec![];
        tail.extend_from_slice(&seed.to_le_bytes());
        tail.extend_from_slice(&room.to_le_bytes());
        put_bytes(&mut tail, &open.settings);
        put_count(&mut tail, open.members.len());
        for (id, (_, member)) in &open.members {
            tail.extend_from_slice(&id.to_le_bytes());
            put_name(&mut tail, &member.name);
        }
        for (id, (l, _)) in &open.members {
            let mut started = vec![STARTED];
            started.extend_from_slice(&id.to_le_bytes());
            started.extend_from_slice(&tail);
            self.send(*l, started);
            self.unseat(*l, now);
        }
        Ok(())
    }

    /// Closes a lobby and tells each member why.
    fn close(&mut self, code: Code, why: LobbyRefusal, now: Time) {
        let Some(open) = self.lobbies.remove(&code) else {
            return;
        };
        self.expire(code, now);
        for (link, _) in open.members.values() {
            self.send(*link, vec![REFUSED, why.code()]);
            self.unseat(*link, now);
        }
    }

    /// Remembers that a code stopped working. A player can't fill the memory with codes that it
    /// opens and leaves, or starts: the oldest are forgotten first.
    fn expire(&mut self, code: Code, now: Time) {
        self.expired.insert(code, now);
        while self.expired.len() > self.limits.lobbies.saturating_mul(4).max(1) {
            let oldest = self.expired.iter().min_by_key(|(_, since)| **since);
            let Some((&old, _)) = oldest else { break };
            self.expired.remove(&old);
        }
    }

    /// Gives a member of a lobby that ended back to no lobby, or lets it leave if
    /// [`LobbyLimits::pending`] connections sit there already.
    fn unseat(&mut self, link: Link, now: Time) {
        let full = self.pending() >= self.limits.pending;
        if full {
            self.make_room_to_leave();
        }
        self.departures += 1;
        if let Some(conn) = self.links.get_mut(&link) {
            conn.lobby = None;
            conn.idle = now;
            conn.leaving = full;
            conn.left = self.departures;
        }
    }

    /// Lets go the connections that left first, so that one more fits among those that
    /// leave. Otherwise a creator who starts match after match, each with a fresh guest, keeps
    /// every guest until `join_within` ends. The limit holds a whole lobby, so that each member
    /// of the lobby that ends now may read how it ended.
    fn make_room_to_leave(&mut self) {
        let most = self.limits.pending.max(self.limits.members).max(1);
        let mut leaving: Vec<(u64, Link)> = self
            .links
            .iter()
            .filter(|(_, c)| c.leaving)
            .map(|(link, c)| (c.left, *link))
            .collect();
        if leaving.len() < most {
            return;
        }
        leaving.sort_unstable();
        for (_, link) in &leaving[..=leaving.len() - most] {
            self.links.remove(link);
        }
    }

    fn seat(&mut self, link: Link, code: Code, now: Time) {
        if let Some(conn) = self.links.get_mut(&link) {
            conn.lobby = Some(code);
            conn.idle = now;
        }
    }

    /// Tells each member of a lobby who is in it and who is ready.
    fn tell_members(&mut self, code: Code) {
        let Some(open) = self.lobbies.get(&code) else {
            return;
        };
        let mut tail = vec![];
        tail.extend_from_slice(&open.creator.to_le_bytes());
        put_count(&mut tail, open.members.len());
        for (id, (_, member)) in &open.members {
            tail.extend_from_slice(&id.to_le_bytes());
            tail.push(u8::from(member.ready));
            put_name(&mut tail, &member.name);
        }
        let sends: Vec<(Link, Vec<u8>)> = open
            .members
            .iter()
            .map(|(id, (link, _))| {
                let mut bytes = vec![MEMBERS];
                bytes.extend_from_slice(&code.0);
                bytes.extend_from_slice(&id.to_le_bytes());
                bytes.extend_from_slice(&tail);
                (*link, bytes)
            })
            .collect();
        for (link, bytes) in sends {
            self.send(link, bytes);
        }
    }

    fn send(&mut self, link: Link, bytes: Vec<u8>) {
        if let Some(conn) = self.links.get_mut(&link) {
            // Only a closed connection fails, and the caller lets it go.
            let _ = conn.transport.send(Channel::Ordered, bytes);
        }
    }

    /// A code that no open lobby has, nor one that expired lately.
    fn fresh_code(&mut self) -> Code {
        loop {
            let code = Code::from_bits(self.draw());
            if !self.lobbies.contains_key(&code) && !self.expired.contains_key(&code) {
                return code;
            }
        }
    }

    /// Each draw comes straight from the source: no state of the lobby links one to the next.
    fn draw(&mut self) -> u64 {
        (self.random)()
    }
}

/// A connection to a lobby, from a player.
pub struct LobbyClient<T> {
    inner: T,
    view: Option<View>,
}

/// What the lobby said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LobbyEvent {
    /// Who is in the lobby, and who is ready, changed: see [`LobbyClient::view`].
    Changed,
    Refused(LobbyRefusal),
    /// The match started. The player is in no lobby any more.
    Started(Start),
}

impl<T: Transport> LobbyClient<T> {
    pub fn new(inner: T) -> Self {
        LobbyClient { inner, view: None }
    }

    /// Creates a match. Each member gets `settings` when it starts.
    pub fn create(&mut self, name: &str, settings: &[u8]) -> Result<(), SendError> {
        let mut bytes = vec![CREATE];
        put_name(&mut bytes, name);
        bytes.extend_from_slice(settings);
        self.inner.send(Channel::Ordered, bytes)
    }

    /// Joins the match that has this code.
    pub fn join(&mut self, code: Code, name: &str) -> Result<(), SendError> {
        let mut bytes = vec![JOIN];
        bytes.extend_from_slice(&code.0);
        put_name(&mut bytes, name);
        self.inner.send(Channel::Ordered, bytes)
    }

    pub fn ready(&mut self, ready: bool) -> Result<(), SendError> {
        self.inner
            .send(Channel::Ordered, vec![READY, u8::from(ready)])
    }

    /// Starts the match, once each member is ready. Only the creator may.
    pub fn start(&mut self) -> Result<(), SendError> {
        self.inner.send(Channel::Ordered, vec![START])
    }

    /// The lobby the player is in, once the lobby said so.
    pub fn view(&self) -> Option<&View> {
        self.view.as_ref()
    }

    /// The next thing the lobby said. Messages that a lobby of this version never sends are
    /// dropped.
    pub fn receive(&mut self) -> Option<LobbyEvent> {
        loop {
            let received = self.inner.receive()?;
            if let Some(event) = self.read(&received.bytes) {
                return Some(event);
            }
        }
    }

    pub fn get_ref(&self) -> &T {
        &self.inner
    }

    pub fn into_inner(self) -> T {
        self.inner
    }

    fn read(&mut self, bytes: &[u8]) -> Option<LobbyEvent> {
        let mut read = Reader(bytes);
        match read.byte()? {
            MEMBERS => {
                let code = Code::from_bytes(read.take(CODE_LEN)?)?;
                let you = read.u32()?;
                let creator = read.u32()?;
                let mut members = vec![];
                for _ in 0..read.u32()? {
                    let id = read.u32()?;
                    let ready = read.byte()? == 1;
                    let name = read.name()?;
                    members.push(Member { id, name, ready });
                }
                self.view = Some(View {
                    code,
                    you,
                    creator,
                    members,
                });
                Some(LobbyEvent::Changed)
            }
            REFUSED => {
                let refusal = LobbyRefusal::from_code(read.byte()?)?;
                // A refusal of a member only closes its lobby when it expired.
                if refusal == LobbyRefusal::Expired {
                    self.view = None;
                }
                Some(LobbyEvent::Refused(refusal))
            }
            STARTED => {
                let you = read.u32()?;
                let seed = read.u64()?;
                let room = read.u64()?;
                let len = usize::try_from(read.u32()?).ok()?;
                let settings = read.take(len)?.to_vec();
                let mut peers = vec![];
                for _ in 0..read.u32()? {
                    peers.push((read.u32()?, read.name()?));
                }
                self.view = None;
                Some(LobbyEvent::Started(Start {
                    you,
                    seed,
                    room,
                    settings,
                    peers,
                }))
            }
            _ => None,
        }
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        if self.0.len() < len {
            return None;
        }
        let (head, rest) = self.0.split_at(len);
        self.0 = rest;
        Some(head)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes")))
    }

    fn u64(&mut self) -> Option<u64> {
        self.take(8)
            .map(|b| u64::from_le_bytes(b.try_into().expect("8 bytes")))
    }

    fn name(&mut self) -> Option<String> {
        let len = self.byte()?;
        String::from_utf8(self.take(usize::from(len))?.to_vec()).ok()
    }

    fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.0)
    }
}

/// A name of at most 255 bytes: a longer one is cut at a char.
fn put_name(bytes: &mut Vec<u8>, name: &str) {
    let mut end = name.len().min(255);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    bytes.push(end as u8);
    bytes.extend_from_slice(&name.as_bytes()[..end]);
}

fn put_count(bytes: &mut Vec<u8>, count: usize) {
    bytes.extend_from_slice(&u32::try_from(count).unwrap_or(u32::MAX).to_le_bytes());
}

fn put_bytes(bytes: &mut Vec<u8>, payload: &[u8]) {
    put_count(bytes, payload.len());
    bytes.extend_from_slice(payload);
}
