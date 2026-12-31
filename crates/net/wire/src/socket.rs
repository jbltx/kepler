//! Real sockets for native programs: WebTransport through wtransport, as
//! [decision 6](../../../docs/decisions/0006-transport.md) says.
//!
//! A server binds a [`Listener`] and takes each [`Connection`] from it. A native client calls
//! [`connect`]. A connection is a [`Transport`], so [`Server`](crate::Server) and
//! [`Client`](crate::Client) use it as they use the simulator:
//!
//! - [`Channel::Datagram`] is a WebTransport datagram.
//! - [`Channel::Message`] is a unidirectional stream of its own, which ends with the message.
//!   [`Transport::send_latest`] sends one too, but at most one goes at a time on each connection,
//!   and a newer one replaces the one that waits. Those of `send` all go.
//! - [`Channel::Ordered`] is the one bidirectional stream, which the client opens. Each message
//!   on it goes after its length.
//!
//! A message on a stream may have up to 16 MiB from a server, 64 KiB from a client.
//!
//! What arrived waits for [`receive`](Transport::receive) in a queue of at most 1 MiB on a server
//! and 64 MiB on a client, which counts each message that is still arriving as one of the largest.
//! Once it is full, the streams wait: QUIC then holds the other side back. A datagram that doesn't
//! fit is dropped, as the network may drop one. If the ordered stream breaks or brings a message
//! that is too large, the connection closes.
//!
//! A server that closes on purpose, such as after a refusal, first calls
//! [`finish_ordered`](Connection::finish_ordered) and waits for
//! [`ordered_sent`](Connection::ordered_sent): dropping the connection closes it at once, and what
//! the ordered stream still held would be lost.
//!
//! tokio runs on threads of its own. No call blocks, except [`connect`], the `wait` ones, which
//! say how long, and dropping a client's connection, which waits up to 250 ms for the close to go.
//! Don't drop one inside an async runtime.

use crate::frame::{FROM_CLIENT, FROM_SERVER, Frames, Whole, frame};
use crate::{Channel, Received, SendError, Transport};
use std::fmt::Display;
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use tokio::runtime::Runtime;
use tokio::sync::mpsc as queue;
use tokio::sync::{Semaphore, oneshot, watch};
use tokio::task::JoinHandle;
use wtransport::endpoint::endpoint_side;
use wtransport::error::{ConnectingError, ConnectionError};
use wtransport::tls::Sha256Digest;
use wtransport::{ClientConfig, Endpoint, Identity, RecvStream, SendStream, ServerConfig, VarInt};

/// How long a connection lives without a word from the other side.
const IDLE: Duration = Duration::from_secs(10);
/// How often each side shows it is still there, well within [`IDLE`].
const KEEP_ALIVE: Duration = Duration::from_secs(2);
/// How long [`connect`] waits for the server.
const CONNECT: Duration = Duration::from_secs(10);
/// How many handshakes [`connect`] tries, within [`CONNECT`], when one fails on a lost frame.
const TRIES: u32 = 4;
/// The HTTP/3 error codes, RFC 9114 section 8.1, with which wtransport closes when a frame of the
/// handshake reads wrong: `H3_FRAME_UNEXPECTED`, `H3_FRAME_ERROR`, `H3_SETTINGS_ERROR` and
/// `H3_MISSING_SETTINGS`. The others, such as `H3_NO_ERROR` or `H3_EXCESSIVE_LOAD`, mean something
/// that another try doesn't mend.
const LOST_FRAME_CODES: [u64; 4] = [0x105, 0x106, 0x109, 0x10a];
/// The same, as wtransport names them when it is the side that reads. Its `H3Error` shows its code
/// only so.
const LOST_FRAME_NAMES: [&str; 4] = [
    "FrameUnexpectedError",
    "FrameError",
    "SettingsError",
    "MissingSettingsError",
];
/// How long a client's drop waits for its close to go, and how long a close waits for the
/// ordered reader to queue what came before it.
const CLOSING: Duration = Duration::from_millis(250);
/// How much of a stream one read takes.
const PIECE: usize = 16 * 1024;
/// The most bytes a server's end of a connection holds for the game: 16 of the largest messages
/// from a client, many frames of inputs.
const QUEUED_ON_SERVER: usize = 1 << 20;
/// The most bytes a client's end holds for the game: 4 of the largest messages from a server.
const QUEUED_ON_CLIENT: usize = 4 * FROM_SERVER;
// Each stream must be able to bring its largest message alone, or it would wait forever. The
// ordered stream holds a length and a piece more.
const _: () = assert!(QUEUED_ON_SERVER >= FROM_CLIENT + ENTRY + PIECE);
const _: () = assert!(QUEUED_ON_CLIENT >= FROM_SERVER + ENTRY + PIECE);
/// What each entry of the queue costs on top of its bytes, as much as the length of an ordered
/// message: an empty one must take room too, or the queue would grow without bound.
const ENTRY: usize = 4;
/// Why a connection closes when its ordered stream broke.
const BROKEN: u32 = 1;
/// Why the listener closes a connection that the game hasn't room to take.
const BUSY: u32 = 2;
/// How many connections [`Listener::bind`] holds until the game takes them.
pub const WAITING: usize = 256;
/// How many handshakes [`Listener::bind`] runs at once. It refuses each one past that.
pub const HANDSHAKES: usize = 64;
/// How long [`Listener::bind`] gives a handshake, as long as [`connect`] waits.
pub const HANDSHAKE: Duration = CONNECT;

/// What waits to go on the ordered stream.
enum Out {
    Message(Vec<u8>),
    /// The stream ends after what went before.
    Finish,
}

fn other(e: impl Display) -> io::Error {
    io::Error::other(e.to_string())
}

fn runtime() -> io::Result<Arc<Runtime>> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("kepler-wire")
        .enable_all()
        .build()
        .map(Arc::new)
}

/// A server's endpoint, which takes connections.
pub struct Listener {
    runtime: Arc<Runtime>,
    endpoint: Arc<Endpoint<endpoint_side::Server>>,
    hash: [u8; 32],
    accepted: mpsc::Receiver<wtransport::Connection>,
    accepting: JoinHandle<()>,
}

impl Listener {
    /// Listens on `address`, with a self-signed certificate made now and valid 14 days, the most a
    /// browser accepts. Clients check it by its [`certificate_hash`](Self::certificate_hash).
    /// It holds at most [`WAITING`] connections that the game hasn't taken.
    ///
    /// # Errors
    /// If the address can't be bound, or the runtime can't start.
    pub fn bind(address: SocketAddr) -> io::Result<Listener> {
        Listener::bind_waiting(address, WAITING)
    }

    /// As [`bind`](Self::bind), but holds at most `waiting` connections that the game hasn't
    /// taken with [`accept`](Self::accept). It closes each one past that at once, so that
    /// clients that come faster than the game takes them hold no memory.
    ///
    /// # Errors
    /// If the address can't be bound, or the runtime can't start.
    pub fn bind_waiting(address: SocketAddr, waiting: usize) -> io::Result<Listener> {
        Listener::bind_limited(address, waiting, HANDSHAKES, HANDSHAKE)
    }

    /// As [`bind_waiting`](Self::bind_waiting), but runs at most `handshakes` handshakes at once,
    /// [`HANDSHAKES`] there, and closes each one that takes longer than `deadline`, [`HANDSHAKE`]
    /// there. It refuses each client past that at once: clients that never finish their
    /// handshake then hold neither memory nor room for others for long.
    ///
    /// # Errors
    /// If the address can't be bound, or the runtime can't start.
    pub fn bind_limited(
        address: SocketAddr,
        waiting: usize,
        handshakes: usize,
        deadline: Duration,
    ) -> io::Result<Listener> {
        let runtime = runtime()?;
        let identity = Identity::self_signed(["localhost"]).map_err(other)?;
        let certificate = &identity.certificate_chain().as_slice()[0];
        let hash = *certificate.hash().as_ref();
        let config = ServerConfig::builder()
            .with_bind_address(address)
            .with_identity(identity)
            .keep_alive_interval(Some(KEEP_ALIVE))
            .max_idle_timeout(Some(IDLE))
            .map_err(other)?
            .build();
        let endpoint = {
            let _inside = runtime.enter();
            Arc::new(Endpoint::server(config)?)
        };
        let (accept, accepted) = mpsc::sync_channel(waiting);
        let listening = Arc::clone(&endpoint);
        let running = Arc::new(Semaphore::new(handshakes));
        let accepting = runtime.spawn(async move {
            loop {
                let incoming = listening.accept().await;
                let Ok(permit) = Arc::clone(&running).try_acquire_owned() else {
                    incoming.refuse();
                    continue;
                };
                let accept = accept.clone();
                // A slow handshake doesn't hold back the next. One that runs out of time is
                // dropped, which closes its connection.
                tokio::spawn(async move {
                    let handshake = async {
                        let request = incoming.await.ok()?;
                        request.accept().await.ok()
                    };
                    let Ok(Some(connection)) = tokio::time::timeout(deadline, handshake).await
                    else {
                        return;
                    };
                    drop(permit);
                    if let Err(mpsc::TrySendError::Full(connection)) = accept.try_send(connection) {
                        connection.close(VarInt::from_u32(BUSY), b"too many wait");
                    }
                });
            }
        });
        Ok(Listener {
            runtime,
            endpoint,
            hash,
            accepted,
            accepting,
        })
    }

    /// The SHA-256 of the certificate, which each client needs to connect.
    #[must_use]
    pub fn certificate_hash(&self) -> [u8; 32] {
        self.hash
    }

    /// The address it listens on, with the port the system chose for port 0.
    ///
    /// # Errors
    /// If the system can't say.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.endpoint.local_addr()
    }

    /// A client that connected since the last call, if any.
    pub fn accept(&mut self) -> Option<Connection> {
        let connection = self.accepted.try_recv().ok()?;
        Some(Connection::start(&self.runtime, connection, None, false))
    }

    /// Waits up to `timeout` for a client to connect.
    pub fn wait_accept(&mut self, timeout: Duration) -> Option<Connection> {
        let connection = self.accepted.recv_timeout(timeout).ok()?;
        Some(Connection::start(&self.runtime, connection, None, false))
    }
}

impl Drop for Listener {
    /// Takes no more connections. Those it gave keep going. Closing the endpoint would close them,
    /// and wtransport panics in an `accept` of a closed endpoint.
    fn drop(&mut self) {
        self.accepting.abort();
    }
}

/// Connects a native client to a server at `url`, such as `https://localhost:4433`, whose
/// certificate has the SHA-256 `certificate_hash`. Waits up to 10 s, and tries again when a
/// handshake fails on a frame that wtransport lost (see `lost_frame`).
///
/// # Errors
/// If the server can't be reached, or its certificate has another hash.
pub fn connect(url: &str, certificate_hash: [u8; 32]) -> io::Result<Connection> {
    let runtime = runtime()?;
    let config = ClientConfig::builder()
        .with_bind_default()
        .with_server_certificate_hashes([Sha256Digest::new(certificate_hash)])
        .keep_alive_interval(Some(KEEP_ALIVE))
        .max_idle_timeout(Some(IDLE))
        .map_err(other)?
        .build();
    let (endpoint, connection) = runtime.block_on(async {
        let endpoint = Endpoint::client(config)?;
        let handshakes = async {
            let mut tries = 1;
            loop {
                match endpoint.connect(url).await {
                    Err(e) if tries < TRIES && lost_frame(&e) => tries += 1,
                    connected => return connected,
                }
            }
        };
        let connection = tokio::time::timeout(CONNECT, handshakes)
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "no answer from the server"))?
            .map_err(other)?;
        io::Result::Ok((endpoint, connection))
    })?;
    Ok(Connection::start(
        &runtime,
        connection,
        Some(endpoint),
        true,
    ))
}

/// Whether a handshake failed on a frame that wtransport 0.7 lost, so that another try may pass.
///
/// Its driver reads a frame inside a `select!` that it makes again on each event, which drops a
/// read half done. A SETTINGS frame that arrives in pieces then loses its first bytes, and the
/// rest reads as frames that don't belong there: the side that reads closes the connection with
/// an HTTP/3 error, such as `H3_FRAME_UNEXPECTED`. Only the handshake has such frames.
fn lost_frame(error: &ConnectingError) -> bool {
    match error {
        ConnectingError::ConnectionError(ConnectionError::ApplicationClosed(close)) => {
            LOST_FRAME_CODES.contains(&close.code().into_inner())
        }
        ConnectingError::ConnectionError(ConnectionError::LocalH3Error(error)) => {
            LOST_FRAME_NAMES.contains(&error.to_string().as_str())
        }
        _ => false,
    }
}

/// One end of a connection over real sockets. Dropping it closes the connection.
pub struct Connection {
    connection: wtransport::Connection,
    incoming: mpsc::Receiver<Received>,
    /// What [`wait`](Connection::wait) saw arrive.
    next: Option<Received>,
    ordered: queue::UnboundedSender<Out>,
    /// Set once the ordered stream sends nothing more: the other side acknowledged all of it after
    /// [`finish_ordered`](Connection::finish_ordered), or it can't send.
    ordered_sent: Arc<AtomicBool>,
    /// Room in the queue for the game, in bytes. A reader takes it before a message goes in,
    /// [`receive`](Transport::receive) gives it back.
    room: Arc<Semaphore>,
    /// The most bytes the queue holds.
    most_queued: usize,
    closed: Arc<AtomicBool>,
    /// The most bytes of a message the other side reads.
    most_out: usize,
    /// The newest message of [`send_latest`](Transport::send_latest) that waits to go on a
    /// stream, which a newer one replaces.
    snapshot: Arc<Mutex<Option<Vec<u8>>>>,
    /// Wakes the task that sends [`snapshot`](Connection::snapshot). It ends once this drops.
    snapshot_ready: watch::Sender<()>,
    /// Messages on streams of their own that are still going.
    sending: Arc<AtomicUsize>,
    /// Bytes of ordered messages and messages on streams of their own that aren't written yet.
    unsent: Arc<AtomicUsize>,
    /// A client's own endpoint, which a server's connections share.
    endpoint: Option<Endpoint<endpoint_side::Client>>,
    // Last, so that the runtime stops after the connection closed.
    runtime: Arc<Runtime>,
}

impl Connection {
    fn start(
        runtime: &Arc<Runtime>,
        connection: wtransport::Connection,
        endpoint: Option<Endpoint<endpoint_side::Client>>,
        client: bool,
    ) -> Connection {
        // What each side may send is what the other reads.
        let (most_in, most_out, most_queued) = if client {
            (FROM_SERVER, FROM_CLIENT, QUEUED_ON_CLIENT)
        } else {
            (FROM_CLIENT, FROM_SERVER, QUEUED_ON_SERVER)
        };
        let room = Arc::new(Semaphore::new(most_queued));
        let (arrive, incoming) = mpsc::channel();
        let (ordered, to_send) = queue::unbounded_channel();
        let unsent = Arc::new(AtomicUsize::new(0));

        let datagrams = connection.clone();
        let to_game = arrive.clone();
        let datagram_room = Arc::clone(&room);
        runtime.spawn(async move {
            while let Ok(datagram) = datagrams.receive_datagram().await {
                // A full queue drops it, as a lost one.
                let Some(()) = take_now(&datagram_room, cost(&datagram.payload())) else {
                    continue;
                };
                let bytes = datagram.payload().to_vec();
                let received = Received {
                    channel: Channel::Datagram,
                    bytes,
                };
                // Ends once the game left.
                to_game.send(received).ok()?;
            }
            Some(())
        });

        let streams = connection.clone();
        let to_game = arrive.clone();
        let stream_room = Arc::clone(&room);
        runtime.spawn(async move {
            while let Ok(stream) = streams.accept_uni().await {
                let to_game = to_game.clone();
                let room = Arc::clone(&stream_room);
                // Each on its own, so that a loss delays only the messages that wait for room.
                tokio::spawn(async move {
                    // Room for the largest message, taken before reading: the stream then
                    // always finishes, and the bytes it holds are counted.
                    // None once the game left: nothing would read the message.
                    let Some(()) = take(&room, most_in + ENTRY).await else {
                        return;
                    };
                    let whole = read_whole(stream, most_in).await;
                    room.add_permits(most_in + ENTRY - whole.as_deref().map_or(0, cost));
                    if let Some(bytes) = whole {
                        let received = Received {
                            channel: Channel::Message,
                            bytes,
                        };
                        let _ = to_game.send(received);
                    }
                });
            }
        });

        let sending = Arc::new(AtomicUsize::new(0));
        let snapshot = Arc::new(Mutex::new(None));
        let (snapshot_ready, ready) = watch::channel(());
        let opener = connection.clone();
        runtime.spawn(send_latest(
            Arc::clone(&snapshot),
            ready,
            Arc::clone(&sending),
            move || open(opener.clone()),
            write_whole,
        ));

        // Dropped once the ordered stream is read to its end, or can't be.
        let (reading, read) = oneshot::channel::<()>();

        let ordered_sent = Arc::new(AtomicBool::new(false));
        let sent = Arc::clone(&ordered_sent);

        let closed = Arc::new(AtomicBool::new(false));
        let watched = connection.clone();
        let closing = Arc::clone(&closed);
        let cut = Arc::clone(&ordered_sent);
        runtime.spawn(async move {
            watched.closed().await;
            // The writer may wait for the game's next message, and would never see the close.
            cut.store(true, Ordering::Release);
            // What arrived before the close goes to the game first, so that a game that sees the
            // close has seen it all. Bounded, as a full queue holds the reader back.
            let _ = tokio::time::timeout(CLOSING, read).await;
            closing.store(true, Ordering::Release);
        });

        let stream = connection.clone();
        let ordered_room = Arc::clone(&room);
        let ordered_unsent = Arc::clone(&unsent);
        runtime.spawn(async move {
            let pair = if client {
                open_bi(&stream).await
            } else {
                stream.accept_bi().await.ok()
            };
            // Nothing once the connection closed, which only a race shows.
            if let Some((send, receive)) = pair {
                let breaks = stream.clone();
                tokio::spawn(async move {
                    let _reading = reading;
                    if read_ordered(receive, arrive, most_in, &ordered_room)
                        .await
                        .is_err()
                    {
                        // Nothing after it can be read, and the other side would wait for it.
                        breaks.close(VarInt::from_u32(BROKEN), b"the ordered stream broke");
                    }
                });
                let _ = write_ordered(send, to_send, &ordered_unsent).await;
            }
            sent.store(true, Ordering::Release);
        });

        Connection {
            connection,
            incoming,
            next: None,
            ordered,
            ordered_sent,
            room,
            most_queued,
            closed,
            most_out,
            snapshot,
            snapshot_ready,
            sending,
            unsent,
            endpoint,
            runtime: Arc::clone(runtime),
        }
    }

    /// Waits up to `timeout` for something to arrive, which [`receive`](Transport::receive) then
    /// gives. False if nothing came, or the connection closed.
    pub fn wait(&mut self, timeout: Duration) -> bool {
        if self.next.is_none() {
            self.next = self.incoming.recv_timeout(timeout).ok();
        }
        self.next.is_some()
    }

    /// The bytes that wait for [`receive`](Transport::receive), 4 more for each message, with the
    /// room taken by messages still arriving. At most 1 MiB on a server's end and 64 MiB on a client's.
    #[must_use]
    pub fn queued(&self) -> usize {
        self.most_queued - self.room.available_permits()
    }

    /// The messages on streams of their own that are still going out: each one that must arrive,
    /// and at most one snapshot.
    #[must_use]
    pub fn sending(&self) -> usize {
        self.sending.load(Ordering::Acquire)
    }

    /// The bytes of ordered messages and of messages on streams of their own that wait to be
    /// written, because the other side reads slower than this one sends. They stay once the
    /// connection closed.
    #[must_use]
    pub fn unsent(&self) -> usize {
        self.unsent.load(Ordering::Acquire)
    }

    /// Whether the connection closed, from either side or because the other went quiet. Once it
    /// says so, what the ordered stream brought before the close is queued. So ask it before
    /// [`receive`](Transport::receive), not after: a close between the two would hide a message
    /// that the next receive would still give.
    ///
    /// Only within 250 ms of the close, though: a full queue holds the reader back, and it says
    /// closed after that time even if the reader still waits for room. A message may then come
    /// later, once a receive makes room, or never, if the connection is dropped first. A game
    /// that receives each tick drains the queue well within that time.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// Ends the ordered stream after what was sent on it: what is sent on it later is dropped.
    /// [`ordered_sent`](Connection::ordered_sent) says when the other side has it all.
    pub fn finish_ordered(&self) {
        let _ = self.ordered.send(Out::Finish);
    }

    /// Whether the ordered stream sends nothing more: after
    /// [`finish_ordered`](Connection::finish_ordered), once the other side acknowledged all of it,
    /// or as soon as it can't send, such as when the connection closed. Only then does dropping
    /// the connection lose nothing of it.
    #[must_use]
    pub fn ordered_sent(&self) -> bool {
        self.ordered_sent.load(Ordering::Acquire)
    }

    /// The other side's address.
    #[must_use]
    pub fn remote_address(&self) -> SocketAddr {
        self.connection.remote_address()
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.connection.close(VarInt::from_u32(0), b"");
        // Readers that wait for room in a full queue would wait forever, on a runtime that a
        // server's connections share, and keep their streams.
        self.room.close();
        // A client's runtime stops with it: first let the close reach the server, which would
        // otherwise wait for the idle timeout.
        if let Some(endpoint) = &self.endpoint {
            let idle = async { tokio::time::timeout(CLOSING, endpoint.wait_idle()).await };
            let _ = self.runtime.block_on(idle);
        }
    }
}

impl Transport for Connection {
    /// What the connection takes now, which grows as QUIC learns the path. 0 if the other side
    /// takes no datagrams, so that everything goes on streams.
    fn max_datagram(&self) -> usize {
        self.connection.max_datagram_size().unwrap_or(0)
    }

    /// Once the connection closed, sending drops the bytes as a lost datagram would be dropped:
    /// [`is_closed`](Connection::is_closed) says so.
    fn send(&mut self, channel: Channel, bytes: Vec<u8>) -> Result<(), SendError> {
        let max = match channel {
            Channel::Datagram => self.max_datagram(),
            Channel::Message | Channel::Ordered => self.most_out,
        };
        if bytes.len() > max {
            return Err(SendError::TooLarge {
                len: bytes.len(),
                max,
            });
        }
        match channel {
            Channel::Datagram => {
                let _ = self.connection.send_datagram(bytes);
            }
            Channel::Message => {
                let sending = Arc::clone(&self.sending);
                sending.fetch_add(1, Ordering::AcqRel);
                let unsent = Arc::clone(&self.unsent);
                let len = bytes.len();
                unsent.fetch_add(len, Ordering::AcqRel);
                let connection = self.connection.clone();
                self.runtime.spawn(async move {
                    if send_alone(connection, bytes).await.is_some() {
                        unsent.fetch_sub(len, Ordering::AcqRel);
                    }
                    sending.fetch_sub(1, Ordering::AcqRel);
                });
            }
            Channel::Ordered => {
                // Counted before the writer can take it, so that the count never goes below 0.
                let len = bytes.len();
                self.unsent.fetch_add(len, Ordering::AcqRel);
                if self.ordered.send(Out::Message(bytes)).is_err() {
                    self.unsent.fetch_sub(len, Ordering::AcqRel);
                }
            }
        }
        Ok(())
    }

    /// A task of its own for each would pile up behind a slow peer, and wake each other, while
    /// the old ones are worth nothing. So one task sends them, one at a time.
    fn send_latest(&mut self, bytes: Vec<u8>) -> Result<(), SendError> {
        if bytes.len() > self.most_out {
            return Err(SendError::TooLarge {
                len: bytes.len(),
                max: self.most_out,
            });
        }
        *self.snapshot.lock().expect("never poisoned") = Some(bytes);
        self.snapshot_ready.send_replace(());
        Ok(())
    }

    fn receive(&mut self) -> Option<Received> {
        let received = self.next.take().or_else(|| self.incoming.try_recv().ok())?;
        self.room.add_permits(cost(&received.bytes));
        Some(received)
    }
}

/// The room a message takes in the queue.
fn cost(bytes: &[u8]) -> usize {
    bytes.len() + ENTRY
}

/// Sends a message on a stream of its own. Nothing if the connection closed.
async fn send_alone(connection: wtransport::Connection, bytes: Vec<u8>) -> Option<()> {
    write_whole(open(connection).await?, bytes).await
}

/// The ordered stream, from the client's side. Nothing if the connection closed.
async fn open_bi(connection: &wtransport::Connection) -> Option<(SendStream, RecvStream)> {
    connection.open_bi().await.ok()?.await.ok()
}

/// A new unidirectional stream, once the peer allows one more. Nothing if the connection closed.
async fn open(connection: wtransport::Connection) -> Option<SendStream> {
    connection.open_uni().await.ok()?.await.ok()
}

/// Writes the message and ends the stream, once the peer acknowledged every byte.
async fn write_whole(mut stream: SendStream, bytes: Vec<u8>) -> Option<()> {
    stream.write_all(&bytes).await.ok()?;
    stream.finish().await.ok()
}

/// Sends the newest snapshot that waits, one at a time, until the sender of `ready` drops.
///
/// It opens the stream before it takes the snapshot: while the peer allows no more streams, a
/// newer snapshot still replaces the one that waits.
async fn send_latest<S, O, W>(
    snapshot: Arc<Mutex<Option<Vec<u8>>>>,
    mut ready: watch::Receiver<()>,
    sending: Arc<AtomicUsize>,
    mut open: impl FnMut() -> O,
    mut write: impl FnMut(S, Vec<u8>) -> W,
) where
    O: Future<Output = Option<S>>,
    W: Future<Output = Option<()>>,
{
    while ready.changed().await.is_ok() {
        // Only this task takes from the slot, so a snapshot seen here is still there below.
        if snapshot.lock().expect("never poisoned").is_none() {
            continue;
        }
        sending.fetch_add(1, Ordering::AcqRel);
        if let Some(stream) = open().await {
            let bytes = snapshot.lock().expect("never poisoned").take();
            if let Some(bytes) = bytes {
                let _ = write(stream, bytes).await;
            }
        }
        sending.fetch_sub(1, Ordering::AcqRel);
    }
}

/// A message on a stream of its own, or nothing if it is too large or the stream broke.
async fn read_whole(mut stream: RecvStream, most: usize) -> Option<Vec<u8>> {
    let mut whole = Whole::new(most);
    let mut piece = vec![0; PIECE];
    loop {
        match stream.read(&mut piece).await {
            Ok(Some(n)) => {
                if !whole.push(&piece[..n]) {
                    stream.stop(VarInt::from_u32(0));
                    return None;
                }
            }
            Ok(None) => return Some(whole.into_bytes()),
            Err(_) => return None,
        }
    }
}

/// Takes `bytes` of room in the queue, and keeps them until the game takes the message. None once
/// the [`Connection`] dropped: its room closes, so that the readers that wait for it end.
async fn take(room: &Semaphore, bytes: usize) -> Option<()> {
    let bytes = u32::try_from(bytes).expect("at most the queue's room");
    room.acquire_many(bytes).await.ok()?.forget();
    Some(())
}

/// [`take`] if there is room now.
fn take_now(room: &Semaphore, bytes: usize) -> Option<()> {
    let permit = room.try_acquire_many(u32::try_from(bytes).ok()?).ok()?;
    permit.forget();
    Some(())
}

/// The broken ordered stream: reset, or a message too large.
struct Broken;

/// Reads the ordered stream until it ends, and says if it broke.
async fn read_ordered(
    mut stream: RecvStream,
    to_game: mpsc::Sender<Received>,
    most: usize,
    room: &Semaphore,
) -> Result<(), Broken> {
    let mut frames = Frames::new(most);
    let mut piece = vec![0; PIECE];
    let mut left = false;
    while !left {
        // The game left.
        let Some(()) = take(room, PIECE).await else {
            break;
        };
        let n = match stream.read(&mut piece).await {
            Ok(Some(n)) => n,
            Ok(None) => {
                room.add_permits(PIECE);
                break;
            }
            Err(_) => return Err(Broken),
        };
        room.add_permits(PIECE - n);
        let messages = frames.push(&piece[..n]).map_err(|_| Broken)?;
        // Each message keeps the room of its bytes and of its length, its cost. A message not
        // yet whole keeps the room of what arrived of it.
        // Once the game left, nothing reads the rest.
        left = messages.into_iter().any(|bytes| {
            let received = Received {
                channel: Channel::Ordered,
                bytes,
            };
            to_game.send(received).is_err()
        });
    }
    Ok(())
}

/// Writes what the game sends on the ordered stream, until it finishes, breaks or the connection
/// drops. Finishing waits until the other side acknowledged every byte. Nothing once the connection
/// closed.
async fn write_ordered(
    mut stream: SendStream,
    mut to_send: queue::UnboundedReceiver<Out>,
    unsent: &AtomicUsize,
) -> Option<()> {
    while let Some(out) = to_send.recv().await {
        match out {
            Out::Message(bytes) => {
                stream.write_all(&frame(&bytes)).await.ok()?;
                unsent.fetch_sub(bytes.len(), Ordering::AcqRel);
            }
            Out::Finish => return stream.finish().await.ok(),
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use tokio::sync::oneshot;

    /// A reader that waits for room ends once the room closes.
    #[test]
    fn a_reader_that_waits_for_room_ends_when_it_closes() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let room = Arc::new(Semaphore::new(1));
            let waiting = Arc::clone(&room);
            let reader = tokio::spawn(async move { take(&waiting, 2).await });
            tokio::task::yield_now().await;
            assert!(!reader.is_finished());
            room.close();
            assert_eq!(reader.await.unwrap(), None);
            assert_eq!(take(&room, 1).await, None);
        });
    }

    /// A server's connection whose queue is full has readers that wait for room. Once it drops,
    /// they end with its other tasks, and don't keep their streams on the listener's runtime.
    #[test]
    fn readers_that_wait_for_room_end_with_their_connection() {
        const EACH: usize = 60_000;
        let deadline = Duration::from_secs(60);
        let mut listener = Listener::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let url = format!(
            "https://127.0.0.1:{}",
            listener.local_addr().unwrap().port()
        );
        let runtime = Arc::clone(&listener.runtime);
        let tasks = || runtime.metrics().num_alive_tasks();
        let before = tasks();
        let mut client = connect(&url, listener.certificate_hash()).unwrap();
        let server = listener.wait_accept(deadline).unwrap();
        // About 4.8 MiB, while the server's game takes nothing: some readers wait for room.
        for _ in 0..40 {
            client.send(Channel::Message, vec![1; EACH]).unwrap();
            client.send(Channel::Ordered, vec![2; EACH]).unwrap();
        }
        let start = Instant::now();
        // Less room than a message on a stream of its own takes before it is read.
        while server.queued() <= QUEUED_ON_SERVER - (FROM_CLIENT + ENTRY) {
            assert!(start.elapsed() < deadline, "the queue never filled");
        }
        assert!(tasks() > before);
        let room = Arc::clone(&server.room);
        drop(server);
        assert!(room.is_closed(), "readers would wait for room forever");
        let start = Instant::now();
        while tasks() > before {
            assert!(
                start.elapsed() < deadline,
                "{} tasks of the dropped connection still run",
                tasks() - before
            );
        }
        drop(client);
    }

    /// While the peer allows no stream, a newer snapshot replaces the one that waits for it.
    #[test]
    fn a_snapshot_that_waits_for_a_stream_is_replaced() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let snapshot = Arc::new(Mutex::new(None));
            let (ready, waiting) = watch::channel(());
            let sending = Arc::new(AtomicUsize::new(0));
            // No stream until the test adds a permit, as a peer whose streams are all in use.
            let streams = Arc::new(Semaphore::new(0));
            let (opening, opened) = oneshot::channel();
            let mut opening = Some(opening);
            let sent = Arc::new(Mutex::new(vec![]));
            let open = {
                let streams = Arc::clone(&streams);
                move || {
                    if let Some(opening) = opening.take() {
                        let _ = opening.send(());
                    }
                    let streams = Arc::clone(&streams);
                    async move { streams.acquire_owned().await.ok() }
                }
            };
            let write = {
                let sent = Arc::clone(&sent);
                move |_stream, bytes| {
                    sent.lock().unwrap().push(bytes);
                    async { Some(()) }
                }
            };
            let task = tokio::spawn(send_latest(
                Arc::clone(&snapshot),
                waiting,
                Arc::clone(&sending),
                open,
                write,
            ));

            *snapshot.lock().unwrap() = Some(b"older".to_vec());
            ready.send_replace(());
            opened.await.unwrap();
            assert_eq!(sending.load(Ordering::Acquire), 1);
            *snapshot.lock().unwrap() = Some(b"newer".to_vec());
            ready.send_replace(());
            streams.add_permits(1);
            drop(ready);
            task.await.unwrap();

            assert_eq!(*sent.lock().unwrap(), [b"newer".to_vec()]);
            assert_eq!(sending.load(Ordering::Acquire), 0);
        });
    }

    /// A stream that doesn't open sends nothing and no longer counts as going out. The next
    /// snapshot still goes.
    #[test]
    fn a_snapshot_without_a_stream_is_not_sent() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let snapshot = Arc::new(Mutex::new(None));
            let (ready, waiting) = watch::channel(());
            let sending = Arc::new(AtomicUsize::new(0));
            let (failing, failed) = oneshot::channel();
            let mut failing = Some(failing);
            // The first stream doesn't open, as on a connection that closes, then the next does.
            let open = move || {
                let stream = match failing.take() {
                    Some(failing) => {
                        let _ = failing.send(());
                        None
                    }
                    None => Some(()),
                };
                async move { stream }
            };
            let sent = Arc::new(Mutex::new(vec![]));
            let write = {
                let sent = Arc::clone(&sent);
                move |(), bytes| {
                    sent.lock().unwrap().push(bytes);
                    async { Some(()) }
                }
            };
            let task = tokio::spawn(send_latest(
                Arc::clone(&snapshot),
                waiting,
                Arc::clone(&sending),
                open,
                write,
            ));

            *snapshot.lock().unwrap() = Some(b"older".to_vec());
            ready.send_replace(());
            failed.await.unwrap();
            assert!(sent.lock().unwrap().is_empty());
            *snapshot.lock().unwrap() = Some(b"newer".to_vec());
            ready.send_replace(());
            drop(ready);
            task.await.unwrap();

            assert_eq!(*sent.lock().unwrap(), [b"newer".to_vec()]);
            assert_eq!(sending.load(Ordering::Acquire), 0);
        });
    }
}
