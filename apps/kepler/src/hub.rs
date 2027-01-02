//! `kepler hub`: how agents and people reach the hub of a project.
//!
//! Each command connects, asks one thing and ends. The hub knows that an agent is there from its
//! lease, not from a connection.

use std::{
    env,
    io::{self, IsTerminal, Read},
    net::SocketAddr,
    path::{Path, PathBuf},
    process::ExitCode,
    thread,
    time::{Duration, Instant},
};

use kepler_hub::{
    Access, Answer, CONFIG, Client, Fingerprint, Found, Limits, MAX_MESSAGE, Others, Remote,
    Server, Tokens, Trouble, is_name,
};
use kepler_protocol::{
    AgentId, Pattern, Revision, Sequence, SessionId, Text, ThreadId, VERSION,
    edit::Outcome,
    hub::{Code, Entry, Link, Recipient, Refusal, Reply, Request, Role},
};
use lexopt::{Arg, Parser};
use serde::de::DeserializeOwned;
use serde_json::json;

use crate::{
    audit, player,
    seat::Seat,
    show::{self, Format},
    workspace::{self, Inside},
};

const USAGE: &str = "usage: kepler hub <command>

  serve                          runs the hub of this project. Ends if one runs already
      --listen <ip>:<port>       lets agents on other machines in too, with TLS and a token each.
      --cert <pem> --key <pem>   Needs all three, and at least one `token add` before. The hub reads
                                 the certificate once, at its start
      --shared-address           all other machines seem to come from one address, such as behind
                                 Docker Desktop or a NAT. Turns off the limits of one address
  open --role <role> <goal>      starts a session, and ends the last one of this agent
  brief                          goal, tasks, claims, decisions, and what happened since the last call
  read <path>...                 values, such as `effects/burn.json#/period`
  edit                           changes values. Reads an edit from the standard input:
                                 {\"base\":3,\"reads\":[\"a.json#/x\"],\"why\":\"...\",
                                  \"changes\":[{\"do\":\"set\",\"path\":\"a.json#/y\",\"value\":1}]}
  say --to <whom> <text>         <whom> is agent:<name>, role:<role> or docs:<pattern>
      --thread <id>              answers in a thread
      --link <path>@<revision>   points at a value. Can come more than once
  fork                           starts a workspace: a copy of the project for this agent alone.
                                 `read` and `edit` go there until `submit` or `discard`
  submit <why>                   runs the playtests in `playtests/` on the result, then merges all
                                 edits of the workspace as one. Or tells the conflicts, or what a
                                 playtest found, and merges nothing.
                                 To settle those, send an `edit` with the new base that names each
                                 of their paths. It replaces what you had changed at them
  discard                        throws the workspace away
  playtest <scene>               plays a script on the game of the project, in the workspace if you
                                 are in one. Reads the script from the standard input:
                                 {\"steps\":[{\"set\":{\"Key.S\":1}},{\"advance\":1.6},{\"observe\":\"x\"},
                                  {\"expect\":\"player-1\",\"attributes\":{\"Health\":95},
                                   \"tags\":[\"State.Debuff.Burning\"],\"without\":[\"State.Dead\"]}]}
                                 `advance` is in seconds. An equal playtest isn't played twice
  wait [--seconds <n>]           waits for news for this agent, 600 seconds if you don't say
  close                          ends the session and releases its claims
  call                           sends any other request of the protocol from the standard input,
                                 such as {\"type\":\"claim\",\"what\":[\"effects/**\"],\"why\":\"...\",
                                 \"exclusive\":false}
  player                         plays the game for the hub, which starts this itself
  token add <agent>              makes the token that lets an agent in as itself, and prints it. The
                                 hub keeps only a hash, so nobody can see it again. To put it into a
                                 file: (umask 077; set -C; kepler hub token add ada > ada.token)
  token remove <agent>           withdraws it, and ends the connections that came with it
  token list                     who has one

  --as <agent>                   who you are. KEPLER_AGENT says it for all commands
  --project <folder>             the project. Otherwise this folder, or the next one above it with
                                 a .kepler/hub.json
  --hub <host>:<port>            a hub on another machine, or KEPLER_HUB. Then --project isn't needed
  --token-file <file>            the token for it, or KEPLER_TOKEN_FILE. Only you may be able to read
                                 the file. KEPLER_TOKEN can also hold the token itself
  --fingerprint <hex>            the only certificate to trust there, or KEPLER_HUB_FINGERPRINT.
                                 Otherwise it is one that this machine trusts
  --json, --text                 how to print. Otherwise text on a terminal, and JSON elsewhere

Roles: author, reviewer, coordinator, player.

Exit codes:
  0  done. For `wait`: there is news
  1  the hub refused it, or something failed, such as a playtest
  2  wrong arguments or input. Nothing was sent
  3  no hub, or it went away before it answered. Then the request may have happened
  4  no session: none was opened, its lease ran out, or the hub started again. Run `open`, then
     `brief`
  5  `wait`: no news in that time
  6  `edit`, `submit`: a conflict, or a playtest failed. Nothing was applied

`wait` remembers how far it got, so nothing is lost between two of them. If the hub stops, it waits
for the next one and then ends with 4, because claims end with the hub.";

const DONE: u8 = 0;
const FAILED: u8 = 1;
pub const USED_WRONG: u8 = 2;
const NO_HUB: u8 = 3;
const NO_SESSION: u8 = 4;
const NO_NEWS: u8 = 5;
const NOT_APPLIED: u8 = 6;

/// Why a command didn't get an answer to print.
pub struct Failure(u8, pub String);

type Result<T> = std::result::Result<T, Failure>;

impl From<io::Error> for Failure {
    fn from(e: io::Error) -> Self {
        Self(FAILED, e.to_string())
    }
}

impl From<Trouble> for Failure {
    fn from(trouble: Trouble) -> Self {
        Self(NO_HUB, trouble.to_string())
    }
}

impl From<lexopt::Error> for Failure {
    fn from(e: lexopt::Error) -> Self {
        wrong(e)
    }
}

fn wrong(why: impl ToString) -> Failure {
    Failure(USED_WRONG, why.to_string())
}

pub fn run(args: Parser) -> ExitCode {
    let code = Options::parse(args).and_then(|options| {
        if options.help {
            println!("{USAGE}");
            return Ok(DONE);
        }
        options.run()
    });
    ExitCode::from(code.unwrap_or_else(|Failure(code, why)| {
        eprintln!("{}", show::harmless(Format::Text, &why));
        if code == USED_WRONG {
            eprintln!("Run `kepler hub --help` for the commands.");
        }
        code
    }))
}

#[derive(Default)]
struct Options {
    command: String,
    /// What comes after the command and isn't an option.
    values: Vec<String>,
    agent: Option<String>,
    project: Option<PathBuf>,
    format: Option<Format>,
    help: bool,
    role: Option<String>,
    to: Option<String>,
    thread: Option<String>,
    links: Vec<String>,
    seconds: Option<u32>,
    remote: Remote,
    listen: Option<SocketAddr>,
    certificate: Option<PathBuf>,
    key: Option<PathBuf>,
    shared_address: bool,
}

impl Options {
    fn parse(mut args: Parser) -> Result<Self> {
        use lexopt::ValueExt;
        let mut options = Self::default();
        let mut command = None;
        while let Some(arg) = args.next()? {
            // Options of one command are refused for the others, so that none is ignored.
            let only = |wanted: &str| match command.as_deref() {
                Some(command) if command == wanted => Ok(()),
                _ => Err(wrong(format!("this option belongs after `{wanted}`"))),
            };
            match arg {
                Arg::Value(value) if command.is_none() => command = Some(value.string()?),
                Arg::Value(value) => options.values.push(value.string()?),
                Arg::Long("help") | Arg::Short('h') => options.help = true,
                Arg::Long("as") => options.agent = Some(args.value()?.string()?),
                Arg::Long("project") => options.project = Some(args.value()?.into()),
                Arg::Long("hub") => options.remote.hub = Some(args.value()?.string()?),
                Arg::Long("token-file") => options.remote.token_file = Some(args.value()?.into()),
                Arg::Long("fingerprint") => {
                    options.remote.fingerprint = Some(args.value()?.string()?);
                }
                Arg::Long("listen") => {
                    only("serve")?;
                    options.listen = Some(args.value()?.parse()?);
                }
                Arg::Long("cert") => {
                    only("serve")?;
                    options.certificate = Some(args.value()?.into());
                }
                Arg::Long("key") => {
                    only("serve")?;
                    options.key = Some(args.value()?.into());
                }
                Arg::Long("shared-address") => {
                    only("serve")?;
                    options.shared_address = true;
                }
                Arg::Long("json") => options.format = Some(Format::Json),
                Arg::Long("text") => options.format = Some(Format::Text),
                Arg::Long("role") => {
                    only("open")?;
                    options.role = Some(args.value()?.string()?);
                }
                Arg::Long("to") => {
                    only("say")?;
                    options.to = Some(args.value()?.string()?);
                }
                Arg::Long("thread") => {
                    only("say")?;
                    options.thread = Some(args.value()?.string()?);
                }
                Arg::Long("link") => {
                    only("say")?;
                    options.links.push(args.value()?.string()?);
                }
                Arg::Long("seconds") => {
                    only("wait")?;
                    options.seconds = Some(args.value()?.parse()?);
                }
                other => return Err(other.unexpected().into()),
            }
        }
        options.help |= command.is_none();
        options.command = command.unwrap_or_default();
        Ok(options)
    }

    fn run(self) -> Result<u8> {
        if self.command == "player" {
            self.no_values()?;
            player::run(&find_project(self.project.clone())?)?;
            return Ok(DONE);
        }
        let format = self.format.unwrap_or(if io::stdout().is_terminal() {
            Format::Text
        } else {
            Format::Json
        });
        if matches!(&*self.command, "serve" | "token") {
            if self.remote.hub.is_some() {
                return Err(wrong(
                    "this runs where the project is, so it takes no --hub",
                ));
            }
            return self.manage(format);
        }
        // Everything is checked before the first look at the hub.
        let request = self.request()?;
        let agent = parse_agent(self.agent)?;
        let hub = find_hub(self.project, self.remote)?;
        let caller = Caller { hub, agent, format };
        match request {
            Todo::Open(role, goal) => caller.open(role, goal),
            Todo::Ask(request) => caller.ask(request),
            Todo::Send(request) => caller.send(request, None, |_| Ok(())),
            Todo::Wait(seconds) => caller.wait(seconds),
        }
    }

    /// What only the user does who has the project.
    fn manage(self, format: Format) -> Result<u8> {
        let project = find_project(self.project.clone())?;
        if self.command == "token" {
            return self.token(&project, format);
        }
        self.no_values()?;
        let others = match (self.listen, self.certificate, self.key) {
            (None, None, None) => None,
            (Some(address), Some(certificate), Some(key)) => Some(Others {
                address,
                certificate,
                key,
            }),
            _ => {
                let why = "other machines need TLS. Use --listen, --cert and --key together";
                return Err(wrong(why));
            }
        };
        if self.shared_address && others.is_none() {
            return Err(wrong(
                "--shared-address is about other machines. Use it with --listen",
            ));
        }
        let limits = Limits {
            by_address: !self.shared_address,
            ..Limits::default()
        };
        serve(&project, others.as_ref(), limits, format)
    }

    fn token(&self, project: &Path, format: Format) -> Result<u8> {
        let failed = |why| Failure(FAILED, why);
        let tokens = Tokens::of(project);
        let agent = |name: &String| parse_agent(Some(name.clone()));
        match &self.values[..] {
            [todo, name] if todo == "add" => {
                let token = tokens.add(&agent(name)?).map_err(failed)?;
                // Alone, so that it can go into a file or a store for secrets as it is.
                show::print(Format::Text, token.reveal())?;
                eprintln!("this is the only time that you see this token. Keep it secret");
            }
            [todo, name] if todo == "remove" => {
                tokens.remove(&agent(name)?).map_err(failed)?;
                eprintln!("the token of {name} is withdrawn");
            }
            [todo] if todo == "list" => {
                let agents = tokens.agents().map_err(failed)?;
                let text = match format {
                    Format::Json => json!({ "agents": agents }).to_string(),
                    Format::Text => agents
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join("\n"),
                };
                show::print(format, &text)?;
            }
            _ => {
                let why = "use `token add <agent>`, `token remove <agent>` or `token list`";
                return Err(wrong(why));
            }
        }
        Ok(DONE)
    }

    fn no_values(&self) -> Result<()> {
        match self.values.first() {
            Some(_) => Err(wrong(format!("`{}` takes no values", self.command))),
            None => Ok(()),
        }
    }

    fn one_text(&self) -> Result<Text> {
        match &self.values[..] {
            [text] => Text::new(text).ok_or_else(|| wrong("a text can't be empty")),
            _ => Err(wrong("this needs one text. Put it in quotes")),
        }
    }

    fn request(&self) -> Result<Todo> {
        if !matches!(
            &*self.command,
            "open" | "playtest" | "read" | "say" | "submit"
        ) {
            self.no_values()?;
        }
        Ok(match &*self.command {
            "open" => {
                let role = self.role.as_deref();
                let role = role.ok_or_else(|| wrong("`open` needs --role"))?;
                Todo::Open(parse_role(role)?, self.one_text()?)
            }
            "brief" => Todo::Ask(Request::Brief {}),
            "read" => {
                let paths: Vec<_> = self.values.iter().map(|path| json!(path)).collect();
                let read = json!({ "type": "read", "paths": paths, "workspace": null });
                Todo::Ask(serde_json::from_value(read).map_err(wrong)?)
            }
            "edit" => Todo::Ask(Request::Edit {
                edit: read_input()?,
                workspace: None,
            }),
            "say" => {
                let to = self.to.as_deref();
                let links = self.links.iter().map(|link| parse_link(link));
                Todo::Ask(Request::Say {
                    to: parse_recipient(to.ok_or_else(|| wrong("`say` needs --to"))?)?,
                    thread: self.thread.clone().map(ThreadId),
                    text: self.one_text()?,
                    links: links.collect::<Result<_>>()?,
                })
            }
            "fork" => Todo::Ask(Request::Fork {}),
            "submit" => Todo::Ask(Request::Submit {
                workspace: workspace::current(),
                why: self.one_text()?,
                links: vec![],
            }),
            "discard" => Todo::Ask(Request::Discard {
                workspace: workspace::current(),
            }),
            "playtest" => match &self.values[..] {
                [scene] => Todo::Ask(Request::Playtest {
                    scene: scene.clone(),
                    script: read_input()?,
                    workspace: None,
                }),
                _ => return Err(wrong("`playtest` needs the name of one scene")),
            },
            "wait" => Todo::Wait(self.seconds.unwrap_or(600)),
            "close" => Todo::Ask(Request::Close {}),
            "call" => match read_input()? {
                // These also change what the commands remember.
                Request::Open { .. } | Request::Wait { .. } => {
                    return Err(wrong("use the command with that name"));
                }
                request => Todo::Send(request),
            },
            _ => return Err(wrong("there is no such command")),
        })
    }
}

enum Todo {
    Open(Role, Text),
    /// In the workspace that the agent is in.
    Ask(Request),
    /// As it is.
    Send(Request),
    Wait(u32),
}

/// The project that somebody named, or else the one around this folder.
pub fn find_project(named: Option<PathBuf>) -> io::Result<PathBuf> {
    if let Some(project) = named {
        return Ok(project);
    }
    let here = env::current_dir()?;
    let found = here.ancestors().find(|folder| folder.join(CONFIG).exists());
    Ok(found.unwrap_or(&here).into())
}

/// The hub that the options or the variables name, or else the one of the project.
pub fn find_hub(project: Option<PathBuf>, remote: Remote) -> Result<Access> {
    let remote = remote.or_environment();
    if remote.hub.is_some() && project.is_some() {
        return Err(wrong(
            "a hub on another machine has its own project. Leave out --project",
        ));
    }
    Access::find(|| find_project(project).map_err(|e| e.to_string()), remote).map_err(wrong)
}

pub fn parse_agent(named: Option<String>) -> Result<AgentId> {
    let agent = named.or_else(|| env::var("KEPLER_AGENT").ok());
    let agent = agent.ok_or_else(|| wrong("who are you? Use --as or KEPLER_AGENT"))?;
    let agent = AgentId(agent);
    if !is_name(&agent) {
        return Err(wrong("an agent's name has letters, digits and -_.@ only"));
    }
    Ok(agent)
}

fn parse_role(role: &str) -> Result<Role> {
    serde_json::from_value(json!(role))
        .map_err(|_| wrong("a role is author, reviewer, coordinator or player"))
}

pub fn parse_recipient(to: &str) -> Result<Recipient> {
    match to.split_once(':') {
        Some(("agent", name)) => Ok(Recipient::Agent(AgentId(name.into()))),
        Some(("role", role)) => parse_role(role).map(Recipient::Role),
        Some(("docs", pattern)) => {
            let pattern = Pattern::parse(pattern).map_err(wrong)?;
            Ok(Recipient::Documents(pattern))
        }
        _ => Err(wrong("`to` is agent:<name>, role:<role> or docs:<pattern>")),
    }
}

pub fn parse_link(link: &str) -> Result<Link> {
    let parts = link.rsplit_once('@');
    let parts = parts.and_then(|(path, revision)| Some((path, revision.parse().ok()?)));
    let (path, revision) = parts.ok_or_else(|| wrong("a link is <path>@<revision>"))?;
    Ok(Link::Value {
        path: kepler_protocol::Path::parse(path).map_err(wrong)?,
        revision: Revision(revision),
    })
}

fn read_input<T: DeserializeOwned>() -> Result<T> {
    let mut text = Vec::new();
    let most = MAX_MESSAGE as u64;
    io::stdin().take(most + 1).read_to_end(&mut text)?;
    if text.len() > MAX_MESSAGE {
        return Err(wrong("the input is too large for the hub"));
    }
    serde_json::from_slice(&text).map_err(|e| wrong(format!("the input isn't right: {e}")))
}

fn serve(project: &Path, others: Option<&Others>, limits: Limits, format: Format) -> Result<u8> {
    let failed = |why| Failure(FAILED, why);
    let playtests = player::playtests(project).map_err(failed)?;
    let mut found = Server::start(project, limits, playtests).map_err(failed)?;
    let outside = match (&mut found, others) {
        (_, None) => None,
        (Found::Here(server), Some(others)) => Some(server.let_others_in(others).map_err(failed)?),
        (Found::There(_), Some(_)) => {
            let why = "a hub of this project runs already. End it first, so that this one can \
                       listen for other machines";
            return Err(failed(why.into()));
        }
    };
    let (started, address) = match &found {
        Found::Here(server) => (true, server.address()),
        Found::There(address) => (false, *address),
    };
    let text = say_where(format, started, address, outside);
    show::print(format, &text)?;
    if let Found::Here(mut server) = found {
        server.answer_looks(audit::answer);
        server.run()?;
    }
    Ok(DONE)
}

/// What `serve` prints before it waits for calls.
fn say_where(
    format: Format,
    started: bool,
    address: SocketAddr,
    outside: Option<(SocketAddr, Fingerprint)>,
) -> String {
    let address = address.to_string();
    let outside = outside.map(|(address, print)| (address.to_string(), print.to_string()));
    match (format, outside) {
        (Format::Json, None) => json!({ "started": started, "address": address }).to_string(),
        (Format::Json, Some((other, fingerprint))) => {
            let others = json!({ "address": other, "fingerprint": fingerprint });
            json!({ "started": started, "address": address, "others": others }).to_string()
        }
        (Format::Text, None) if started => format!("the hub listens on {address}"),
        (Format::Text, None) => format!("the hub runs already, on {address}"),
        (Format::Text, Some((other, fingerprint))) => format!(
            "the hub listens on {address}\nother machines reach it on {other}\nits certificate \
             has the fingerprint {fingerprint}"
        ),
    }
}

/// Starts a session for an agent, and ends its last one.
pub fn open_session(hub: &Access, agent: &AgentId, role: Role, goal: Text) -> Result<Answer> {
    let project = hub.folder();
    // Without a hub, this ends here and leaves no files behind.
    drop(hub.connect()?);
    let _lock = Seat::lock_open(project, agent)?;
    // Not the connection from before: the hub hangs up if waiting for the lock takes long.
    let mut client = hub.connect()?;
    if let Some(old) = Seat::load(project, agent)? {
        let (closed, inbox) = client.call(Some(&old.session), Request::Close {})?;
        // It is fine if it ended already. Otherwise its key must stay.
        if closed.as_ref().is_err_and(|e| e.code != Code::NoSession) {
            return Ok((closed, inbox));
        }
    }
    let open = Request::Open {
        version: VERSION,
        agent: agent.clone(),
        role,
        goal,
    };
    let (result, inbox) = client.call(None, open)?;
    if let Ok(Reply::Opened { session }) = &result {
        let (id, end) = (session.id.clone(), session.cursor);
        Seat::take(project, agent, id, end, &inbox)?;
        // If this process dies before the goodbye, the hub ends the session.
        client.close();
    }
    Ok((result, inbox))
}

/// An agent that runs a command.
struct Caller {
    hub: Access,
    agent: AgentId,
    format: Format,
}

impl Caller {
    fn open(&self, role: Role, goal: Text) -> Result<u8> {
        let (result, inbox) = open_session(&self.hub, &self.agent, role, goal)?;
        show::answer(self.format, &result, None, &inbox)?;
        Ok(code(&result))
    }

    fn seat(&self) -> Result<Seat> {
        let seat = Seat::load(self.hub.folder(), &self.agent)?;
        seat.ok_or_else(|| {
            let why = format!("{} has no session here. Run `open` first", self.agent);
            Failure(NO_SESSION, why)
        })
    }

    /// In the workspace that the agent is in.
    fn ask(&self, mut request: Request) -> Result<u8> {
        let current = self.seat()?.workspace;
        workspace::aim(&mut request, current.as_ref())
            .map_err(|why| Failure(FAILED, why.into()))?;
        let inside = Inside::new(&request, current.as_ref());
        self.send(request.clone(), inside, |result| {
            let (project, agent) = (self.hub.folder(), &self.agent);
            workspace::follow(project, agent, current.as_ref(), &request, result)
        })
    }

    fn send(
        &self,
        request: Request,
        inside: Option<Inside>,
        before_printing: impl FnOnce(&mut std::result::Result<Reply, Refusal>) -> io::Result<()>,
    ) -> Result<u8> {
        let session = self.seat()?.session;
        let mut client = self.hub.connect()?;
        let ((mut result, mut inbox), inside) =
            workspace::call(&mut client, &session, request, inside)?;
        before_printing(&mut result)?;
        show::answer(self.format, &result, inside, &inbox)?;
        if let Ok(Reply::Brief { brief }) = &result {
            inbox.extend(brief.news.iter().cloned());
        }
        self.remember(&session, &inbox, None)?;
        Ok(code(&result))
    }

    fn remember(
        &self,
        session: &SessionId,
        printed: &[Entry],
        cursor: Option<Sequence>,
    ) -> Result<()> {
        Seat::remember(self.hub.folder(), &self.agent, session, printed, cursor)?;
        Ok(())
    }

    fn wait(&self, seconds: u32) -> Result<u8> {
        let until = Instant::now() + Duration::from_secs(seconds.into());
        let Seat {
            session,
            cursor: mut after,
            ..
        } = self.seat()?;
        let mut line = Line::new(&self.hub, until);
        loop {
            let ((result, mut news), is_late) = line.wait(&session, after)?;
            let Ok(Reply::Entries { entries, next }) = result else {
                show::answer(self.format, &result, None, &news)?;
                return Ok(code(&result));
            };
            news.extend(entries);
            // Other commands of this agent may have printed some of it by now.
            let heard = self.seat()?.heard;
            news.retain(|entry| !heard.contains(&entry.sequence));
            if !news.is_empty() || is_late {
                let entries = Reply::Entries {
                    entries: news.clone(),
                    next,
                };
                show::answer(self.format, &Ok(entries), None, &[])?;
            }
            // Only now, so that the next wait brings it again if nobody got it.
            if next > after {
                self.remember(&session, &news, Some(next))?;
                after = next;
            }
            if !news.is_empty() {
                return Ok(DONE);
            }
            if is_late {
                return Ok(NO_NEWS);
            }
        }
    }
}

/// A connection that finds the next hub if this one goes away.
pub struct Line<'a> {
    hub: &'a Access,
    until: Instant,
    client: Option<Client>,
    pause: Duration,
    lost: bool,
}

/// The first and the longest pause between two looks for a hub.
const PAUSES: (Duration, Duration) = (Duration::from_millis(50), Duration::from_secs(2));

impl<'a> Line<'a> {
    pub fn new(hub: &'a Access, until: Instant) -> Self {
        Self {
            hub,
            until,
            client: None,
            pause: PAUSES.0,
            lost: false,
        }
    }

    /// Asks for news until a hub answers. Also says whether the time was up when it asked.
    ///
    /// The last try is always one after the time is up, which only looks.
    ///
    /// While a hub runs, this only waits for it. Without one, nothing could wake it, so it looks
    /// for the hub's file now and then.
    pub fn wait(
        &mut self,
        session: &SessionId,
        after: Sequence,
    ) -> std::result::Result<(Answer, bool), Trouble> {
        loop {
            let is_last = self.left().is_zero();
            let trouble = match self.try_wait(session, after) {
                Ok(answer) => {
                    self.pause = PAUSES.0;
                    return Ok(answer);
                }
                Err(trouble) => trouble,
            };
            self.client = None;
            if is_last || matches!(trouble, Trouble::Refused(_)) {
                return Err(trouble);
            }
            if !self.lost {
                self.lost = true;
                eprintln!("no hub answers. Waiting for one");
            }
            thread::sleep(self.pause.min(self.left()));
            self.pause = (self.pause * 2).min(PAUSES.1);
        }
    }

    fn left(&self) -> Duration {
        self.until.saturating_duration_since(Instant::now())
    }

    fn try_wait(
        &mut self,
        session: &SessionId,
        after: Sequence,
    ) -> std::result::Result<(Answer, bool), Trouble> {
        let client = match &mut self.client {
            Some(client) => client,
            none => none.insert(self.hub.connect()?),
        };
        // Only now, because connecting takes time too.
        let left = self.until.saturating_duration_since(Instant::now());
        // Not zero before the time is up.
        let seconds = u32::try_from(left.as_secs_f64().ceil() as u64).unwrap_or(u32::MAX);
        let answer = client.call(Some(session), Request::Wait { after, seconds })?;
        Ok((answer, seconds == 0))
    }
}

fn code(result: &std::result::Result<Reply, Refusal>) -> u8 {
    match result {
        Ok(Reply::Edited {
            outcome: Outcome::Conflict { .. } | Outcome::Invalid { .. },
        }) => NOT_APPLIED,
        Ok(Reply::Unplayable { .. }) => FAILED,
        Ok(Reply::Played { report, .. }) if !report.failures.is_empty() => FAILED,
        Ok(_) => DONE,
        Err(refusal) if refusal.code == Code::NoSession => NO_SESSION,
        Err(_) => FAILED,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serve_says_where_the_hub_is_and_what_to_trust() {
        let here = "127.0.0.1:1".parse().unwrap();
        let print = "ab".repeat(32);
        let outside = || Some(("10.0.0.2:7878".parse().unwrap(), print.parse().unwrap()));
        assert_eq!(
            say_where(Format::Text, true, here, outside()),
            format!(
                "the hub listens on 127.0.0.1:1\nother machines reach it on 10.0.0.2:7878\n\
                 its certificate has the fingerprint {print}"
            )
        );
        let text = |started| say_where(Format::Text, started, here, None);
        assert_eq!(text(true), "the hub listens on 127.0.0.1:1");
        assert_eq!(text(false), "the hub runs already, on 127.0.0.1:1");
        let said = say_where(Format::Json, true, here, outside());
        let said: serde_json::Value = serde_json::from_str(&said).unwrap();
        assert_eq!(said["others"]["fingerprint"], print);
        assert_eq!(said["others"]["address"], "10.0.0.2:7878");
    }
}
