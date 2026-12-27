//! A connection to the project's hub, for commands and tests.

use std::{
    fmt, fs,
    io::ErrorKind,
    net::{Ipv4Addr, SocketAddr, TcpStream},
    path::Path,
    time::Duration,
};

use kepler_protocol::{
    SessionId,
    hub::{Call, Entry, FromHub, Refusal, Reply, Request},
};
use tungstenite::{
    HandshakeError, Message, WebSocket,
    client::{IntoClientRequest, client_with_config},
    http::{HeaderValue, StatusCode, header::AUTHORIZATION},
    protocol::WebSocketConfig,
};

use crate::{
    private::{ADDRESS, Address, is_same},
    server::PROOF,
    timed::Timed,
};

const CONNECT: Duration = Duration::from_secs(10);
/// Longer than any wait: the hub answers one after a minute at most.
const ANSWER: Duration = Duration::from_secs(120);
/// The hub is trusted, but a broken one must not take all the memory.
const MAX_REPLY: usize = 256 << 20;

pub struct Client {
    socket: WebSocket<Timed>,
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
}

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoHub => f.write_str("no hub runs for this project"),
            Self::Broken(why) => write!(f, "the hub doesn't answer: {why}"),
        }
    }
}

fn broken(why: impl ToString) -> Trouble {
    Trouble::Broken(why.to_string())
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

        let request = format!("ws://{address}/").into_client_request();
        let mut request = request.map_err(broken)?;
        let token = HeaderValue::from_str(&format!("Bearer {}", known.token));
        let mut token = token.map_err(|_| broken(format!("{ADDRESS} is damaged")))?;
        token.set_sensitive(true);
        request.headers_mut().insert(AUTHORIZATION, token);
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_REPLY))
            .max_frame_size(Some(MAX_REPLY));
        let stream = Timed::new(stream, CONNECT).map_err(broken)?;
        let (socket, response) = match client_with_config(request, stream, Some(config)) {
            Ok(connected) => connected,
            Err(HandshakeError::Failure(tungstenite::Error::Http(response)))
                if response.status() == StatusCode::SERVICE_UNAVAILABLE =>
            {
                return Err(broken("it has too many clients. Try again later"));
            }
            Err(HandshakeError::Failure(tungstenite::Error::Io(e)))
                if e.kind() == ErrorKind::TimedOut =>
            {
                return Err(broken("it took too long"));
            }
            // Another program has the port of a hub that crashed, or the hub stopped just now.
            Err(_) => return Err(Trouble::NoHub),
        };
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
