//! What large calls cost in memory, when many come at once.

mod support;

use std::{
    alloc::{GlobalAlloc, Layout, System},
    net::TcpStream,
    sync::{
        Barrier,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    thread,
};

use kepler_hub::{Found, Limits, Server};
use kepler_protocol::{Revision, hub::Call};
use serde_json::{Value, json};
use support::{Project, edit, set};
use tungstenite::{Message, WebSocket, client::IntoClientRequest, http::HeaderValue};

/// Counts the bytes that this program has. So this file has only one test.
struct Counting;

static USED: AtomicUsize = AtomicUsize::new(0);
static MOST: AtomicUsize = AtomicUsize::new(0);

// SAFETY: `System` does all the work.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let used = USED.fetch_add(layout.size(), Relaxed) + layout.size();
        MOST.fetch_max(used, Relaxed);
        // SAFETY: the caller keeps the rules of `alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        USED.fetch_sub(layout.size(), Relaxed);
        // SAFETY: the caller keeps the rules of `dealloc`.
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

const MIB: usize = 1 << 20;
const AT_ONCE: usize = 4;

/// The most bytes that this program had more while `run` ran.
fn most_during(run: impl FnOnce()) -> usize {
    let before = USED.load(Relaxed);
    MOST.store(before, Relaxed);
    run();
    MOST.load(Relaxed) - before
}

/// A call with a value of many small objects, as text. Parsed, it is many times larger.
fn large_call() -> String {
    let placeholder = "a value that comes later";
    let request = edit(
        Revision(0),
        &[],
        vec![set("a.json#/x", json!(placeholder))],
        "a large edit",
    );
    let call = Call {
        id: 1,
        session: None,
        request,
    };
    let items = vec![r#"{"a":0}"#; MIB / 8].join(",");
    let text = serde_json::to_string(&call).unwrap();
    text.replace(&format!("\"{placeholder}\""), &format!("[{items}]"))
}

fn connect(project: &Project, address: std::net::SocketAddr) -> WebSocket<TcpStream> {
    let known: Value = project.json(".kepler/local/address.json").unwrap();
    let mut request = format!("ws://{address}/").into_client_request().unwrap();
    let token = format!("Bearer {}", known["token"].as_str().unwrap());
    let token = HeaderValue::from_str(&token).unwrap();
    request.headers_mut().insert("authorization", token);
    let stream = TcpStream::connect(address).unwrap();
    tungstenite::client::client(request, stream).unwrap().0
}

fn ask(socket: &mut WebSocket<TcpStream>, text: &str) {
    socket.send(Message::text(text)).unwrap();
    let reply: Value = serde_json::from_str(socket.read().unwrap().to_text().unwrap()).unwrap();
    // Parsed, and then refused without a session.
    assert_eq!(reply["result"]["Err"]["code"], "noSession", "{reply}");
}

#[test]
fn the_hub_parses_one_large_call_at_a_time() {
    let member = json!({ "agent": "ada", "roles": ["author"], "writes": ["**"] });
    let config = json!({ "members": [member] }).to_string();
    let project = Project::new(&[(".kepler/hub.json", &config)]);
    let Ok(Found::Here(server)) = Server::start(&project.root, Limits::default(), None) else {
        panic!("another hub runs")
    };
    let address = server.address();
    thread::spawn(move || server.run());
    let text = large_call();
    assert!(text.len() > MIB, "{}", text.len());
    let mut sockets: Vec<_> = (0..AT_ONCE).map(|_| connect(&project, address)).collect();

    let one = most_during(|| ask(&mut sockets[0], &text));
    assert!(one > 20 * MIB, "parsing it takes {one} bytes");
    let start = Barrier::new(AT_ONCE);
    let many = most_during(|| {
        thread::scope(|scope| {
            for socket in &mut sockets {
                let (start, text) = (&start, &text);
                scope.spawn(move || {
                    start.wait();
                    ask(socket, text);
                });
            }
        });
    });
    // Each connection has its text, but only one is parsed.
    assert!(
        many < one + one / 2,
        "one took {one} bytes, {AT_ONCE} took {many}"
    );
}
