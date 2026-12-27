//! The server, over real connections: who gets in, and what a bad client can't do.

mod support;

use std::{
    fs,
    io::{Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    path::Path,
    thread,
    time::{Duration, Instant},
};

use kepler_hub::{Client, Found, Limits, MAX_MESSAGE, Server, Trouble};
use kepler_protocol::{
    Sequence, SessionId,
    hub::{Event, Reply, Request, Role},
};
use serde_json::{Value, json};
use support::{Project, open};
use tungstenite::{
    Error, Message, WebSocket,
    client::{IntoClientRequest, client},
    http::{HeaderValue, Request as Http},
};

const ADDRESS: &str = ".kepler/local/address.json";

fn project() -> Project {
    let member = json!({ "agent": "ada", "roles": ["author"], "writes": ["**"] });
    let config = json!({ "members": [member] }).to_string();
    Project::new(&[(".kepler/hub.json", &config)])
}

/// Starts a server that runs until the test process ends.
fn serve(project: &Path, limits: Limits) -> SocketAddr {
    let Ok(Found::Here(server)) = Server::start(project, limits, None) else {
        panic!("another hub runs")
    };
    let address = server.address();
    thread::spawn(move || server.run());
    address
}

fn known(project: &Project) -> Value {
    project.json(ADDRESS).unwrap()
}

/// What our own client sends.
fn request(project: &Project, address: SocketAddr) -> Http<()> {
    let mut request = format!("ws://{address}/").into_client_request().unwrap();
    let token = format!("Bearer {}", known(project)["token"].as_str().unwrap());
    set(&mut request, "authorization", &token);
    request
}

fn set(request: &mut Http<()>, name: &'static str, value: &str) {
    let value = HeaderValue::from_str(value).unwrap();
    request.headers_mut().insert(name, value);
}

/// The socket, or the status that the hub refuses with.
fn connect(address: SocketAddr, request: Http<()>) -> Result<WebSocket<TcpStream>, u16> {
    let stream = TcpStream::connect(address).unwrap();
    match client(request, stream) {
        Ok((socket, _)) => Ok(socket),
        Err(tungstenite::HandshakeError::Failure(Error::Http(response))) => {
            assert!(response.headers().get("kepler-proof").is_none());
            Err(response.status().as_u16())
        }
        Err(other) => panic!("{other}"),
    }
}

fn join(client: &mut Client) -> SessionId {
    match client.call(None, open("ada", Role::Author)).unwrap() {
        (Ok(Reply::Opened { session }), _) => session.id,
        other => panic!("{other:?}"),
    }
}

/// Whether a call works, from connecting to the answer.
fn works(project: &Project) {
    let mut client = Client::connect(&project.root).unwrap();
    let (result, _) = client.call(None, open("ada", Role::Author)).unwrap();
    assert!(matches!(result, Ok(Reply::Opened { .. })));
}

#[test]
fn only_a_program_with_the_token_gets_in() {
    let project = project();
    let address = serve(&project.root, Limits::default());
    assert!(address.ip().is_loopback());
    let status = |change: &dyn Fn(&mut Http<()>)| {
        let mut request = request(&project, address);
        change(&mut request);
        connect(address, request).map(|_| ())
    };
    assert_eq!(status(&|_| {}), Ok(()));

    let remove = |r: &mut Http<()>| drop(r.headers_mut().remove("authorization"));
    assert_eq!(status(&remove), Err(401));
    assert_eq!(status(&|r| set(r, "authorization", "Bearer x")), Err(401));
    // A web page that knows the token, from anywhere, also from this machine.
    for origin in ["https://example.com", "null", &format!("http://{address}")] {
        assert_eq!(status(&|r| set(r, "origin", origin)), Err(403));
    }
    // A name that leads to this machine.
    let named = format!("example.com:{}", address.port());
    assert_eq!(status(&|r| set(r, "host", &named)), Err(403));
    // Two names. Our library sends only one, so this goes out by hand.
    let token = known(&project)["token"].as_str().unwrap().to_owned();
    let mut raw = TcpStream::connect(address).unwrap();
    write!(
        raw,
        "GET / HTTP/1.1\r\nHost: {address}\r\nHost: example.com\r\nConnection: Upgrade\r\n\
         Upgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nAuthorization: Bearer {token}\r\n\r\n"
    )
    .unwrap();
    let mut answer = String::new();
    raw.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    works(&project);
}

/// What a page can send without a WebSocket. It must learn nothing, and change nothing.
#[test]
fn plain_http_gets_no_answer() {
    let project = project();
    let address = serve(&project.root, Limits::default());
    for start in ["GET / HTTP/1.1", "POST / HTTP/1.1", "OPTIONS / HTTP/1.1"] {
        let mut raw = TcpStream::connect(address).unwrap();
        write!(raw, "{start}\r\nHost: {address}\r\n\r\n").unwrap();
        let mut answer = Vec::new();
        let _ = raw.read_to_end(&mut answer);
        assert!(answer.is_empty(), "{start}");
    }
    works(&project);
}

#[cfg(unix)]
#[test]
fn only_the_user_can_read_the_token() {
    use std::os::unix::fs::PermissionsExt;
    let project = project();
    // An old file that everybody can read must not hand its rights on.
    project.write(ADDRESS, "{}");
    serve(&project.root, Limits::default());
    let mode = fs::metadata(project.root.join(ADDRESS))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_message_that_is_too_large_ends_only_its_connection() {
    let project = project();
    let address = serve(&project.root, Limits::default());
    let mut socket = connect(address, request(&project, address)).unwrap();
    // The hub closes as soon as it reads the length, so sending can fail too.
    let _ = socket.send(Message::text("x".repeat(MAX_MESSAGE + 1)));
    let closed = loop {
        match socket.read() {
            Err(_) | Ok(Message::Close(_)) => break true,
            Ok(Message::Text(_)) => break false,
            Ok(_) => {}
        }
    };
    assert!(closed);
    works(&project);
}

#[test]
fn a_text_that_is_no_call_is_refused_and_the_connection_goes_on() {
    let project = project();
    let address = serve(&project.root, Limits::default());
    let mut socket = connect(address, request(&project, address)).unwrap();
    let mut ask = |text: &str| -> Value {
        socket.send(Message::text(text.to_owned())).unwrap();
        serde_json::from_str(socket.read().unwrap().to_text().unwrap()).unwrap()
    };
    let refused = ask(r#"{ "id": 5, "request": { "type": "dance" } }"#);
    assert_eq!(refused["id"], 5);
    assert_eq!(refused["result"]["Err"]["code"], "badRequest");
    let refused = ask(r#"{ "id": 6, "request": { "type": "brief" } }"#);
    assert_eq!(refused["result"]["Err"]["code"], "noSession");
}

/// More silent connections than the hub has room for, before and after they show the token.
#[test]
fn silent_clients_run_out_of_time() {
    let project = project();
    let limits = Limits {
        strangers: 2,
        handshake: Duration::from_millis(100),
        clients: 1,
        idle: Duration::from_millis(100),
        ..Limits::default()
    };
    let address = serve(&project.root, limits);
    let strangers: Vec<_> = (0..4)
        .map(|_| TcpStream::connect(address).unwrap())
        .collect();
    // This one waits in line behind them.
    let mut silent = connect(address, request(&project, address)).unwrap();
    assert!(silent.read().is_err(), "the hub hangs up");
    // Its place is free again, maybe a moment later.
    let end = Instant::now() + Duration::from_secs(10);
    while let Err(status) = connect(address, request(&project, address)) {
        assert!(status == 503 && Instant::now() < end, "{status}");
    }
    drop(strangers);
}

#[test]
fn there_is_a_limit_to_the_clients() {
    let project = project();
    let limits = Limits {
        clients: 1,
        ..Limits::default()
    };
    let address = serve(&project.root, limits);
    let first = connect(address, request(&project, address)).unwrap();
    match Client::connect(&project.root).map(|_| ()) {
        Err(Trouble::Broken(why)) => assert!(why.contains("too many"), "{why}"),
        other => panic!("{other:?}"),
    }
    drop(first);
}

/// One byte now and then must not keep a connection open.
#[test]
fn a_client_that_dribbles_runs_out_of_time() {
    let project = project();
    let limits = Limits {
        idle: Duration::from_millis(100),
        ..Limits::default()
    };
    let address = serve(&project.root, limits);
    let mut socket = connect(address, request(&project, address)).unwrap();
    let raw = socket.get_mut();
    raw.set_read_timeout(Some(Duration::from_millis(10)))
        .unwrap();
    // The start of a text with 32767 bytes, which would take minutes.
    raw.write_all(&[0x81, 0xfe, 0x7f, 0xff, 0, 0, 0, 0])
        .unwrap();
    let start = Instant::now();
    loop {
        let _ = raw.write_all(b" ");
        // The pause between two bytes, and the way to notice the end.
        match raw.read(&mut [0]) {
            Ok(_) => break,
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => break,
            Err(_) => assert!(start.elapsed() < Duration::from_secs(10), "still open"),
        }
    }
}

/// Somebody who asks for a lot and doesn't read it must not hold up the others.
#[test]
fn a_client_that_does_not_read_holds_nobody_up() {
    let project = project();
    let large = json!({ "text": "x".repeat(3 << 20) }).to_string();
    project.write("large.json", &large);
    let address = serve(&project.root, Limits::default());
    let mut client = Client::connect(&project.root).unwrap();
    let (Ok(Reply::Opened { session }), _) = client.call(None, open("ada", Role::Author)).unwrap()
    else {
        panic!()
    };
    let read = json!({ "type": "read", "paths": ["large.json"], "workspace": null });
    let call = json!({ "id": 1, "session": session.id, "request": read }).to_string();
    let lazy: Vec<_> = (0..4)
        .map(|_| {
            let mut socket = connect(address, request(&project, address)).unwrap();
            socket.send(Message::text(call.clone())).unwrap();
            socket
        })
        .collect();
    let start = Instant::now();
    let (result, _) = client.call(Some(&session.id), Request::Brief {}).unwrap();
    assert!(result.is_ok());
    works(&project);
    // Less than the time that the hub gives them to read.
    assert!(start.elapsed() < Duration::from_secs(20));
    drop(lazy);
}

/// After a crash, the file names a port that somebody else may have by now.
#[test]
fn a_stranger_on_the_old_port_is_not_the_hub() {
    let project = project();
    let stranger = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = stranger.local_addr().unwrap().port();
    let old = json!({ "port": port, "token": "old", "proof": "right" });
    project.write(ADDRESS, &old.to_string());
    let heard = thread::spawn(move || {
        let (stream, _) = stranger.accept().unwrap();
        let check = |_: &Http<()>, mut response: tungstenite::handshake::server::Response| {
            let proof = HeaderValue::from_static("wrong");
            response.headers_mut().insert("kepler-proof", proof);
            Ok(response)
        };
        let mut socket = tungstenite::accept_hdr(stream, check).unwrap();
        socket.read().is_ok_and(|message| message.is_text())
    });
    let found = Client::connect(&project.root);
    assert!(matches!(found, Err(Trouble::NoHub)));
    assert!(!heard.join().unwrap(), "it must not hear a call");
}

#[test]
fn a_hub_without_a_good_config_does_not_start() {
    let fails = |project: &Project| {
        Server::start(&project.root, Limits::default(), None)
            .err()
            .unwrap()
    };
    let project = Project::new(&[]);
    assert!(fails(&project).contains("The owner says there who may join"));
    project.write(".kepler/hub.json", r#"{ "members": [], "leese": 5 }"#);
    assert!(fails(&project).contains("leese"));
    project.write(".kepler/hub.json", r#"{ "members": [], "lease": 5 }"#);
    assert!(fails(&project).contains("at least 10 seconds"));
}

/// A client that says goodbye in the middle leaves nothing behind that hurts.
#[test]
fn a_client_can_leave_while_it_waits() {
    let project = project();
    let address = serve(&project.root, Limits::default());
    let mut socket = connect(address, request(&project, address)).unwrap();
    let mut ask = |call: Value| socket.send(Message::text(call.to_string())).unwrap();
    ask(json!({ "id": 1, "request": open("ada", Role::Author) }));
    let opened: Value = serde_json::from_str(socket.read().unwrap().to_text().unwrap()).unwrap();
    let session = &opened["result"]["Ok"]["session"];
    let wait = json!({ "type": "wait", "after": session["cursor"], "seconds": 60 });
    let call = json!({ "id": 2, "session": session["id"], "request": wait });
    socket.send(Message::text(call.to_string())).unwrap();
    socket.get_ref().shutdown(Shutdown::Both).unwrap();
    works(&project);
}

/// Whoever opened it can die before it wrote the id down. Then nobody could ever close it.
#[test]
fn a_session_that_nobody_has_the_id_of_ends() {
    let project = project();
    serve(&project.root, Limits::default());
    let connect = || Client::connect(&project.root).unwrap();
    let mut watcher = connect();
    let me = join(&mut watcher);

    let mut polite = connect();
    let kept = join(&mut polite);
    polite.close();
    let mut busy = connect();
    let used = join(&mut busy);
    // Over another connection. The one that opened it breaks off later.
    let brief = connect().call(Some(&used), Request::Brief {}).unwrap();
    assert!(brief.0.is_ok());
    drop(busy);
    let mut lost = connect();
    join(&mut lost);
    drop(lost);

    let end = Instant::now() + Duration::from_secs(10);
    let log = Request::Log {
        after: Sequence(0),
        limit: 200.try_into().unwrap(),
    };
    let closed = loop {
        let (result, _) = watcher.call(Some(&me), log.clone()).unwrap();
        let Ok(Reply::Entries { entries, .. }) = result else {
            panic!("{result:?}")
        };
        let closed = entries.iter().filter(|e| e.event == Event::Closed).count();
        if closed > 0 {
            break closed;
        }
        assert!(Instant::now() < end, "it is still open");
    };
    assert_eq!(closed, 1);
    for session in [kept, used] {
        let (result, _) = watcher.call(Some(&session), Request::Brief {}).unwrap();
        assert!(result.is_ok(), "{result:?}");
    }
}

/// The client is still there, and can come back with the id.
#[test]
fn a_session_outlives_a_connection_that_ran_out_of_time() {
    let project = project();
    let limits = Limits {
        // Long enough for the calls below on a busy machine.
        idle: Duration::from_secs(2),
        ..Limits::default()
    };
    let address = serve(&project.root, limits);
    let mut socket = connect(address, request(&project, address)).unwrap();
    let call = json!({ "id": 1, "request": open("ada", Role::Author) }).to_string();
    socket.send(Message::text(call)).unwrap();
    let opened: Value = serde_json::from_str(socket.read().unwrap().to_text().unwrap()).unwrap();
    assert!(socket.read().is_err(), "the hub hangs up");
    let session = opened["result"]["Ok"]["session"]["id"].clone();
    let session: SessionId = serde_json::from_value(session).unwrap();
    let mut client = Client::connect(&project.root).unwrap();
    let (result, _) = client.call(Some(&session), Request::Brief {}).unwrap();
    assert!(result.is_ok(), "{result:?}");
}
