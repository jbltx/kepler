//! `kepler mcp`: the hub as tools for an agent, over the Model Context Protocol.
//!
//! The agent's program starts this and talks to it over the standard streams, one JSON message per
//! line. This speaks [2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28), where
//! each request says its version. Programs that begin with `initialize` get the version before it.
//!
//! **State.** The protocol has no sessions. The hub has: this process works for one agent, and the
//! agent's session ends with it.
//!
//! **Threads.** One reads messages, so that it always hears a cancellation and the end. One runs the
//! tools in order. A `wait` gets one of its own.
//!
//! **News** counts as heard once a result with it was written, never before. So nothing is lost
//! with a cancelled call.

mod member;
mod text;
mod tools;

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, BufRead, Read, Write},
    process::{self, ExitCode},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering::SeqCst},
        mpsc::{Receiver, SyncSender, channel, sync_channel},
    },
    thread,
    time::Duration,
};

use kepler_hub::MAX_MESSAGE;
use kepler_protocol::Sequence;
use lexopt::{Arg, Parser, ValueExt};
use serde_json::{Value, json};

use crate::hub::{USED_WRONG, find_project, parse_agent};
use member::{Answer, Member};
use tools::Tool;

const USAGE: &str = "usage: kepler mcp --as <agent> [--project <folder>]

Gives an agent the hub as tools. The agent's program starts this and talks to it over the standard
input and output, with the Model Context Protocol. The hub must run: `kepler hub serve`.

  --as <agent>         who the agent is, or KEPLER_AGENT. `.kepler/hub.json` must list it. Each
                       agent that runs needs a name of its own
  --project <folder>   the project. Otherwise this folder, or the next one above it with a
                       .kepler/hub.json

Claude Code:  claude mcp add kepler -- kepler mcp --as ada
Codex:        codex mcp add kepler -- kepler mcp --as bob";

/// The version where each request is complete.
const MODERN: &str = "2026-07-28";
/// Versions that begin with `initialize`, newest first.
const LEGACY: [&str; 2] = ["2025-11-25", "2025-06-18"];

const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES_KEY: &str = "io.modelcontextprotocol/clientCapabilities";
const SERVER_KEY: &str = "io.modelcontextprotocol/serverInfo";

const BAD_JSON: i32 = -32700;
const BAD_REQUEST: i32 = -32600;
const NO_METHOD: i32 = -32601;
const BAD_PARAMS: i32 = -32602;
const BAD_VERSION: i32 = -32022;

/// The most bytes in one message. The hub adds a little around an edit and has a limit too.
const MAX_LINE: usize = MAX_MESSAGE - (4 << 10);
/// Calls that wait for their turn. Then this reads no more until one is done.
const QUEUE: usize = 32;
/// How long the last calls and the goodbye may take. Then the hub's lease ends the session.
const GOODBYE: Duration = Duration::from_secs(2);

pub fn run(args: Parser) -> ExitCode {
    let member = match options(args) {
        Ok(Some(member)) => member,
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(why) => {
            eprintln!("{why}\n\n{USAGE}");
            return ExitCode::from(USED_WRONG);
        }
    };
    let desk = Arc::new(Desk::new(member));
    if let Err(e) = leave_on_signal(&desk) {
        eprintln!("the session may stay open for a while after a signal: {e}");
    }

    let (queue, orders) = sync_channel(QUEUE);
    let worker = thread::spawn({
        let desk = Arc::clone(&desk);
        move || desk.work(&orders)
    });
    if let Err(e) = desk.read(&mut io::stdin().lock(), &queue) {
        eprintln!("can't read the standard input: {e}");
    }
    desk.cancel_waits();
    drop(queue);
    desk.leave(Some(worker))
}

/// Claude Code ends a server with SIGINT, and kills it half a second later.
#[cfg(unix)]
fn leave_on_signal(desk: &Arc<Desk>) -> io::Result<()> {
    use signal_hook::{consts::TERM_SIGNALS, iterator::Signals};
    let mut signals = Signals::new(TERM_SIGNALS)?;
    let desk = Arc::clone(desk);
    let wait = move || {
        if signals.forever().next().is_some() {
            desk.leave(None);
        }
    };
    thread::Builder::new().spawn(wait).map(drop)
}

/// There, a client closes our input.
#[cfg(not(unix))]
fn leave_on_signal(_: &Arc<Desk>) -> io::Result<()> {
    Ok(())
}

/// `None` if somebody only wants to know how to use this.
fn options(mut args: Parser) -> Result<Option<Member>, String> {
    let value = |args: &mut Parser| args.value().map_err(|e| e.to_string());
    let (mut agent, mut project) = (None, None);
    while let Some(arg) = args.next().map_err(|e| e.to_string())? {
        match arg {
            Arg::Long("help") | Arg::Short('h') => return Ok(None),
            Arg::Long("as") => agent = Some(value(&mut args)?.string().map_err(|e| e.to_string())?),
            Arg::Long("project") => project = Some(value(&mut args)?.into()),
            other => return Err(other.unexpected().to_string()),
        }
    }
    let agent = parse_agent(agent).map_err(|e| e.1)?;
    let project = find_project(project).map_err(|e| e.to_string())?;
    Ok(Some(Member::new(project, agent)))
}

/// A request that has no answer yet.
struct Call {
    id: Value,
    modern: bool,
    is_wait: bool,
    cancelled: AtomicBool,
}

type Order = (Arc<Call>, Result<Tool, String>);

/// An error of the protocol, not of a tool.
struct Wrong(i32, String, Option<Value>);

fn wrong(code: i32, why: impl Into<String>) -> Wrong {
    Wrong(code, why.into(), None)
}

#[derive(Default)]
struct Outbox {
    /// News that the agent has.
    shown: BTreeSet<Sequence>,
}

struct Desk {
    member: Arc<Member>,
    /// The client began with `initialize`.
    legacy: AtomicBool,
    open: Mutex<BTreeMap<String, Arc<Call>>>,
    /// Whoever has this writes to the standard output.
    out: Mutex<Outbox>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

enum Line {
    Text(Vec<u8>),
    TooLong,
    End,
}

/// Never holds more than one message, however long the line is.
fn read_line(from: &mut impl BufRead) -> io::Result<Line> {
    let mut text = Vec::new();
    let most = MAX_LINE as u64 + 1;
    from.by_ref().take(most).read_until(b'\n', &mut text)?;
    if text.is_empty() {
        return Ok(Line::End);
    }
    if text.len() > MAX_LINE && !text.ends_with(b"\n") {
        drop(text);
        from.skip_until(b'\n')?;
        return Ok(Line::TooLong);
    }
    Ok(Line::Text(text))
}

impl Desk {
    fn new(member: Member) -> Self {
        Self {
            member: Arc::new(member),
            legacy: AtomicBool::new(false),
            open: Mutex::default(),
            out: Mutex::default(),
        }
    }

    /// Takes messages until the client closes its end.
    fn read(
        self: &Arc<Self>,
        from: &mut impl BufRead,
        queue: &SyncSender<Order>,
    ) -> io::Result<()> {
        loop {
            match read_line(from)? {
                Line::End => return Ok(()),
                Line::TooLong => {
                    let why = format!("a message has at most {MAX_LINE} bytes");
                    self.refuse(None, wrong(BAD_REQUEST, why));
                }
                Line::Text(text) if text.trim_ascii().is_empty() => {}
                Line::Text(text) => self.take(&text, queue),
            }
        }
    }

    fn take(self: &Arc<Self>, text: &[u8], queue: &SyncSender<Order>) {
        let message = match serde_json::from_slice::<Value>(text) {
            Ok(message) => message,
            Err(e) => return self.refuse(None, wrong(BAD_JSON, format!("this isn't JSON: {e}"))),
        };
        let id = match message.get("id") {
            None => None,
            Some(id) if id.is_string() || id.is_i64() || id.is_u64() => Some(id),
            Some(_) => {
                let why = "an id is a string or an integer";
                return self.refuse(None, wrong(BAD_REQUEST, why));
            }
        };
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            let is_reply = message.get("result").or(message.get("error")).is_some();
            // This asks nothing, so there is nothing to answer.
            if !is_reply {
                let why = "expected one JSON-RPC request or notification with a `method`";
                self.refuse(id, wrong(BAD_REQUEST, why));
            }
            return;
        };
        let params = message.get("params").unwrap_or(&Value::Null);
        let Some(id) = id else {
            if method == "notifications/cancelled" {
                self.cancel(&params["requestId"]);
            }
            return;
        };
        match self.answer(id, method, params, text, queue) {
            Ok(Some(result)) => {
                self.write(&json!({ "jsonrpc": "2.0", "id": id, "result": result }))
            }
            // A tool answers later.
            Ok(None) => {}
            Err(wrong) => self.refuse(Some(id), wrong),
        }
    }

    fn answer(
        self: &Arc<Self>,
        id: &Value,
        method: &str,
        params: &Value,
        text: &[u8],
        queue: &SyncSender<Order>,
    ) -> Result<Option<Value>, Wrong> {
        let modern = self.is_modern(method, params)?;
        let result = match method {
            "initialize" if !modern => {
                let asked = params["protocolVersion"].as_str();
                let asked = asked
                    .ok_or_else(|| wrong(BAD_PARAMS, "`initialize` needs a `protocolVersion`"))?;
                let known = LEGACY.into_iter().find(|version| *version == asked);
                self.legacy.store(true, SeqCst);
                json!({
                    "protocolVersion": known.unwrap_or(LEGACY[0]),
                    "capabilities": { "tools": {} },
                    "serverInfo": server(),
                    "instructions": tools::INSTRUCTIONS,
                })
            }
            "ping" if !modern => json!({}),
            "server/discover" if modern => cacheable(json!({
                "supportedVersions": [MODERN],
                "capabilities": { "tools": {} },
                "instructions": tools::INSTRUCTIONS,
            })),
            "tools/list" => {
                let tools = json!({ "tools": tools::list() });
                if modern { cacheable(tools) } else { tools }
            }
            "tools/call" => {
                self.call(id, modern, params, text, queue)?;
                return Ok(None);
            }
            _ => return Err(wrong(NO_METHOD, "this server doesn't have that method")),
        };
        Ok(Some(finish(result, modern)))
    }

    /// Whether a request is of the version without a handshake.
    fn is_modern(&self, method: &str, params: &Value) -> Result<bool, Wrong> {
        let meta = &params["_meta"];
        match &meta[VERSION_KEY] {
            Value::Null if method == "initialize" || self.legacy.load(SeqCst) => Ok(false),
            Value::String(version) if version == MODERN => {
                if meta[CAPABILITIES_KEY].is_object() {
                    return Ok(true);
                }
                let why = format!("`_meta` needs `{CAPABILITIES_KEY}`");
                Err(wrong(BAD_PARAMS, why))
            }
            Value::String(version) => Err(Wrong(
                BAD_VERSION,
                "Unsupported protocol version".into(),
                Some(json!({ "supported": [MODERN], "requested": version })),
            )),
            _ => Err(wrong(
                BAD_PARAMS,
                format!("`_meta` needs `{VERSION_KEY}`, or begin with `initialize`"),
            )),
        }
    }

    fn call(
        self: &Arc<Self>,
        id: &Value,
        modern: bool,
        params: &Value,
        text: &[u8],
        queue: &SyncSender<Order>,
    ) -> Result<(), Wrong> {
        let name = params["name"].as_str();
        let name = name.ok_or_else(|| wrong(BAD_PARAMS, "`tools/call` needs a `name`"))?;
        // Serde would take a list for the fields in their order.
        if !matches!(params["arguments"], Value::Null | Value::Object(_)) {
            return Err(wrong(BAD_PARAMS, "`arguments` is an object"));
        }
        let tool = tools::parse(name, text, &self.member.agent)
            .ok_or_else(|| wrong(BAD_PARAMS, "there is no such tool"))?;
        let mut open = lock(&self.open);
        if open.contains_key(&id.to_string()) {
            return Err(wrong(
                BAD_REQUEST,
                "this id belongs to a call that still runs",
            ));
        }
        let is_wait = matches!(tool, Ok(Tool::Wait(_)));
        let second = is_wait && open.values().any(|call| call.is_wait);
        let call = Arc::new(Call {
            id: id.clone(),
            modern,
            is_wait: is_wait && !second,
            cancelled: AtomicBool::new(false),
        });
        open.insert(id.to_string(), Arc::clone(&call));
        drop(open);
        match tool {
            Ok(Tool::Wait(_)) if second => {
                let why = "another `wait` runs already. It brings the news. Go on with other work";
                self.give(&call, Answer::failed(why), true);
            }
            Ok(Tool::Wait(seconds)) => {
                let desk = Arc::clone(self);
                let waiting = Arc::clone(&call);
                let wait = move || {
                    let is_cancelled = || waiting.cancelled.load(SeqCst);
                    let give = |answer, is_over| desk.give(&waiting, answer, is_over);
                    desk.member.wait(seconds, is_cancelled, give);
                };
                if let Err(e) = thread::Builder::new().spawn(wait) {
                    let why = format!("this machine has no room for a `wait`: {e}");
                    self.give(&call, Answer::failed(why), true);
                }
            }
            tool => {
                // It only fails if the worker is gone, and the process can't go on without it.
                if queue.send((call, tool)).is_err() {
                    self.leave(None);
                }
            }
        }
        Ok(())
    }

    /// Runs the tools, one after the other.
    fn work(&self, orders: &Receiver<Order>) {
        for (call, tool) in orders {
            if call.cancelled.load(SeqCst) {
                continue;
            }
            let answer = match tool {
                Ok(tool) => self.member.run(tool),
                Err(why) => self.member.fail(why),
            };
            self.give(&call, answer, true);
        }
    }

    /// Answers a call, unless the client doesn't want it any more. If the call isn't over, an answer
    /// without news is `false`, and the call goes on.
    fn give(&self, call: &Call, mut answer: Answer, is_over: bool) -> bool {
        let mut out = lock(&self.out);
        if call.cancelled.load(SeqCst) {
            return true;
        }
        let heard = answer.heard.as_ref();
        // Other commands of this agent may have shown some of it.
        let seat = heard.and_then(|(session, _)| self.member.seat(session));
        answer.news.sort_by_key(|entry| entry.sequence);
        answer.news.dedup_by_key(|entry| entry.sequence);
        answer.news.retain(|entry| {
            let sequence = &entry.sequence;
            !out.shown.contains(sequence)
                && !seat
                    .as_ref()
                    .is_some_and(|seat| seat.heard.contains(sequence))
                && !answer.told.contains(sequence)
        });
        let (news, count) = text::news(&answer.news);
        let has_more = count < answer.news.len();
        answer.news.truncate(count);
        if !answer.news.is_empty() || is_over {
            if call.is_wait && answer.news.is_empty() && !answer.failed {
                answer.text = "no news in that time\n".into();
            }
            lock(&self.open).remove(&call.id.to_string());
            let text = text::result(&answer.text, &news, has_more);
            let result = json!({
                "content": [{ "type": "text", "text": text }],
                "isError": answer.failed,
            });
            let result = finish(result, call.modern);
            self.write_line(&json!({ "jsonrpc": "2.0", "id": call.id, "result": result }));
        }
        out.shown.extend(answer.told);
        out.shown
            .extend(answer.news.iter().map(|entry| entry.sequence));
        if let Some((session, next)) = answer.heard {
            let last = answer.news.last().map(|entry| entry.sequence);
            let cursor = last.filter(|last| has_more && *last < next).unwrap_or(next);
            if seat.is_some_and(|seat| seat.cursor < cursor) || !answer.news.is_empty() {
                self.member.remember(&session, &answer.news, cursor);
            }
        }
        !answer.news.is_empty() || is_over
    }

    fn cancel(&self, id: &Value) {
        if let Some(call) = lock(&self.open).remove(&id.to_string()) {
            call.cancelled.store(true, SeqCst);
        }
    }

    fn cancel_waits(&self) {
        for call in lock(&self.open).values().filter(|call| call.is_wait) {
            call.cancelled.store(true, SeqCst);
        }
    }

    fn refuse(&self, id: Option<&Value>, Wrong(code, message, data): Wrong) {
        let mut error = json!({ "code": code, "message": message });
        if let Some(data) = data {
            error["data"] = data;
        }
        let mut answer = json!({ "jsonrpc": "2.0", "error": error });
        // MCP has no `null` as an id.
        if let Some(id) = id {
            answer["id"] = id.clone();
        }
        self.write(&answer);
    }

    fn write(&self, message: &Value) {
        let _out = lock(&self.out);
        self.write_line(message);
    }

    /// Only for whoever has `out`. Without a reader, there is nobody left to work for.
    fn write_line(&self, message: &Value) {
        let mut out = io::stdout().lock();
        if writeln!(out, "{message}")
            .and_then(|()| out.flush())
            .is_err()
        {
            drop(out);
            self.leave(None);
        }
    }

    /// Finishes the work, ends the session and then the process.
    fn leave(&self, worker: Option<thread::JoinHandle<()>>) -> ! {
        let member = Arc::clone(&self.member);
        let (done, end) = channel();
        // On a thread of its own, because a hub that hangs must not keep this process.
        let _ = thread::Builder::new().spawn(move || {
            if let Some(worker) = worker {
                let _ = worker.join();
            }
            member.leave();
            let _ = done.send(());
        });
        let _ = end.recv_timeout(GOODBYE);
        process::exit(0)
    }
}

fn server() -> Value {
    json!({ "name": "kepler", "title": "Kepler hub", "version": env!("CARGO_PKG_VERSION") })
}

/// The tools only change with this program.
fn cacheable(mut result: Value) -> Value {
    result["ttlMs"] = json!(3_600_000);
    result["cacheScope"] = json!("public");
    result
}

fn finish(mut result: Value, modern: bool) -> Value {
    if modern {
        result["resultType"] = json!("complete");
        result["_meta"] = json!({ SERVER_KEY: server() });
    }
    result
}
