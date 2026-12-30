//! A connection to the project's hub, for commands and tests.

use std::{
    fmt, fs,
    io::{self, ErrorKind},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    path::Path,
    time::Duration,
};

use kepler_protocol::{
    SessionId,
    hub::{Call, Entry, FromHub, Refusal, Reply, Request},
};
use tungstenite::{
    Error, HandshakeError, Message, WebSocket,
    client::{IntoClientRequest, client_with_config},
    handshake::client::Response,
    http::{HeaderValue, StatusCode, header::AUTHORIZATION},
    protocol::WebSocketConfig,
};

use crate::{
    Token,
    access::CONNECT,
    private::{ADDRESS, Address, is_same},
    server::PROOF,
    timed::Timed,
    tls::Line,
};

/// Longer than any wait: the hub answers one after a minute at most.
const ANSWER: Duration = Duration::from_secs(120);
/// Connections to a hub on another machine, if it hangs up on each before the WebSocket begins.
const TRIES: u32 = 3;
/// The hub is trusted, but a broken one must not take all the memory.
const MAX_REPLY: usize = 256 << 20;

pub struct Client {
    socket: WebSocket<Line>,
    address: SocketAddr,
    calls: u64,
}

/// What the hub said: its answer, and the caller's inbox.
pub type Answer = (Result<Reply, Refusal>, Vec<Entry>);

#[derive(Debug)]
pub enum Trouble {
    /// No hub runs for this project.
    NoHub,
    /// There is one, and this went wrong.
    Broken(String),
    /// The hub on another machine can't be reached now. It heard nothing.
    Away(String),
    /// It never lets this program in, or it isn't the right hub. It heard no request.
    Refused(String),
}

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoHub => f.write_str("no hub runs for this project"),
            Self::Broken(why) => write!(f, "the hub doesn't answer: {why}"),
            Self::Away(why) => write!(f, "can't reach the hub: {why}"),
            Self::Refused(why) => write!(f, "can't join the hub: {why}"),
        }
    }
}

pub(crate) fn broken(why: impl ToString) -> Trouble {
    Trouble::Broken(why.to_string())
}

/// Whether the hub closed the connection before it heard a request. Not an error of TLS: then it
/// spoke, and said no.
fn hung_up(e: &io::Error) -> bool {
    let closed = matches!(
        e.kind(),
        ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
    );
    closed && !e.get_ref().is_some_and(|e| e.is::<rustls::Error>())
}

/// Why a hub on another machine didn't let this program begin a WebSocket.
fn refusal(e: Error, host: &str) -> Trouble {
    match e {
        Error::Http(response) if response.status() == StatusCode::UNAUTHORIZED => {
            Trouble::Refused("it doesn't know your token. Maybe somebody withdrew it".into())
        }
        Error::Io(e) => match e.get_ref().and_then(|e| e.downcast_ref()) {
            Some(rustls::Error::InvalidCertificate(why)) => Trouble::Refused(format!(
                "this machine doesn't trust its certificate: {why}. If it signed that itself, \
                 ask the owner for the fingerprint"
            )),
            Some(rustls::Error::General(why)) => Trouble::Refused(why.clone()),
            Some(wrong) => Trouble::Refused(format!("it doesn't speak our TLS: {wrong}")),
            None => Trouble::Away(e.to_string()),
        },
        _ => Trouble::Refused(format!("what answers at {host} is no hub")),
    }
}

/// Begins a WebSocket. The inner error says what else than the limits of the hub was in the way.
fn shake(
    line: Line,
    url: &str,
    token: &str,
) -> Result<Result<(WebSocket<Line>, Response), Error>, Trouble> {
    let mut request = url.into_client_request().map_err(broken)?;
    // Not the error itself, so that no message can hold the token.
    let token = HeaderValue::from_str(&format!("Bearer {token}"));
    let mut token = token.map_err(|_| broken("the token is damaged"))?;
    token.set_sensitive(true);
    request.headers_mut().insert(AUTHORIZATION, token);
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_REPLY))
        .max_frame_size(Some(MAX_REPLY));
    match client_with_config(request, line, Some(config)) {
        Ok(connected) => Ok(Ok(connected)),
        Err(HandshakeError::Failure(Error::Http(response)))
            if response.status() == StatusCode::SERVICE_UNAVAILABLE =>
        {
            Err(broken("it has too many clients. Try again later"))
        }
        Err(HandshakeError::Failure(Error::Io(e))) if e.kind() == ErrorKind::TimedOut => {
            Err(broken("it took too long"))
        }
        Err(HandshakeError::Failure(e)) => Ok(Err(e)),
        // Only for a socket that doesn't wait.
        Err(HandshakeError::Interrupted(_)) => Err(broken("it stopped in the middle")),
    }
}

impl Client {
    /// Finds the hub of a project.
    ///
    /// # Errors
    /// If there is none, or if it has no room.
    pub fn connect(project: &Path) -> Result<Self, Trouble> {
        let known = match fs::read(project.join(ADDRESS)) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Err(Trouble::NoHub),
            Err(e) => return Err(broken(format!("{ADDRESS}: {e}"))),
            Ok(known) => known,
        };
        // Not serde's own message, which could quote a secret.
        let known: Address =
            serde_json::from_slice(&known).map_err(|_| broken(format!("{ADDRESS} is damaged")))?;
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, known.port));
        let Ok(stream) = TcpStream::connect_timeout(&address, CONNECT) else {
            // A hub that crashed leaves the file behind.
            return Err(Trouble::NoHub);
        };

        let line = Line::Plain(Timed::new(stream, CONNECT).map_err(broken)?);
        let url = format!("ws://{address}/");
        // Another program has the port of a hub that crashed, or the hub stopped just now.
        let (socket, response) = shake(line, &url, &known.token)?.map_err(|_| Trouble::NoHub)?;
        let proof = response.headers().get(PROOF);
        if !proof.is_some_and(|proof| is_same(proof.as_bytes(), known.proof.as_bytes())) {
            return Err(Trouble::NoHub);
        }
        Ok(Self {
            socket,
            address,
            calls: 0,
        })
    }

    /// Joins a hub over TLS. That proves who the hub is before it sees the token.
    ///
    /// `reach` opens a new connection. A hub that hangs up before the WebSocket begins gets a few
    /// more: over a bad network, or at one of its limits, it closes a connection now and then.
    pub(crate) fn enter(
        mut reach: impl FnMut() -> Result<(SocketAddr, Line), Trouble>,
        host: &str,
        token: &Token,
    ) -> Result<Self, Trouble> {
        let mut tries = 0;
        let (socket, address) = loop {
            tries += 1;
            let (address, line) = reach()?;
            // Nobody sent a request yet, so whatever went wrong here can be tried again.
            let shaken =
                shake(line, &format!("wss://{host}/"), token.reveal()).map_err(|e| match e {
                    Trouble::Broken(why) => Trouble::Away(why),
                    other => other,
                })?;
            match shaken {
                Ok((socket, _)) => break (socket, address),
                Err(Error::Io(e)) if tries < TRIES && hung_up(&e) => {}
                Err(e) => return Err(refusal(e, host)),
            }
        };
        Ok(Self {
            socket,
            address,
            calls: 0,
        })
    }

    #[must_use]
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Sends one request and waits for the answer.
    ///
    /// # Errors
    /// If the connection breaks. The hub may have done what the request says.
    pub fn call(
        &mut self,
        session: Option<&SessionId>,
        request: Request,
    ) -> Result<Answer, Trouble> {
        self.calls += 1;
        let call = Call {
            id: self.calls,
            session: session.cloned(),
            request,
        };
        let call = serde_json::to_string(&call).map_err(broken)?;
        self.socket.get_mut().allow(ANSWER);
        self.socket.send(Message::text(call)).map_err(broken)?;
        loop {
            let Message::Text(text) = self.socket.read().map_err(broken)? else {
                continue;
            };
            match serde_json::from_str(&text).map_err(broken)? {
                FromHub::Reply { id, result, inbox } if id == self.calls => {
                    return Ok((result, inbox));
                }
                _ => {}
            }
        }
    }

    /// Says goodbye, and returns when the hub heard it or is gone.
    ///
    /// Whoever opened a session does this once its id is safe. Without a goodbye, the hub ends a
    /// session that nobody used yet, because maybe nobody has its id.
    pub fn close(mut self) {
        self.socket.get_mut().allow(CONNECT);
        if self.socket.close(None).is_ok() {
            while self.socket.read().is_ok() {}
        }
    }
}
