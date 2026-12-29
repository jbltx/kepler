//! An agent's program, such as Claude Code, that uses the hub as tools over the real protocol.

use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, Stdio},
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, RecvTimeoutError, channel},
    },
    thread,
    time::Duration,
};

use serde_json::{Value, json};

use super::Project;

pub const LONG: Duration = Duration::from_secs(60);

/// The program of an agent, such as Claude Code.
pub struct Client {
    pub child: Child,
    pub to: Option<ChildStdin>,
    pub from: Receiver<Value>,
    /// The client reads nothing while a test holds this.
    pub ears: Arc<Mutex<()>>,
    /// Closes when the program is gone.
    ended: Receiver<()>,
    /// Closes when the client no longer reads the program's output.
    reading: Receiver<()>,
    pub ids: u64,
    pub modern: bool,
}

pub fn meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
    })
}

/// Ends it as an agent's program does, so that it can say goodbye. A program that is killed leaves no
/// trace of the lines that it ran, and they would count as untested.
impl Drop for Client {
    fn drop(&mut self) {
        drop(self.to.take());
        let end = std::time::Instant::now() + LONG;
        let ended = loop {
            // Its output closes when it ends.
            match self
                .from
                .recv_timeout(end.saturating_duration_since(std::time::Instant::now()))
            {
                Ok(_) => {}
                Err(e) => break e == RecvTimeoutError::Disconnected,
            }
        };
        if !ended || thread::panicking() {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

impl Client {
    pub fn new(project: &Project, agent: &str) -> Self {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_kepler"));
        command.args(["mcp", "--as", agent, "--project"]);
        command.arg(&project.root);
        Self::run(command)
    }

    pub fn run(mut command: std::process::Command) -> Self {
        command.current_dir("/");
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        command.stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        let (lines, from) = channel();
        let ears = Arc::new(Mutex::new(()));
        let hears = Arc::clone(&ears);
        let (still, reading) = channel::<()>();
        thread::spawn(move || {
            // Declared before the output, so it closes after the output is closed.
            let _still = still;
            for line in out.lines().map_while(Result::ok) {
                drop(hears.lock());
                // Nothing but the protocol comes here.
                let message: Value = serde_json::from_str(&line).unwrap();
                assert_eq!(message["jsonrpc"], "2.0");
                if lines.send(message).is_err() {
                    return;
                }
            }
        });
        // The system closes this one with the program, even if nobody reads the answers.
        let mut errors = child.stderr.take().unwrap();
        let (running, ended) = channel::<()>();
        thread::spawn(move || {
            let _ = std::io::copy(&mut errors, &mut std::io::stderr());
            drop(running);
        });
        Self {
            to: child.stdin.take(),
            child,
            from,
            ears,
            ended,
            reading,
            ids: 0,
            modern: true,
        }
    }

    /// With a session.
    pub fn started(project: &Project, agent: &str) -> Self {
        let mut client = Self::new(project, agent);
        let brief = client.ok("start", json!({ "goal": format!("the goal of {agent}") }));
        assert!(brief.contains("you work here as"), "{brief}");
        client
    }

    pub fn write(&mut self, bytes: &[u8]) {
        let to = self.to.as_mut().unwrap();
        to.write_all(bytes).unwrap();
        to.write_all(b"\n").unwrap();
    }

    pub fn read(&self) -> Value {
        self.from.recv_timeout(LONG).expect("no answer")
    }

    /// Sends a request and gives its id.
    pub fn send(&mut self, method: &str, mut params: Value) -> u64 {
        self.ids += 1;
        if self.modern {
            params["_meta"] = meta();
        }
        let request =
            json!({ "jsonrpc": "2.0", "id": self.ids, "method": method, "params": params });
        self.write(request.to_string().as_bytes());
        self.ids
    }

    pub fn ask(&mut self, method: &str, params: Value) -> Value {
        let id = self.send(method, params);
        let answer = self.read();
        assert_eq!(answer["id"], id, "{answer}");
        answer
    }

    pub fn start_call(&mut self, tool: &str, arguments: Value) -> u64 {
        self.send(
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        )
    }

    /// Whether a tool failed, and its text.
    pub fn call(&mut self, tool: &str, arguments: Value) -> (bool, String) {
        let id = self.start_call(tool, arguments);
        self.result(id)
    }

    pub fn result(&self, id: u64) -> (bool, String) {
        let answer = self.read();
        assert_eq!(answer["id"], id, "{answer}");
        let result = &answer["result"];
        let text = result["content"][0]["text"].as_str();
        let text = text.unwrap_or_else(|| panic!("{answer}")).to_owned();
        (result["isError"].as_bool().unwrap(), text)
    }

    pub fn ok(&mut self, tool: &str, arguments: Value) -> String {
        let (failed, text) = self.call(tool, arguments);
        assert!(!failed, "{tool}: {text}");
        text
    }

    pub fn fails(&mut self, tool: &str, arguments: Value) -> String {
        let (failed, text) = self.call(tool, arguments);
        assert!(failed, "{tool}: {text}");
        text
    }

    pub fn cancel(&mut self, id: u64) {
        let params = json!({ "requestId": id });
        let note =
            json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": params });
        self.write(note.to_string().as_bytes());
    }

    /// Closes its end of the program's output, as a client that is gone does. The program learns it
    /// at its next write, so one more answer must come after this, or it waits for input forever.
    pub fn stops_reading(&mut self) {
        let (_, nobody) = channel();
        drop(std::mem::replace(&mut self.from, nobody));
        // The client notices only when an answer comes. Answers that the program writes before then
        // still fit in the pipe, so the program can't notice.
        self.send("tools/list", json!({}));
        let stopped = self.reading.recv_timeout(LONG);
        assert_eq!(
            stopped,
            Err(RecvTimeoutError::Disconnected),
            "it still reads"
        );
    }

    pub fn ends(&mut self) {
        assert!(self.ends_within(LONG), "it doesn't end");
    }

    /// Whether it ends in time. If not, it still runs, and dropping this kills it.
    pub fn ends_within(&mut self, limit: Duration) -> bool {
        if self.ended.recv_timeout(limit) == Err(RecvTimeoutError::Disconnected) {
            self.child.wait().unwrap();
            return true;
        }
        // Another program can hold a copy of its errors open.
        self.child.try_wait().unwrap().is_some()
    }
}

/// What stands after some words, up to the next space or line.
pub fn after<'a>(text: &'a str, words: &str) -> &'a str {
    let (_, rest) = text.split_once(words).unwrap_or_else(|| panic!("{text}"));
    rest.split([' ', '\n', ')']).next().unwrap()
}

pub fn revision(text: &str) -> u64 {
    after(text, "revision ").parse().unwrap()
}
