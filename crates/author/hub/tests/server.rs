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

use kepler_hub::{Client, Found, Limits, MAX_MESSAGE, Server, Tokens, Trouble};
use kepler_protocol::{
    Sequence, SessionId,
    hub::{Event, Reply, Request, Role},
};
use serde_json::{Value, json};
use support::{Project, agent, open};
use tungstenite::{
    Error, Message, WebSocket,
    client::{IntoClientRequest, client},
    http::{HeaderValue, Request as Http},
};

const ADDRESS: &str = ".kepler/local/address.json";
const TOKENS: &str = ".kepler/local/tokens.json";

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
    let shown = request.headers().get("authorization").cloned();
    match client(request, stream) {
        Ok((socket, response)) => {
            // Only the user's programs may know the proof.
            let is_agent =
                shown.is_some_and(|shown| shown.as_bytes().starts_with(b"Bearer kepler_"));
            let has_proof = response.headers().contains_key("kepler-proof");
            assert_eq!(has_proof, !is_agent);
            Ok(socket)
        }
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

/// A project where ada and bob may join.
fn project_of_two() -> Project {
    let member = |name| json!({ "agent": name, "roles": ["author"], "writes": ["**"] });
    let config = json!({ "members": [member("ada"), member("bob")] }).to_string();
    Project::new(&[(".kepler/hub.json", &config)])
}

fn token(project: &Project, name: &str) -> String {
    let token = Tokens::of(&project.root).add(&agent(name));
    token.unwrap().reveal().to_owned()
}

/// Connects with the token of an agent.
fn enter(address: SocketAddr, token: &str) -> Result<WebSocket<TcpStream>, u16> {
    let mut request = format!("ws://{address}/").into_client_request().unwrap();
    set(&mut request, "authorization", &format!("Bearer {token}"));
    connect(address, request)
}

/// Sends a request, and gives the hub's result.
fn ask(socket: &mut WebSocket<TcpStream>, session: &Value, request: &Value) -> Value {
    let call = json!({ "id": 1, "session": session, "request": request });
    socket.send(Message::text(call.to_string())).unwrap();
    let answer = socket.read().unwrap();
    let mut answer: Value = serde_json::from_str(answer.to_text().unwrap()).unwrap();
    answer["result"].take()
}

fn open_as(name: &str) -> Value {
    serde_json::to_value(open(name, Role::Author)).unwrap()
}

#[test]
fn a_token_lets_an_agent_in_as_itself_only() {
    let project = project_of_two();
    let address = serve(&project.root, Limits::default());
    let (ada, bob) = (token(&project, "ada"), token(&project, "bob"));
    let mut ada = enter(address, &ada).unwrap();
    let mut bob = enter(address, &bob).unwrap();
    let brief = json!({ "type": "brief" });

    let refused = ask(&mut ada, &Value::Null, &open_as("bob"));
    assert_eq!(refused["Err"]["code"], "notAllowed", "{refused}");
    let hers = ask(&mut ada, &Value::Null, &open_as("ada"))["Ok"]["session"]["id"].take();
    let his = ask(&mut bob, &Value::Null, &open_as("bob"))["Ok"]["session"]["id"].take();
    assert!(ask(&mut ada, &hers, &brief)["Ok"].is_object());

    // She knows the id of his session. It looks to her as if there were none.
    let close = json!({ "type": "close" });
    let missing = ask(&mut ada, &json!("no-such-session"), &close);
    assert_eq!(missing["Err"]["code"], "noSession");
    assert_eq!(ask(&mut ada, &his, &close), missing);
    assert!(ask(&mut bob, &his, &brief)["Ok"].is_object());
    // The user's own programs may do all of it.
    let mut user = connect(address, request(&project, address)).unwrap();
    assert!(ask(&mut user, &his, &close)["Ok"].is_object());
}

#[test]
fn a_wrong_or_withdrawn_token_opens_nothing() {
    let project = project_of_two();
    let address = serve(&project.root, Limits::default());
    let tokens = Tokens::of(&project.root);
    let old = token(&project, "ada");
    drop(enter(address, &old).unwrap());
    let other = old.replace(|c: char| c.is_ascii_digit(), "a");
    for wrong in ["", "kepler_", &other, &old.to_uppercase(), &old[..70]] {
        assert_eq!(enter(address, wrong).map(drop), Err(401), "{wrong}");
    }
    // The hash isn't the token.
    let stored = project.json(TOKENS).unwrap();
    let hash = stored["tokens"][0]["sha256"].as_str().unwrap();
    assert_eq!(enter(address, hash).map(drop), Err(401));

    tokens.remove(&agent("ada")).unwrap();
    assert_eq!(enter(address, &old).map(drop), Err(401));
    let new = token(&project, "ada");
    assert_eq!(enter(address, &old).map(drop), Err(401));
    drop(enter(address, &new).unwrap());
}

#[test]
fn a_withdrawn_token_ends_its_open_connections() {
    let project = project_of_two();
    let limits = Limits {
        // Not what ends them here.
        idle: Duration::from_secs(3600),
        wait: Duration::from_secs(3600),
        ..Limits::default()
    };
    let address = serve(&project.root, limits);
    let (ada, bob) = (token(&project, "ada"), token(&project, "bob"));
    let mut bob = enter(address, &bob).unwrap();
    let mut silent = enter(address, &ada).unwrap();
    let mut busy = enter(address, &ada).unwrap();
    let mut waiting = enter(address, &ada).unwrap();
    let session = ask(&mut waiting, &Value::Null, &open_as("ada"))["Ok"]["session"].take();
    let wait = json!({ "type": "wait", "after": session["cursor"], "seconds": 3600 });
    let wait = json!({ "id": 2, "session": session["id"], "request": wait });
    waiting.send(Message::text(wait.to_string())).unwrap();

    Tokens::of(&project.root).remove(&agent("ada")).unwrap();
    // With a new token at once, the old connections still end.
    token(&project, "ada");
    let call = json!({ "id": 1, "request": open_as("ada") }).to_string();
    let _ = busy.send(Message::text(call));
    for socket in [&mut busy, &mut silent, &mut waiting] {
        assert!(socket.read().is_err());
    }
    let opened = ask(&mut bob, &Value::Null, &open_as("bob"));
    assert!(opened["Ok"].is_object(), "{opened}");
}

#[test]
fn the_hub_keeps_no_token() {
    let project = project_of_two();
    let tokens = Tokens::of(&project.root);
    let ada = token(&project, "ada");
    assert!(
        !project
            .text(TOKENS)
            .unwrap()
            .contains(&ada["kepler_".len()..])
    );
    assert_eq!(
        project.text(".kepler/local/.gitignore").as_deref(),
        Some("*\n")
    );
    let fails = |name: &str| tokens.add(&agent(name)).err().unwrap();
    assert!(fails("ada").contains("already"));
    assert!(fails("eve").contains("no eve"));
    assert!(tokens.remove(&agent("bob")).is_err());
    token(&project, "bob");
    let all = [agent("ada"), agent("bob")];
    assert_eq!(tokens.agents().unwrap(), all.into());
}

/// Such as one that came with a project from a stranger, who knows the tokens.
#[cfg(unix)]
#[test]
fn a_file_with_tokens_that_others_can_read_opens_nothing() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let project = project_of_two();
    let address = serve(&project.root, Limits::default());
    let ada = token(&project, "ada");
    let file = project.root.join(TOKENS);
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    // An open connection ends after a grace of 10 s. Without the wait, two tests check it:
    // `a_file_that_cant_be_read_ends_open_connections_only_after_a_while` in `tokens`, with a
    // clock of its own, and `a_withdrawn_token_ends_its_open_connections`.
    assert_eq!(enter(address, &ada).map(drop), Err(401));

    let other = project_of_two();
    let start = || Server::start(&other.root, Limits::default(), None).err();
    other.write(TOKENS, &project.text(TOKENS).unwrap());
    assert!(start().unwrap().contains("other users can read"));
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    fs::remove_file(other.root.join(TOKENS)).unwrap();
    symlink(&file, other.root.join(TOKENS)).unwrap();
    assert!(start().unwrap().contains("is a link"));
    assert!(Tokens::of(&other.root).add(&agent("bob")).is_err());
}

#[test]
fn a_withdrawn_token_gives_its_place_back_while_a_call_waits() {
    let project = project_of_two();
    let limits = Limits {
        clients: 1,
        wait: Duration::from_secs(3600),
        ..Limits::default()
    };
    let address = serve(&project.root, limits);
    let ada = token(&project, "ada");
    let mut waiting = enter(address, &ada).unwrap();
    let session = ask(&mut waiting, &Value::Null, &open_as("ada"))["Ok"]["session"].take();
    let wait = json!({ "type": "wait", "after": session["cursor"], "seconds": 3600 });
    let wait = json!({ "id": 2, "session": session["id"], "request": wait });
    waiting.send(Message::text(wait.to_string())).unwrap();
    assert_eq!(
        connect(address, request(&project, address)).map(drop),
        Err(503)
    );

    Tokens::of(&project.root).remove(&agent("ada")).unwrap();
    // The hub answers the wait after 5 minutes, which is half a lease.
    let end = Instant::now() + Duration::from_secs(60);
    while let Err(status) = connect(address, request(&project, address)) {
        assert!(status == 503 && Instant::now() < end, "{status}");
    }
}

#[test]
fn a_file_with_tokens_never_grows_past_what_the_hub_reads() {
    let project = project_of_two();
    let ada = token(&project, "ada");
    let mut stored = project.json(TOKENS).unwrap();
    let mut long = stored["tokens"][0].clone();
    let room = (1 << 20) - 2 * stored.to_string().len();
    long["agent"] = "x".repeat(room).into();
    long["sha256"] = "0".repeat(64).into();
    stored["tokens"].as_array_mut().unwrap().push(long);
    // This keeps the rights of the file.
    fs::write(project.root.join(TOKENS), stored.to_string()).unwrap();
    let address = serve(&project.root, Limits::default());
    drop(enter(address, &ada).unwrap());

    let before = project.text(TOKENS);
    let tokens = Tokens::of(&project.root);
    let config = json!({ "members": [{ "agent": "b".repeat(64), "roles": [], "writes": [] }] });
    project.write(".kepler/hub.json", &config.to_string());
    let why = tokens.add(&agent(&"b".repeat(64))).err().unwrap();
    assert!(why.contains("more than 1 MiB"), "{why}");
    assert_eq!(project.text(TOKENS), before);
    drop(enter(address, &ada).unwrap());
    tokens.remove(&agent("ada")).unwrap();
    assert_eq!(enter(address, &ada).map(drop), Err(401));
}
