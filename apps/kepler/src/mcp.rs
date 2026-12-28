//! `kepler mcp`: the hub as tools for an agent, over the Model Context Protocol.
//!
//! The agent's program starts this and talks to it over the standard streams, one JSON message per
//! line. This speaks [2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28), where
//! each request says its version. Programs that begin with `initialize` get the version before it.
//!
//! **State.** The protocol has no sessions. The hub has: this process works for one agent, and the
//! agent's session ends with it.
//!
//! **Threads.** One reads messages. It never waits for the hub, for a tool or for the client to read,
//! so it always hears a cancellation and the end. One runs the tools in order and writes their
//! results. A `wait` gets one of its own. One writes what the reader answers itself.
//!
//! **Cancelling.** A call that is cancelled before it starts never runs. One that already runs goes
//! on to its end, because the hub may have it. Then its change is there, and only the answer is not.
//!
//! **News** counts as heard once a result with it was written, never before. So nothing is lost
//! with a cancelled call.

mod blocks;
mod fields;
mod member;
mod text;
mod tools;

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, BufRead, Read, Write},
    process::{self, ExitCode},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
        mpsc::{Receiver, Sender, SyncSender, TrySendError, channel, sync_channel},
    },
    thread,
    time::Duration,
};

use kepler_hub::{MAX_MESSAGE, Remote};
use kepler_protocol::Sequence;
use lexopt::{Arg, Parser, ValueExt};
use serde_json::{Map, Value, json};

use crate::hub::{USED_WRONG, find_hub, parse_agent};
use member::{Answer, Member};
use tools::Tool;

const USAGE: &str = "usage: kepler mcp --as <agent> [--project <folder>]

Gives an agent the hub as tools. The agent's program starts this and talks to it over the standard
input and output, with the Model Context Protocol. The hub must run: `kepler hub serve`.

  --as <agent>         who the agent is, or KEPLER_AGENT. `.kepler/hub.json` must list it. Each
                       agent that runs needs a name of its own
  --project <folder>   the project. Otherwise this folder, or the next one above it with a
                       .kepler/hub.json

For a hub on another machine, which needs no project here. `audit`, `retro` and a `block` from a
folder of the project, such as `registry`, go through it, in a session:
  --hub <host>:<port>  where it is, or KEPLER_HUB
  --token-file <file>  who you are there, or KEPLER_TOKEN_FILE. Only you may be able to read the
                       file. KEPLER_TOKEN can also hold the token itself
  --fingerprint <hex>  the only certificate to trust, or KEPLER_HUB_FINGERPRINT. Otherwise it is
                       one that this machine trusts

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
/// Calls that wait for their turn. More are refused, because the reader can't wait for a place.
const QUEUE: usize = 32;
/// The most bytes of the reader's answers that the client may leave unread. Then it is gone.
const UNREAD: usize = 16 << 20;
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
    let (answers, lines) = channel();
    let writer = thread::spawn({
        let desk = Arc::clone(&desk);
        move || desk.write_answers(&lines)
    });
    let mut reader = Reader {
        desk: Arc::clone(&desk),
        legacy: false,
        queue,
        answers,
    };
    let end = reader.read(&mut io::stdin().lock());
    desk.cancel_waits();
    // Lets the other two finish.
    drop(reader);
    desk.leave(move |member| {
        let _ = worker.join();
        // Before what needs a client that still reads.
        member.leave();
        let _ = writer.join();
        if let Err(e) = end {
            eprintln!("can't read the standard input: {e}");
        }
    })
}

/// Claude Code ends a server with SIGINT, and kills it half a second later.
#[cfg(unix)]
fn leave_on_signal(desk: &Arc<Desk>) -> io::Result<()> {
    use signal_hook::{consts::TERM_SIGNALS, iterator::Signals};
    let mut signals = Signals::new(TERM_SIGNALS)?;
    let desk = Arc::clone(desk);
    let wait = move || {
        if signals.forever().next().is_some() {
            desk.quit();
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
    let (mut agent, mut project, mut remote) = (None, None, Remote::default());
    while let Some(arg) = args.next().map_err(|e| e.to_string())? {
        match arg {
            Arg::Long("help") | Arg::Short('h') => return Ok(None),
            Arg::Long("as") => agent = Some(value(&mut args)?.string().map_err(|e| e.to_string())?),
            Arg::Long("project") => project = Some(value(&mut args)?.into()),
            Arg::Long("hub") => {
                remote.hub = Some(value(&mut args)?.string().map_err(|e| e.to_string())?);
            }
            Arg::Long("token-file") => remote.token_file = Some(value(&mut args)?.into()),
            Arg::Long("fingerprint") => {
                remote.fingerprint = Some(value(&mut args)?.string().map_err(|e| e.to_string())?);
            }
            other => return Err(other.unexpected().to_string()),
        }
    }
    let agent = parse_agent(agent).map_err(|e| e.1)?;
    let hub = find_hub(project, remote).map_err(|e| e.1)?;
    Ok(Some(Member::new(hub, agent)))
}

/// A request that has no answer yet.
struct Call {
    id: Value,
    /// `None` for a tool that the hub doesn't know.
    tool: Option<kepler_protocol::hub::Tool>,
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

/// What the threads share.
struct Desk {
    member: Arc<Member>,
    open: Mutex<BTreeMap<String, Arc<Call>>>,
    /// Held from the look at what the agent has until the next result is written. That can take as
    /// long as the client wants, so the reader never asks for it.
    out: Mutex<Outbox>,
    /// Bytes of the reader's answers that aren't written yet.
    unread: AtomicUsize,
    /// Nobody is there for the calls that didn't start yet.
    quits: AtomicBool,
}

/// The side of the thread that reads. Nothing in here may block.
struct Reader {
    desk: Arc<Desk>,
    /// The client began with `initialize`.
    legacy: bool,
    queue: SyncSender<Order>,
    answers: Sender<String>,
}

/// A message whose envelope is right.
enum Message {
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    /// An answer, or a broken notification. Neither may get an answer.
    Nothing,
}

/// Checks all of the envelope, before anything acts on a part of it. An error has the id, if that
/// one is right.
fn open_envelope(text: &[u8]) -> Result<Message, (Option<Value>, Wrong)> {
    let message = serde_json::from_slice::<Value>(text)
        .map_err(|e| (None, wrong(BAD_JSON, format!("this isn't JSON: {e}"))))?;
    let Value::Object(mut message) = message else {
        let why = "expected one JSON-RPC message, which is an object. There are no batches";
        return Err((None, wrong(BAD_REQUEST, why)));
    };
    let is_answer = message.contains_key("result") || message.contains_key("error");
    if is_answer && !message.contains_key("method") {
        return Ok(Message::Nothing);
    }
    let id = message.remove("id");
    if !matches!(&id, None | Some(Value::String(_)))
        && !id.as_ref().is_some_and(|id| id.is_i64() || id.is_u64())
    {
        let why = "an id is a string or an integer";
        return Err((None, wrong(BAD_REQUEST, why)));
    }
    let Some(Value::String(method)) = message.remove("method") else {
        let why = "expected a request or a notification, with a `method` that is a string";
        return Err((id, wrong(BAD_REQUEST, why)));
    };
    let params = message.remove("params");
    let why = if message.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        Some("`jsonrpc` must be \"2.0\"")
    } else if is_answer {
        Some("a request has no `result` and no `error`")
    } else if !matches!(params, None | Some(Value::Object(_))) {
        Some("`params` is an object")
    } else {
        None
    };
    let params = params.unwrap_or_else(|| Value::Object(Map::new()));
    match (id, why) {
        (Some(id), None) => Ok(Message::Request { id, method, params }),
        (None, None) => Ok(Message::Notification { method, params }),
        (None, Some(_)) => Ok(Message::Nothing),
        (id, Some(why)) => Err((id, wrong(BAD_REQUEST, why))),
    }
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

impl Reader {
    /// Takes messages until the client closes its end.
    fn read(&mut self, from: &mut impl BufRead) -> io::Result<()> {
        loop {
            match read_line(from)? {
                Line::End => return Ok(()),
                Line::TooLong => {
                    let why = format!("a message has at most {MAX_LINE} bytes");
                    self.refuse(None, wrong(BAD_REQUEST, why));
                }
                Line::Text(text) if text.trim_ascii().is_empty() => {}
                Line::Text(text) => self.take(&text),
            }
        }
    }

    fn take(&mut self, text: &[u8]) {
        let (id, method, params) = match open_envelope(text) {
            Ok(Message::Request { id, method, params }) => (id, method, params),
            Ok(Message::Notification { method, params }) => {
                if method == "notifications/cancelled" {
                    self.desk.cancel(&params["requestId"]);
                }
                return;
            }
            Ok(Message::Nothing) => return,
            Err((id, wrong)) => return self.refuse(id.as_ref(), wrong),
        };
        match self.answer(&id, &method, &params, text) {
            Ok(Some(result)) => self.reply(&id, &result),
            // A tool answers later.
            Ok(None) => {}
            Err(wrong) => self.refuse(Some(&id), wrong),
        }
    }

    fn answer(
        &mut self,
        id: &Value,
        method: &str,
        params: &Value,
        text: &[u8],
    ) -> Result<Option<Value>, Wrong> {
        let modern = self.is_modern(method, params)?;
        let result = match method {
            "initialize" if !modern => {
                let asked = params["protocolVersion"].as_str();
                let asked = asked
                    .ok_or_else(|| wrong(BAD_PARAMS, "`initialize` needs a `protocolVersion`"))?;
                let known = LEGACY.into_iter().find(|version| *version == asked);
                self.legacy = true;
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
                self.call(id, modern, params, text)?;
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
            Value::Null if method == "initialize" || self.legacy => Ok(false),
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

    fn call(&self, id: &Value, modern: bool, params: &Value, text: &[u8]) -> Result<(), Wrong> {
        let name = params["name"].as_str();
        let name = name.ok_or_else(|| wrong(BAD_PARAMS, "`tools/call` needs a `name`"))?;
        // Serde would take a list for the fields in their order.
        if !matches!(params["arguments"], Value::Null | Value::Object(_)) {
            return Err(wrong(BAD_PARAMS, "`arguments` is an object"));
        }
        let tool = tools::parse(name, text, &self.desk.member.agent)
            .ok_or_else(|| wrong(BAD_PARAMS, "there is no such tool"))?;
        let mut open = lock(&self.desk.open);
        if open.contains_key(&id.to_string()) {
            return Err(wrong(
                BAD_REQUEST,
                "this id belongs to a call that still runs",
            ));
        }
        let is_wait = matches!(tool, Ok(Tool::Wait(_)));
        if is_wait && open.values().any(|call| call.is_wait) {
            drop(open);
            let why = "another `wait` runs already. It brings the news. Go on with other work";
            self.reply(id, &tool_result(why, true, modern));
            return Ok(());
        }
        let call = Arc::new(Call {
            id: id.clone(),
            tool: serde_json::from_value(json!(name)).ok(),
            modern,
            is_wait,
            cancelled: AtomicBool::new(false),
        });
        open.insert(id.to_string(), Arc::clone(&call));
        drop(open);
        let begun = match tool {
            Ok(Tool::Wait(seconds)) => {
                let desk = Arc::clone(&self.desk);
                let wait = move || {
                    let is_cancelled = || call.cancelled.load(SeqCst);
                    let give = |answer, is_over| desk.give(&call, answer, is_over);
                    desk.member.wait(seconds, is_cancelled, give);
                };
                let begun = thread::Builder::new().spawn(wait).map(drop);
                begun.map_err(|e| format!("this machine has no room for a `wait`: {e}"))
            }
            tool => match self.queue.try_send((call, tool)) {
                Ok(()) => Ok(()),
                Err(TrySendError::Full(_)) => Err(format!(
                    "{QUEUE} calls wait for their turn already, so this one was refused. Nothing \
                     of it was done. Call it again after some of the others have a result"
                )),
                // The process can't go on without the worker.
                Err(TrySendError::Disconnected(_)) => self.desk.quit(),
            },
        };
        if let Err(why) = begun {
            lock(&self.desk.open).remove(&id.to_string());
            self.reply(id, &tool_result(&why, true, modern));
        }
        Ok(())
    }

    fn reply(&self, id: &Value, result: &Value) {
        self.post(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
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
        self.post(&answer);
    }

    /// Leaves an answer to the writer.
    fn post(&self, message: &Value) {
        let line = message.to_string();
        let unread = self.desk.unread.fetch_add(line.len(), SeqCst);
        // Whoever asks this much and reads nothing would fill the memory.
        if unread > UNREAD || self.answers.send(line).is_err() {
            self.desk.quit();
        }
    }
}

impl Desk {
    fn new(member: Member) -> Self {
        Self {
            member: Arc::new(member),
            open: Mutex::default(),
            out: Mutex::default(),
            unread: AtomicUsize::new(0),
            quits: AtomicBool::new(false),
        }
    }

    /// Runs the tools, one after the other.
    fn work(&self, orders: &Receiver<Order>) {
        for (call, tool) in orders {
            if call.cancelled.load(SeqCst) || self.quits.load(SeqCst) {
                continue;
            }
            let answer = match tool {
                Ok(tool) => self.member.run(tool),
                Err(why) => Answer::turned_down(why),
            };
            let answer = self.member.report(call.tool, answer);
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
            let result = tool_result(&text, answer.failed, call.modern);
            let message = json!({ "jsonrpc": "2.0", "id": call.id, "result": result });
            self.write_line(&message.to_string());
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

    /// Writes what the reader answers.
    fn write_answers(&self, answers: &Receiver<String>) {
        for line in answers {
            self.write_line(&line);
            self.unread.fetch_sub(line.len(), SeqCst);
        }
    }

    /// Without anybody who reads this, there is nobody left to work for.
    fn write_line(&self, message: &str) {
        let mut out = io::stdout().lock();
        if writeln!(out, "{message}")
            .and_then(|()| out.flush())
            .is_err()
        {
            drop(out);
            self.quit();
        }
    }

    /// Ends the session and the process, without the calls that didn't start yet.
    fn quit(&self) -> ! {
        self.quits.store(true, SeqCst);
        self.leave(Member::leave)
    }

    /// Ends the process after this, or without it if it takes too long.
    fn leave(&self, goodbye: impl FnOnce(&Member) + Send + 'static) -> ! {
        let member = Arc::clone(&self.member);
        let (done, end) = channel();
        // On a thread of its own, because a hub that hangs must not keep this process.
        let _ = thread::Builder::new().spawn(move || {
            goodbye(&member);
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

fn tool_result(text: &str, failed: bool, modern: bool) -> Value {
    let content = json!([{ "type": "text", "text": text }]);
    finish(json!({ "content": content, "isError": failed }), modern)
}

fn finish(mut result: Value, modern: bool) -> Value {
    if modern {
        result["resultType"] = json!("complete");
        result["_meta"] = json!({ SERVER_KEY: server() });
    }
    result
}
