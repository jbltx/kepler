//! The lobby over real sockets on this machine: WebTransport through `kepler-wire`, between a
//! server that pumps the lobby and two native clients that create and join by code.
//!
//! Nothing here sleeps: each step waits for what it needs to arrive, up to a deadline that only a
//! broken connection reaches.

#![cfg(not(target_arch = "wasm32"))]

use kepler_relay::{Code, Lobby, LobbyClient, LobbyEvent, LobbyLimits, LobbyRefusal, Start};
use kepler_wire::socket::{Connection, Listener, connect};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

/// Only a broken connection takes this long.
const DEADLINE: Duration = Duration::from_secs(60);

/// A lobby served on a free port of localhost, the way a server runs it.
struct Served {
    listener: Listener,
    url: String,
    lobby: Lobby<Connection>,
    start: Instant,
}

impl Served {
    fn new() -> Served {
        let address: SocketAddr = "127.0.0.1:0".parse().unwrap();
        let listener = Listener::bind(address).expect("a port on this machine");
        let port = listener.local_addr().unwrap().port();
        Served {
            listener,
            url: format!("https://127.0.0.1:{port}"),
            lobby: Lobby::new(LobbyLimits::DEFAULT),
            start: Instant::now(),
        }
    }

    fn now(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_micros()).unwrap()
    }

    /// A player's connection to the lobby.
    fn client(&mut self) -> LobbyClient<Connection> {
        let client = connect(&self.url, self.listener.certificate_hash()).expect("the server");
        let server = self.listener.wait_accept(DEADLINE).expect("the client");
        let now = self.now();
        self.lobby.add(server, now).expect("room for a connection");
        LobbyClient::new(client)
    }

    /// Pumps the lobby until `client` hears something.
    fn next(&mut self, client: &mut LobbyClient<Connection>) -> LobbyEvent {
        loop {
            let now = self.now();
            self.lobby.pump(now);
            if let Some(event) = client.receive() {
                return event;
            }
            assert!(self.start.elapsed() < DEADLINE, "the lobby said nothing");
            // The sockets run on threads of their own: let them.
            std::thread::yield_now();
        }
    }

    /// Pumps the lobby until `client` sees a member for each of `ready`, ready or not as it says.
    fn until_seen(&mut self, client: &mut LobbyClient<Connection>, ready: &[bool]) {
        loop {
            assert_eq!(self.next(client), LobbyEvent::Changed);
            let view = client.view().unwrap();
            if view.members.iter().map(|m| m.ready).collect::<Vec<_>>() == ready {
                return;
            }
        }
    }
}

#[test]
fn two_players_join_by_code_over_loopback_and_start_alike() {
    let mut served = Served::new();
    let mut ada = served.client();
    let mut bob = served.client();
    let mut eve = served.client();

    ada.create("ada", b"map=dunes").unwrap();
    assert_eq!(served.next(&mut ada), LobbyEvent::Changed);
    let code = ada.view().unwrap().code;

    // A wrong code says so.
    let wrong = Code::parse(if code.to_string() == "22-222" {
        "33-333"
    } else {
        "22-222"
    });
    eve.join(wrong.unwrap(), "eve").unwrap();
    assert_eq!(
        served.next(&mut eve),
        LobbyEvent::Refused(LobbyRefusal::WrongCode)
    );

    // Bob types the code as a person would.
    let typed = Code::parse(&code.to_string().to_lowercase().replace('-', " ")).unwrap();
    bob.join(typed, "bob").unwrap();
    served.until_seen(&mut ada, &[false, false]);
    served.until_seen(&mut bob, &[false, false]);
    assert_eq!(bob.view().unwrap().creator, 0);
    assert_eq!(bob.view().unwrap().you, 1);

    bob.ready(true).unwrap();
    served.until_seen(&mut ada, &[false, true]);
    ada.ready(true).unwrap();
    served.until_seen(&mut ada, &[true, true]);
    served.until_seen(&mut bob, &[true, true]);
    let names: Vec<_> = ada
        .view()
        .unwrap()
        .members
        .iter()
        .map(|m| m.name.clone())
        .collect();
    assert_eq!(names, ["ada", "bob"]);

    ada.start().unwrap();
    let start = |served: &mut Served, client: &mut LobbyClient<Connection>| -> Start {
        loop {
            match served.next(client) {
                LobbyEvent::Started(start) => return start,
                LobbyEvent::Changed => {}
                other => panic!("no start: {other:?}"),
            }
        }
    };
    let (a, b) = (start(&mut served, &mut ada), start(&mut served, &mut bob));
    assert_eq!((a.you, b.you), (0, 1));
    assert_eq!(a.settings, b"map=dunes");
    assert_eq!(a.peers, [(0, "ada".to_string()), (1, "bob".to_string())]);
    assert_eq!(Start { you: 0, ..b }, a);
    assert_eq!(served.lobby.lobbies(), 0);

    // The started code says that it expired.
    eve.join(code, "eve").unwrap();
    assert_eq!(
        served.next(&mut eve),
        LobbyEvent::Refused(LobbyRefusal::Expired)
    );
}
