//! The hub for other machines, over real TLS: who gets in, and what a stranger can't do.

mod support;

use std::{
    fs,
    io::{self, ErrorKind, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use kepler_hub::{Access, Client, Found, Limits, Others, Rate, Remote, Server, Tokens, Trouble};
use kepler_protocol::{
    SessionId,
    hub::{Reply, Request, Role},
};
use rustls::{
    ClientConfig, ClientConnection, ServerConfig, ServerConnection, StreamOwned,
    crypto::aws_lc_rs::default_provider,
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject},
    sign::{CertifiedKey, SingleCertAndKey},
};
use serde_json::{Value, json};
use support::{Project, agent, open};
use tungstenite::{Message, client::IntoClientRequest};

const CERTIFICATE: &str = ".kepler/local/cert.pem";
const KEY: &str = ".kepler/local/key.pem";

fn project() -> Project {
    let member = |name| json!({ "agent": name, "roles": ["author"], "writes": ["**"] });
    let config = json!({ "members": [member("ada"), member("bob")] }).to_string();
    let project = Project::new(&[
        (".kepler/hub.json", &config),
        ("effects/burn.json", r#"{ "period": 1 }"#),
    ]);
    sign(&project);
    project
}

/// Gives the project a certificate that signed itself.
fn sign(project: &Project) {
    let made = rcgen::generate_simple_self_signed(["localhost".to_owned()]).unwrap();
    project.write(CERTIFICATE, &made.cert.pem());
    project.write(KEY, &made.signing_key.serialize_pem());
    allow(project, 0o600);
}

/// Sets who can read the key.
fn allow(project: &Project, mode: u32) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::Permissions::from_mode(mode);
        fs::set_permissions(project.root.join(KEY), mode).unwrap();
    }
}

fn others(project: &Project) -> Others {
    Others {
        address: "127.0.0.1:0".parse().unwrap(),
        certificate: project.root.join(CERTIFICATE),
        key: project.root.join(KEY),
    }
}

fn start(project: &Project, limits: Limits) -> Box<Server> {
    match Server::start(&project.root, limits, None) {
        Ok(Found::Here(server)) => server,
        _ => panic!("no new hub"),
    }
}

/// A hub that runs until the test process ends, and the tokens of ada and bob.
struct Hub {
    address: SocketAddr,
    fingerprint: String,
    ada: String,
    bob: String,
}

impl Hub {
    fn new(project: &Project, limits: Limits) -> Self {
        let [ada, bob] = ["ada", "bob"].map(|name| {
            let token = Tokens::of(&project.root).add(&agent(name)).unwrap();
            token.reveal().to_owned()
        });
        let mut server = start(project, limits);
        let (address, fingerprint) = server.let_others_in(&others(project)).unwrap();
        thread::spawn(move || server.run());
        Self {
            address,
            fingerprint: fingerprint.to_string(),
            ada,
            bob,
        }
    }

    fn remote(&self, token: &str) -> Remote {
        Remote {
            hub: Some(self.address.to_string()),
            token: Some(token.into()),
            token_file: None,
            fingerprint: Some(self.fingerprint.clone()),
        }
    }

    fn join(&self, token: &str) -> Result<Client, Trouble> {
        join(self.remote(token))
    }

    /// A TLS connection to the hub without anything on it yet.
    fn tls(&self) -> StreamOwned<ClientConnection, TcpStream> {
        let config = ClientConfig::builder_with_provider(Arc::new(default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Anybody))
            .with_no_client_auth();
        let name = ServerName::from(self.address.ip());
        let connection = ClientConnection::new(Arc::new(config), name).unwrap();
        StreamOwned::new(connection, TcpStream::connect(self.address).unwrap())
    }

    /// The status that the hub answers with, over TLS and with these headers.
    fn status(&self, headers: &[(&'static str, &str)]) -> u16 {
        let mut request = format!("wss://{}/", self.address)
            .into_client_request()
            .unwrap();
        for (name, value) in headers {
            let value = value.parse().unwrap();
            request.headers_mut().insert(*name, value);
        }
        match tungstenite::client::client(request, self.tls()) {
            Ok((_, response)) => {
                // Only this machine's programs know that one.
                assert!(!response.headers().contains_key("kepler-proof"));
                101
            }
            Err(tungstenite::HandshakeError::Failure(tungstenite::Error::Http(response))) => {
                response.status().as_u16()
            }
            Err(other) => panic!("{other}"),
        }
    }
}

fn join(remote: Remote) -> Result<Client, Trouble> {
    let no_project = || panic!("it needs no project");
    Access::find(no_project, remote).unwrap().connect()
}

fn refused(joined: Result<Client, Trouble>) -> String {
    match joined.map(drop) {
        Err(Trouble::Refused(why)) => why,
        other => panic!("{other:?}"),
    }
}

fn enter(client: &mut Client, name: &str) -> SessionId {
    match client.call(None, open(name, Role::Author)).unwrap() {
        (Ok(Reply::Opened { session }), _) => session.id,
        other => panic!("{other:?}"),
    }
}

fn ask(client: &mut Client, session: &SessionId, request: Value) -> Value {
    let request: Request = serde_json::from_value(request).unwrap();
    let (result, _) = client.call(Some(session), request).unwrap();
    serde_json::to_value(result).unwrap()
}

/// Trusts every certificate. Only for a test that plays an attacker.
#[derive(Debug)]
struct Anybody;

impl rustls::client::danger::ServerCertVerifier for Anybody {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[test]
fn an_agent_on_another_machine_edits_and_submits() {
    let project = project();
    let hub = Hub::new(&project, Limits::default());
    let mut client = hub.join(&hub.ada).unwrap();
    let ada = enter(&mut client, "ada");
    let forked = ask(&mut client, &ada, json!({ "type": "fork" }));
    let workspace = &forked["Ok"]["workspace"];
    let edit = json!({
        "base": forked["Ok"]["revision"], "reads": [], "why": "faster",
        "changes": [{ "do": "set", "path": "effects/burn.json#/period", "value": 2 }],
    });
    let edit = json!({ "type": "edit", "edit": edit, "workspace": workspace });
    let edited = ask(&mut client, &ada, edit);
    assert!(edited["Ok"]["outcome"].is_object(), "{edited}");
    let submit = json!({ "type": "submit", "workspace": workspace, "why": "faster" });
    let submitted = ask(&mut client, &ada, submit);
    assert!(submitted["Ok"].is_object(), "{submitted}");
    assert_eq!(project.json("effects/burn.json").unwrap()["period"], 2);

    // Bob can't be her.
    let mut client = hub.join(&hub.bob).unwrap();
    let (result, _) = client.call(None, open("ada", Role::Author)).unwrap();
    assert!(result.is_err());
    let close = ask(&mut client, &ada, json!({ "type": "close" }));
    assert_eq!(close["Err"]["code"], "noSession");
}

#[test]
fn only_the_token_of_an_agent_opens_the_door() {
    let project = project();
    let hub = Hub::new(&project, Limits::default());
    let bearer = |token: &str| format!("Bearer {token}");
    let good = bearer(&hub.ada);
    assert_eq!(hub.status(&[("authorization", &good)]), 101);
    assert_eq!(hub.status(&[]), 401);
    // The secret of this machine's programs would open everything.
    let local = project.json(".kepler/local/address.json").unwrap();
    let local = bearer(local["token"].as_str().unwrap());
    assert_eq!(hub.status(&[("authorization", &local)]), 401);
    let page = ("origin", "https://example.com");
    assert_eq!(hub.status(&[("authorization", &good), page]), 403);

    let wrong = hub.ada.replace(|c: char| c.is_ascii_digit(), "a");
    assert!(refused(hub.join(&wrong)).contains("doesn't know your token"));
    let mut client = hub.join(&hub.ada).unwrap();
    enter(&mut client, "ada");
    Tokens::of(&project.root).remove(&agent("ada")).unwrap();
    assert!(refused(hub.join(&hub.ada)).contains("doesn't know your token"));
    assert!(client.call(None, open("ada", Role::Author)).is_err());
}

#[test]
fn without_tls_there_is_no_answer() {
    let project = project();
    let hub = Hub::new(&project, Limits::default());
    let mut raw = TcpStream::connect(hub.address).unwrap();
    let (host, token) = (hub.address, &hub.ada);
    let request = format!(
        "GET / HTTP/1.1\r\nHost: {host}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
         Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Authorization: Bearer {token}\r\n\r\n"
    );
    send_unless_hung_up(&mut raw, request.as_bytes()).unwrap();
    let mut answer = Vec::new();
    let _ = raw.read_to_end(&mut answer);
    // At most the alert that says that this is no TLS.
    assert!(answer.len() <= 7, "{answer:?}");
    drop(hub.join(&hub.ada).unwrap());
}

/// Writes `bytes`, but a hub that hangs up first is no error. The hub may answer the first
/// bytes that aren't TLS with an alert and close while the rest are still on their way: then
/// the write gets a reset or a broken pipe, and that is the "no answer" the test wants.
fn send_unless_hung_up(to: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    match to.write_all(bytes) {
        Err(e) if matches!(e.kind(), ErrorKind::ConnectionReset | ErrorKind::BrokenPipe) => Ok(()),
        other => other,
    }
}

#[test]
fn a_hub_that_hangs_up_during_the_write_is_no_answer_either() {
    struct HungUp(ErrorKind);
    impl Write for HungUp {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(self.0.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    for kind in [ErrorKind::ConnectionReset, ErrorKind::BrokenPipe] {
        send_unless_hung_up(&mut HungUp(kind), b"GET /").unwrap();
    }
    let other = send_unless_hung_up(&mut HungUp(ErrorKind::PermissionDenied), b"GET /");
    assert_eq!(other.unwrap_err().kind(), ErrorKind::PermissionDenied);
}

#[test]
fn a_client_trusts_only_the_right_certificate() {
    let project = project();
    let hub = Hub::new(&project, Limits::default());
    let mut remote = hub.remote(&hub.ada);
    remote.fingerprint = Some("0".repeat(64));
    assert!(refused(join(remote)).contains("another fingerprint"));
    // Nobody that this machine trusts signed it.
    let mut remote = hub.remote(&hub.ada);
    remote.fingerprint = None;
    assert!(refused(join(remote)).contains("doesn't trust its certificate"));
}

/// Everybody can get the certificate of a hub, but not its key.
#[test]
fn a_stranger_with_a_copy_of_the_certificate_does_not_get_the_token() {
    let (project, other) = (project(), project());
    let hub = Hub::new(&project, Limits::default());
    let chain = CertificateDer::pem_file_iter(project.root.join(CERTIFICATE)).unwrap();
    let chain = chain.collect::<Result<_, _>>().unwrap();
    let key = PrivateKeyDer::from_pem_file(other.root.join(KEY)).unwrap();
    let key = rustls::crypto::aws_lc_rs::sign::any_supported_type(&key).unwrap();
    let pair = SingleCertAndKey::from(CertifiedKey::new(chain, key));
    let config = ServerConfig::builder_with_provider(Arc::new(default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(pair));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut remote = hub.remote(&hub.ada);
    remote.hub = Some(listener.local_addr().unwrap().to_string());
    let heard = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let connection = ServerConnection::new(Arc::new(config)).unwrap();
        StreamOwned::new(connection, stream).read(&mut [0; 1024])
    });
    refused(join(remote));
    assert!(heard.join().unwrap().is_err(), "it must hear nothing");
}

#[test]
fn nobody_listens_for_others_without_tokens_and_tls() {
    let project = project();
    let mut server = start(&project, Limits::default());
    let mut fails = || server.let_others_in(&others(&project)).err().unwrap();
    assert!(fails().contains("no agent has a token"));
    Tokens::of(&project.root).add(&agent("ada")).unwrap();
    #[cfg(unix)]
    {
        allow(&project, 0o644);
        assert!(fails().contains("other users can read"));
        allow(&project, 0o600);
    }
    let key = project.text(KEY).unwrap();
    project.write(KEY, "secret words");
    let why = fails();
    assert!(why.contains("no private key") && !why.contains("secret words"));
    // The key of another certificate.
    let other = self::project();
    project.write(KEY, &other.text(KEY).unwrap());
    fails();
    project.write(KEY, &key);
    project.write(CERTIFICATE, "");
    assert!(fails().contains("no certificate"));
    fs::remove_file(project.root.join(CERTIFICATE)).unwrap();
    fails();
}

/// Whoever holds many connections takes only its own places.
#[test]
fn a_crowd_of_strangers_keeps_no_local_program_out() {
    let project = project();
    let limits = Limits {
        strangers: 4,
        strangers_of_address: 2,
        handshake: Duration::from_secs(600),
        ..Limits::default()
    };
    let hub = Hub::new(&project, limits);
    let mut crowd: Vec<_> = (0..2)
        .map(|_| TcpStream::connect(hub.address).unwrap())
        .collect();
    // The third one of the same address is closed at once.
    let mut third = TcpStream::connect(hub.address).unwrap();
    assert!(!third.read(&mut [0]).is_ok_and(|read| read > 0));
    Client::connect(&project.root).unwrap();
    // When one leaves, there is a place again, maybe a moment later.
    drop(crowd.pop());
    let end = Instant::now() + Duration::from_secs(60);
    while hub.join(&hub.ada).is_err() {
        assert!(Instant::now() < end, "no place");
    }
}

#[test]
fn an_address_can_not_try_without_end() {
    let project = project();
    let limits = Limits {
        address: Rate {
            each_second: 1e-6,
            burst: 3.0,
        },
        ..Limits::default()
    };
    let hub = Hub::new(&project, limits);
    let joined = (0..6).filter(|_| hub.join(&hub.ada).is_ok()).count();
    assert_eq!(joined, 3);
    Client::connect(&project.root).unwrap();
}

/// Behind a NAT, everybody has one address. Then its limits would hold for all together.
#[test]
fn the_limits_of_one_address_can_be_off() {
    let project = project();
    let limits = Limits {
        by_address: false,
        strangers_of_address: 1,
        address: Rate {
            each_second: 1e-6,
            burst: 3.0,
        },
        handshake: Duration::from_secs(600),
        ..Limits::default()
    };
    let hub = Hub::new(&project, limits);
    let _stranger = TcpStream::connect(hub.address).unwrap();
    let joined = (0..6).filter(|_| hub.join(&hub.ada).is_ok()).count();
    assert_eq!(joined, 6);
}

#[test]
fn an_agent_has_a_few_connections_and_others_keep_theirs() {
    let project = project();
    let limits = Limits {
        clients_of_agent: 2,
        ..Limits::default()
    };
    let hub = Hub::new(&project, limits);
    let _mine = [(); 2].map(|()| hub.join(&hub.ada).unwrap());
    match hub.join(&hub.ada).map(drop) {
        // It sent nothing, so it can try again.
        Err(Trouble::Away(why)) => assert!(why.contains("too many"), "{why}"),
        other => panic!("{other:?}"),
    }
    drop(hub.join(&hub.bob).unwrap());
}

#[test]
fn an_agent_that_sends_too_much_waits_and_holds_nobody_up() {
    let project = project();
    let limits = Limits {
        agent: Rate {
            each_second: 20.0,
            burst: 5.0,
        },
        ..Limits::default()
    };
    let hub = Hub::new(&project, limits);
    let mut ada = hub.join(&hub.ada).unwrap();
    let session = enter(&mut ada, "ada");
    // Half a MiB costs 8 more, so this pays at least 13 with the calls.
    let large = json!({ "type": "read", "paths": [format!("a.json#/{}", "x".repeat(512 << 10))], "workspace": null });
    let start = Instant::now();
    ask(&mut ada, &session, large);
    for _ in 0..4 {
        ask(&mut ada, &session, json!({ "type": "brief" }));
    }
    assert!(start.elapsed() > Duration::from_millis(350));
    // Bob has paid nothing yet, and neither has the user.
    let mut user = Client::connect(&project.root).unwrap();
    for _ in 0..20 {
        ask(&mut user, &session, json!({ "type": "brief" }));
    }
    enter(&mut hub.join(&hub.bob).unwrap(), "bob");
}

/// A small call can keep the hub busy, so its time costs too. Here even a microsecond costs more
/// than the agent may spend, so each call waits for as long as the hub lets one wait.
#[test]
fn the_time_that_the_hub_spends_on_a_call_counts() {
    let project = project();
    let limits = Limits {
        agent: Rate {
            each_second: 20.0,
            burst: 5.0,
        },
        work: 1e9,
        wait: Duration::from_millis(300),
        ..Limits::default()
    };
    let hub = Hub::new(&project, limits);
    let mut ada = hub.join(&hub.ada).unwrap();
    let session = enter(&mut ada, "ada");
    let start = Instant::now();
    for _ in 0..2 {
        ask(&mut ada, &session, json!({ "type": "brief" }));
    }
    assert!(start.elapsed() >= Duration::from_millis(500));
}

/// Parsing a broken call keeps the hub busy too, so it costs the same.
#[test]
fn the_time_that_the_hub_spends_on_a_broken_call_counts() {
    let project = project();
    let limits = Limits {
        agent: Rate {
            each_second: 20.0,
            burst: 5.0,
        },
        work: 1e9,
        wait: Duration::from_millis(300),
        ..Limits::default()
    };
    let hub = Hub::new(&project, limits);
    let mut request = format!("wss://{}/", hub.address)
        .into_client_request()
        .unwrap();
    let token = format!("Bearer {}", hub.ada).parse().unwrap();
    request.headers_mut().insert("authorization", token);
    let (mut socket, _) = tungstenite::client::client(request, hub.tls()).unwrap();
    let start = Instant::now();
    for _ in 0..3 {
        let broken = r#"{ "id": 1, "request": { "type": "nonsense" } }"#;
        socket.send(Message::text(broken)).unwrap();
        let reply = socket.read().unwrap();
        let reply: Value = serde_json::from_str(reply.to_text().unwrap()).unwrap();
        assert_eq!(reply["result"]["Err"]["code"], "badRequest", "{reply}");
    }
    assert!(start.elapsed() >= Duration::from_millis(500));
}

#[test]
fn a_hub_that_is_not_there_is_away() {
    let address = TcpListener::bind("127.0.0.1:0").unwrap().local_addr();
    let remote = Remote {
        hub: Some(address.unwrap().to_string()),
        token: Some(format!("kepler_{}", "a".repeat(64))),
        ..Remote::default()
    };
    assert!(matches!(join(remote).map(drop), Err(Trouble::Away(_))));
}

/// A way to the hub that hangs up on its first connections at once, as a hub at one of its limits
/// does, and then passes bytes both ways.
fn hanging_up(hub: SocketAddr, first: usize) -> SocketAddr {
    let doorway = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = doorway.local_addr().unwrap();
    thread::spawn(move || {
        for (count, incoming) in doorway.incoming().enumerate() {
            let Ok(there) = incoming else { continue };
            if count < first {
                continue;
            }
            let Ok(here) = TcpStream::connect(hub) else {
                continue;
            };
            let pass = |mut from: TcpStream, mut to: TcpStream| {
                thread::spawn(move || {
                    let _ = io::copy(&mut from, &mut to);
                    let _ = to.shutdown(std::net::Shutdown::Write);
                });
            };
            pass(there.try_clone().unwrap(), here.try_clone().unwrap());
            pass(here, there);
        }
    });
    address
}

/// Over a bad network the hub closed a connection before TLS, and a live run failed (#802).
#[test]
fn a_hub_that_hangs_up_before_tls_gets_another_try() {
    let project = project();
    let hub = Hub::new(&project, Limits::default());
    let mut remote = hub.remote(&hub.ada);
    remote.hub = Some(hanging_up(hub.address, 2).to_string());
    let mut client = join(remote).unwrap();
    enter(&mut client, "ada");

    // Not without end.
    let mut remote = hub.remote(&hub.ada);
    remote.hub = Some(hanging_up(hub.address, 3).to_string());
    assert!(matches!(join(remote).map(drop), Err(Trouble::Away(_))));
}
