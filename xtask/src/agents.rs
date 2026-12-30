//! `cargo xtask agents`: the dispatcher of decision 0009. It starts agents from labels.
//!
//! Each pass it reads the open PRs, the `ready` issues and the agents that run, and:
//! - reports each agent that stopped, on its issue or PR: what it pushed or opened, or why it is
//!   `blocked`. A finished agent's terminal goes, then `cargo xtask tidy` removes its checkout once
//!   its work is on `main`;
//! - tells running agents when `main` moves, so they merge it before their next push;
//! - starts at most one agent, if `cargo xtask room` agrees: a merge fixer for `needs-merge`, a CI
//!   fixer for `needs-fix`, or else a worker for the oldest `ready` issue.
//!
//! GitHub holds the state, so a restart starts nothing twice. What runs carries `in-progress` and a
//! comment that names the agent. A fixer's comment names the head it started on. A fixer starts
//! only on a head that `pipeline` marked with its label's comment, so a PR whose label stays until
//! CI ends on the fixer's push doesn't get a second fixer.
//!
//! One agent per PR at a time, whatever its role: a second one would push over the first one's
//! work. A worker is on the PR that closes its issue (`Fixes #N`) or that has its branch, and an
//! issue with an open PR gets no worker and loses `ready`.
//!
//! It never merges, and never sets `review` or `gate-review`.
//!
//! The settings are `agents/dispatcher.toml`, the briefs `agents/briefs/`. Both are read on each
//! start, and the service restarts when `main` changes them or this program.

use std::{
    collections::BTreeSet,
    mem,
    path::{Path, PathBuf},
    time::Duration,
};

use serde_json::Value;

use crate::{
    Result, machine,
    pipeline::{self, Gh, NEEDS_FIX, NEEDS_MERGE, Pr},
    ratchet::repo,
    run::{output, output_in, read},
    tidy,
};

pub const READY: &str = "ready";
pub const IN_PROGRESS: &str = "in-progress";
pub const BLOCKED: &str = "blocked";

const SETTINGS: &str = "agents/dispatcher.toml";
const BRIEFS: &str = "agents/briefs";
/// Where agents get their checkouts, in the main one. `cargo xtask tidy` looks there.
const CHECKOUTS: &str = ".claude/worktrees";
/// The labels of the harness's terminals that say what an agent works on.
const ROLE: &str = "kepler.role";
const NUMBER: &str = "kepler.number";
const HEAD: &str = "kepler.head";

/// What an agent does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Works on a `ready` issue and opens a PR.
    Worker,
    /// Makes `gate` pass on a `needs-fix` PR.
    Fixer,
    /// Merges `main` into a `needs-merge` PR.
    MergeFixer,
}

impl Role {
    const ALL: [Self; 3] = [Self::Worker, Self::Fixer, Self::MergeFixer];

    fn name(self) -> &'static str {
        match self {
            Self::Worker => "worker",
            Self::Fixer => "fixer",
            Self::MergeFixer => "merge-fixer",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.name() == name)
    }

    /// The start of its agents' names.
    fn prefix(self) -> &'static str {
        match self {
            Self::Worker => "w",
            Self::Fixer => "f",
            Self::MergeFixer => "m",
        }
    }

    fn on_pr(self) -> bool {
        self != Self::Worker
    }
}

/// How an agent is, as the harness says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// Started, before its first turn.
    Starting,
    Working,
    /// Waits for a person: a question or a permission dialog.
    Blocked,
    /// Its harness reports an error.
    Error,
    /// Its turn ended: it says it is done.
    Done,
    /// Its program ended, with this code if it gave one.
    Exited(Option<i64>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    pub name: String,
    pub role: Role,
    /// The issue or PR.
    pub number: u64,
    /// The PR's head it started on. Empty for a worker.
    pub head: String,
    pub state: State,
}

/// What the dispatcher needs of the machine. Tests put a fake in its place.
pub trait Host {
    /// The agents that the harness knows, also those whose program ended.
    fn agents(&mut self) -> Result<Vec<Agent>>;
    /// Makes a checkout for the agent at what `git fetch origin <refspec>` gives, and starts it there.
    fn start(&mut self, agent: &Agent, refspec: &str, brief: &str) -> Result;
    /// Types a message into the agent.
    fn tell(&mut self, name: &str, text: &str) -> Result;
    /// Ends its program, and forgets it.
    fn stop(&mut self, name: &str) -> Result;
    /// The branch the agent's checkout is on, if any.
    fn branch(&mut self, name: &str) -> Result<Option<String>>;
    /// Why one more agent doesn't fit, if it doesn't.
    fn no_room(&mut self) -> Result<Vec<String>>;
    /// The commit `main` is at on GitHub.
    fn main(&mut self) -> Result<String>;
    /// Whether this program, its settings or its briefs changed between these commits of `main`.
    fn changed_self(&mut self, from: &str, to: &str) -> Result<bool>;
    /// The brief of a role, from `agents/briefs/`.
    fn brief(&mut self, role: Role) -> Result<String>;
    /// Removes the checkouts of finished agents.
    fn tidy(&mut self) -> Result;
}

/// From `agents/dispatcher.toml`.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// The program of the harness. It must answer like `hc`: `ls --all --json`, `run`, `send`,
    /// `kill` and `rm`.
    harness: String,
    /// The agent's program and its arguments. `{brief}` becomes the brief.
    agent: Vec<String>,
    /// The most agents at once.
    most: usize,
    /// Seconds between passes.
    pass: u64,
}

impl Settings {
    fn parse(text: &str) -> Result<Self> {
        let table: toml::Table = text.parse().map_err(|e| format!("{SETTINGS}: {e}"))?;
        let text = |key: &str| {
            table
                .get(key)
                .and_then(toml::Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| format!("{SETTINGS}: no text `{key}`"))
        };
        let number = |key: &str| {
            table
                .get(key)
                .and_then(toml::Value::as_integer)
                .and_then(|n| u64::try_from(n).ok())
                .filter(|&n| n > 0)
                .ok_or_else(|| format!("{SETTINGS}: no positive number `{key}`"))
        };
        let agent: Vec<String> = table
            .get("agent")
            .and_then(toml::Value::as_array)
            .ok_or_else(|| format!("{SETTINGS}: no list `agent`"))?
            .iter()
            .map(|arg| arg.as_str().map(str::to_owned))
            .collect::<Option<_>>()
            .ok_or_else(|| format!("{SETTINGS}: `agent` holds more than text"))?;
        if !agent.iter().any(|arg| arg.contains("{brief}")) {
            return Err(format!("{SETTINGS}: `agent` doesn't pass `{{brief}}`"));
        }
        Ok(Self {
            harness: text("harness")?,
            agent,
            most: usize::try_from(number("most")?).map_err(|e| e.to_string())?,
            pass: number("pass")?,
        })
    }
}

/// Runs passes until `main` changes the dispatcher. The service then starts it anew, on the new
/// `main`. With `once`, one pass.
pub fn run(once: bool) -> Result {
    let settings = Settings::parse(&read(SETTINGS)?)?;
    let repo = repo()?;
    let mut host = Real::new(settings.clone())?;
    let mut dispatcher = Dispatcher::default();
    loop {
        match dispatcher.pass(&repo, settings.most, &mut host, &mut pipeline::gh) {
            Ok(Next::Again) => {}
            Ok(Next::Restart) => {
                println!("main changed the dispatcher: it ends, for its service to start it anew");
                return Ok(());
            }
            // GitHub or the network may be down a while. The next pass tries again.
            Err(why) => println!("the pass failed: {why}"),
        }
        if once {
            return Ok(());
        }
        std::thread::sleep(Duration::from_secs(settings.pass));
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Again,
    Restart,
}

/// What the dispatcher remembers between passes. Nothing of it must survive a restart.
#[derive(Default)]
pub struct Dispatcher {
    /// Where `main` was when the dispatcher last checked whether `main` changed it.
    main: Option<String>,
    /// Where `main` was when the agents last heard of it.
    told: Option<String>,
    /// Busy agents that didn't hear of the last move of `main`: they hear of it at the next pass.
    untold: BTreeSet<String>,
    /// Agents reported as stopped, with how: so that one that waits for a person isn't reported
    /// again each pass.
    reported: BTreeSet<(String, String)>,
}

impl Dispatcher {
    pub fn pass(&mut self, repo: &str, most: usize, host: &mut dyn Host, gh: Gh) -> Result<Next> {
        let prs = pipeline::open(repo, gh)?;
        let agents = host.agents()?;
        // Before the reports: `tidy` may remove a checkout, and its branch with it.
        let links = links(repo, &prs, &agents, host, gh)?;
        let mut ended = false;
        let mut failed = vec![];
        for agent in &agents {
            match self.report(repo, agent, &prs, host, gh) {
                Ok(gone) => ended |= gone,
                Err(why) => failed.push(format!("{}: {why}", agent.name)),
            }
        }
        if ended && let Err(why) = host.tidy() {
            failed.push(format!("tidy: {why}"));
        }
        let main = host.main()?;
        let moved = self.told.as_ref().is_some_and(|told| *told != main);
        self.told = Some(main.clone());
        let mut tell = mem::take(&mut self.untold);
        if moved {
            tell.extend(agents.iter().filter(|a| a.busy()).map(|a| a.name.clone()));
        }
        for agent in agents.iter().filter(|a| a.busy() && tell.contains(&a.name)) {
            let text = format!(
                "main moved to {main}. Before your next push: git fetch origin && git merge \
                 origin/main, and rerun the quick checks if anything came in. No need to reply."
            );
            if let Err(why) = host.tell(&agent.name, &text) {
                self.untold.insert(agent.name.clone());
                failed.push(format!("{}: {why}", agent.name));
            }
        }
        // The checkpoint moves only once the check worked, so that a failed one is tried again.
        if let Some(old) = self.main.clone().filter(|old| *old != main)
            && host.changed_self(&old, &main)?
        {
            return Ok(Next::Restart);
        }
        self.main = Some(main);
        let running = agents.iter().filter(|a| a.busy()).count();
        if running < most {
            self.start_one(repo, &prs, &agents, &links, host, gh)?;
        }
        if failed.is_empty() {
            Ok(Next::Again)
        } else {
            Err(failed.join("\n"))
        }
    }

    /// Reports an agent that stopped. Says whether it is gone, so that its checkout may go too.
    fn report(
        &mut self,
        repo: &str,
        agent: &Agent,
        prs: &[Pr],
        host: &mut dyn Host,
        gh: Gh,
    ) -> Result<bool> {
        let key = (agent.name.clone(), format!("{:?}", agent.state));
        if agent.busy() || self.reported.contains(&key) {
            return Ok(false);
        }
        let name = &agent.name;
        let target = Target::of(agent);
        match agent.state {
            State::Starting | State::Working => return Ok(false),
            State::Blocked => {
                let why = format!(
                    "Agent `{name}` waits for an answer or a permission. Answer it with `hc attach \
                     {name}` on the agents' machine."
                );
                block(repo, target, agent, "waits", &why, gh)?;
            }
            State::Error => {
                let why = format!(
                    "Agent `{name}` hit an error. Its screen: `hc read {name}` on the agents' machine."
                );
                block(repo, target, agent, "error", &why, gh)?;
            }
            State::Done | State::Exited(_) => {
                if let Some(done) = self.result(agent, prs, host)? {
                    let mark = format!("<!-- kepler-agent-done {name} -->");
                    post_once(repo, target, &format!("{mark}\nAgent `{name}` {done}."), gh)?;
                    label(repo, target, IN_PROGRESS, false, gh)?;
                    host.stop(name)?;
                    println!("{name}: {done}");
                    return Ok(true);
                }
                let why = match (agent.role, &agent.state) {
                    (_, State::Exited(code)) => {
                        let code = code.map_or("no code".into(), |code| code.to_string());
                        format!(
                            "Agent `{name}` ended with {code}, and nothing came of it. Its screen: \
                             `hc read {name}`."
                        )
                    }
                    (Role::Worker, _) => format!(
                        "Agent `{name}` stopped without a PR. See why with `hc attach {name}` on \
                         the agents' machine."
                    ),
                    _ => format!(
                        "Agent `{name}` stopped without a push. See why with `hc attach {name}` \
                         on the agents' machine."
                    ),
                };
                block(repo, target, agent, "stopped", &why, gh)?;
            }
        }
        self.reported.insert(key);
        Ok(false)
    }

    /// What a stopped agent achieved, if anything.
    fn result(&self, agent: &Agent, prs: &[Pr], host: &mut dyn Host) -> Result<Option<String>> {
        if agent.role == Role::Worker {
            let Some(branch) = host.branch(&agent.name)? else {
                return Ok(None);
            };
            // A fork's branch may have the same name.
            let pr = prs.iter().find(|pr| !pr.fork && pr.branch == branch);
            return Ok(pr.map(|pr| format!("opened #{}", pr.number)));
        }
        Ok(match prs.iter().find(|pr| pr.number == agent.number) {
            // Merged or closed meanwhile: nothing is left to do.
            None => Some("ends: the PR is no longer open".into()),
            Some(pr) if pr.head != agent.head => Some(format!("pushed {}", pr.head)),
            Some(_) => None,
        })
    }

    fn start_one(
        &mut self,
        repo: &str,
        prs: &[Pr],
        agents: &[Agent],
        links: &BTreeSet<(u64, u64)>,
        host: &mut dyn Host,
        gh: Gh,
    ) -> Result {
        let Some((agent, refspec)) = next(repo, prs, agents, links, gh)? else {
            return Ok(());
        };
        let no_room = host.no_room()?;
        if !no_room.is_empty() {
            println!("{} waits: {}", agent.name, no_room.join(", "));
            return Ok(());
        }
        let brief = host.brief(agent.role)?;
        let brief = fill(&brief, repo, &agent, prs);
        let target = Target::of(&agent);
        // First the labels, so that a crash after the start doesn't start it again. The comment
        // comes after the start: it keeps a fixer from starting again on the same head, which a
        // start that failed must not do once somebody takes `blocked` away.
        label(repo, target, IN_PROGRESS, true, gh)?;
        if agent.role == Role::Worker {
            label(repo, target, READY, false, gh)?;
        }
        let name = &agent.name;
        if let Err(why) = host.start(&agent, &refspec, &brief) {
            block(
                repo,
                target,
                &agent,
                "start",
                &format!("Agent `{name}` couldn't start: {why}"),
                gh,
            )?;
            return Err(why);
        }
        let body = format!(
            "{}\nAgent `{name}` ({}) works on this. On the agents' machine: `hc attach {name}`.",
            start_mark(&agent),
            agent.role.name()
        );
        post_once(repo, target, &body, gh)?;
        println!("started {name}");
        Ok(())
    }
}

impl Agent {
    /// Whether it still works, or will.
    fn busy(&self) -> bool {
        matches!(self.state, State::Starting | State::Working)
    }

    /// Whether its program still runs: busy, or waiting for a person, who may let it go on.
    fn live(&self) -> bool {
        !matches!(self.state, State::Done | State::Exited(_))
    }
}

/// Which open PR works on which issue, as `(PR, issue)`: those its description closes, as with
/// `Fixes #N`, and the issue of each worker whose branch it is. Read from GitHub and the harness
/// on each pass, so that a restart forgets none.
fn links(
    repo: &str,
    prs: &[Pr],
    agents: &[Agent],
    host: &mut dyn Host,
    gh: Gh,
) -> Result<BTreeSet<(u64, u64)>> {
    let args = [
        "pr",
        "list",
        "--repo",
        repo,
        "--state",
        "open",
        "--limit",
        "1000",
        "--json",
        "number,isCrossRepository,closingIssuesReferences",
    ];
    let list: Value = serde_json::from_str(&gh(&args)?).map_err(|e| format!("gh pr list: {e}"))?;
    let list = list.as_array().ok_or("gh pr list gave no list")?;
    let mut links = BTreeSet::new();
    // GitHub's own reading of the description, not ours: code blocks don't count, `o/r#12` does.
    // A fork's PR is anybody's, and would take `ready` from an issue that no fixer may then reach.
    for pr in list.iter().filter(|pr| pr["isCrossRepository"] == false) {
        let number = pr["number"]
            .as_u64()
            .ok_or_else(|| format!("a PR without a number: {pr}"))?;
        let empty = vec![];
        let closes = pr["closingIssuesReferences"].as_array().unwrap_or(&empty);
        for issue in closes {
            let at = &issue["repository"];
            let owner = at["owner"]["login"].as_str().unwrap_or_default();
            let name = at["name"].as_str().unwrap_or_default();
            if !format!("{owner}/{name}").eq_ignore_ascii_case(repo) {
                continue;
            }
            if let Some(issue) = issue["number"].as_u64() {
                links.insert((number, issue));
            }
        }
    }
    for agent in agents.iter().filter(|a| a.role == Role::Worker) {
        // A live worker holds its PR: if we can't tell which, nothing may start. `tidy` may have
        // removed the checkout of one that ended, and that one holds nothing.
        let branch = match host.branch(&agent.name) {
            Ok(branch) => branch,
            Err(e) if agent.live() => {
                return Err(format!("the branch of {}: {e}", agent.name));
            }
            Err(_) => None,
        };
        let Some(branch) = branch else {
            continue;
        };
        // A fork's branch may have the same name.
        if let Some(pr) = prs.iter().find(|pr| !pr.fork && pr.branch == branch) {
            links.insert((pr.number, agent.number));
        }
    }
    Ok(links)
}

/// The next agent to start, and what its checkout fetches. Conflicts first: CI doesn't even run
/// on them. Then red PRs, then new work.
fn next(
    repo: &str,
    prs: &[Pr],
    agents: &[Agent],
    links: &BTreeSet<(u64, u64)>,
    gh: Gh,
) -> Result<Option<(Agent, String)>> {
    // An agent of any role still runs on the PR: a second one would push over its work.
    let taken = |pr: u64| {
        agents.iter().filter(|a| a.live()).any(|a| {
            if a.role.on_pr() {
                a.number == pr
            } else {
                links.contains(&(pr, a.number))
            }
        })
    };
    let known: BTreeSet<&str> = agents.iter().map(|a| a.name.as_str()).collect();
    let free = |labels: &[String]| {
        !labels
            .iter()
            .any(|label| label == IN_PROGRESS || label == BLOCKED)
    };
    for (role, wanted) in [(Role::MergeFixer, NEEDS_MERGE), (Role::Fixer, NEEDS_FIX)] {
        for pr in prs.iter().filter(|pr| pr.base == "main" && !pr.fork) {
            if !pr.labels.iter().any(|label| label == wanted)
                || !free(&pr.labels)
                || taken(pr.number)
            {
                continue;
            }
            let agent = Agent {
                name: format!("{}{}-{}", role.prefix(), pr.number, short(&pr.head)),
                role,
                number: pr.number,
                head: pr.head.clone(),
                state: State::Starting,
            };
            // A fixer started on this head already. Or the head isn't the one that failed: a
            // fixer pushed, and CI hasn't ended on its push yet.
            if known.contains(agent.name.as_str())
                || pipeline::has_comment(repo, pr.number, &start_mark(&agent), gh)?
                || !pipeline::has_comment(repo, pr.number, &pipeline::mark(wanted, &pr.head), gh)?
            {
                continue;
            }
            return Ok(Some((agent, format!("refs/pull/{}/head", pr.number))));
        }
    }
    let issues = gh(&[
        "issue",
        "list",
        "--repo",
        repo,
        "--state",
        "open",
        "--label",
        READY,
        "--limit",
        "1000",
        "--json",
        "number,labels",
    ])?;
    let mut issues = issues_list(&issues)?;
    issues.sort();
    for (number, labels) in issues {
        // Its PR is open: the work goes on there, with a fixer if it needs one.
        if let Some((pr, _)) = links.iter().find(|(_, issue)| *issue == number) {
            let target = Target { number, pr: false };
            label(repo, target, READY, false, gh)?;
            println!("#{number} loses `{READY}`: #{pr} works on it");
            continue;
        }
        let name = format!("{}{number}", Role::Worker.prefix());
        if free(&labels) && !known.contains(name.as_str()) {
            let agent = Agent {
                name,
                role: Role::Worker,
                number,
                head: String::new(),
                state: State::Starting,
            };
            return Ok(Some((agent, "refs/heads/main".into())));
        }
    }
    Ok(None)
}

fn issues_list(json: &str) -> Result<Vec<(u64, Vec<String>)>> {
    let list: Value = serde_json::from_str(json).map_err(|e| format!("gh issue list: {e}"))?;
    let list = list.as_array().ok_or("gh issue list gave no list")?;
    list.iter()
        .map(|issue| {
            let number = issue["number"]
                .as_u64()
                .ok_or_else(|| format!("an issue without a number: {issue}"))?;
            let labels = issue["labels"].as_array().map(Vec::as_slice);
            let labels = labels.unwrap_or_default().iter();
            let labels = labels.filter_map(|l| l["name"].as_str().map(str::to_owned));
            Ok((number, labels.collect()))
        })
        .collect()
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(7)]
}

/// The first line of the comment that says an agent started. A fixer's names the head.
fn start_mark(agent: &Agent) -> String {
    let role = agent.role.name();
    if agent.role.on_pr() {
        format!("<!-- kepler-agent {role} {} -->", agent.head)
    } else {
        format!("<!-- kepler-agent {role} -->")
    }
}

/// The brief with what this agent needs filled in.
fn fill(brief: &str, repo: &str, agent: &Agent, prs: &[Pr]) -> String {
    let branch = prs
        .iter()
        .find(|pr| agent.role.on_pr() && pr.number == agent.number)
        .map_or("", |pr| pr.branch.as_str());
    brief
        .replace("{repo}", repo)
        .replace("{name}", &agent.name)
        .replace("{number}", &agent.number.to_string())
        .replace("{head}", &agent.head)
        .replace("{branch}", branch)
}

/// An issue or a PR, for `gh`.
#[derive(Clone, Copy)]
struct Target {
    number: u64,
    pr: bool,
}

impl Target {
    fn of(agent: &Agent) -> Self {
        Self {
            number: agent.number,
            pr: agent.role.on_pr(),
        }
    }
}

fn label(repo: &str, target: Target, label: &str, on: bool, gh: Gh) -> Result {
    let kind = if target.pr { "pr" } else { "issue" };
    let flag = if on { "--add-label" } else { "--remove-label" };
    let number = target.number.to_string();
    gh(&[kind, "edit", &number, "--repo", repo, flag, label]).map(drop)
}

/// Posts `body` unless a comment starts with its first line.
fn post_once(repo: &str, target: Target, body: &str, gh: Gh) -> Result {
    let mark = body.lines().next().unwrap_or_default();
    if pipeline::has_comment(repo, target.number, mark, gh)? {
        return Ok(());
    }
    let path = format!("repos/{repo}/issues/{}/comments", target.number);
    gh(&["api", &path, "-f", &format!("body={body}")]).map(drop)
}

/// Labels the issue or PR `blocked`, with `why` once per agent and `how`. A finished agent no
/// longer works on it.
fn block(repo: &str, target: Target, agent: &Agent, how: &str, why: &str, gh: Gh) -> Result {
    let mark = format!("<!-- kepler-agent-{how} {} -->", agent.name);
    post_once(repo, target, &format!("{mark}\n{why}"), gh)?;
    label(repo, target, BLOCKED, true, gh)?;
    if agent.state != State::Blocked {
        label(repo, target, IN_PROGRESS, false, gh)?;
    }
    println!("{}: {BLOCKED}: {why}", agent.name);
    Ok(())
}

/// From what `hc ls --all --json` prints: the terminals that carry an agent's labels.
fn parse_agents(json: &str) -> Result<Vec<Agent>> {
    let value: Value =
        serde_json::from_str(json).map_err(|e| format!("the harness's list: {e}"))?;
    let terminals = value["terminals"]
        .as_array()
        .ok_or("the harness's list has no `terminals`")?;
    let mut agents = vec![];
    for terminal in terminals {
        let labels = &terminal["labels"];
        let Some(role) = labels[ROLE].as_str().and_then(Role::parse) else {
            continue;
        };
        let name = terminal["name"]
            .as_str()
            .ok_or_else(|| format!("an agent without a name: {terminal}"))?;
        let number = labels[NUMBER]
            .as_str()
            .and_then(|n| n.parse().ok())
            .ok_or_else(|| format!("{name}: no number"))?;
        let state = if terminal["state"] == "live" {
            match terminal["status"].as_str() {
                Some("working") => State::Working,
                Some("blocked") => State::Blocked,
                Some("error") => State::Error,
                // A turn ended: the agent waits for news, which means it is done.
                _ if terminal["turn"].as_u64().unwrap_or(0) > 0 => State::Done,
                Some("done" | "idle") => State::Done,
                _ => State::Starting,
            }
        } else {
            State::Exited(terminal["exit_code"].as_i64())
        };
        agents.push(Agent {
            name: name.to_owned(),
            role,
            number,
            head: labels[HEAD].as_str().unwrap_or_default().to_owned(),
            state,
        });
    }
    Ok(agents)
}

/// The arguments that start an agent with the harness.
fn start_args(settings: &Settings, agent: &Agent, checkout: &Path, brief: &str) -> Vec<String> {
    let mut args: Vec<String> = [
        "run",
        "--bg",
        "--no-parent",
        "--outlive-parent",
        "--name",
        &agent.name,
        "--cwd",
        &checkout.display().to_string(),
        "--label",
        &format!("{ROLE}={}", agent.role.name()),
        "--label",
        &format!("{NUMBER}={}", agent.number),
        "--label",
        &format!("{HEAD}={}", agent.head),
        "--",
    ]
    .map(str::to_owned)
    .into();
    args.extend(
        settings
            .agent
            .iter()
            .map(|arg| arg.replace("{brief}", brief)),
    );
    args
}

/// This machine, with the harness of the settings.
struct Real {
    settings: Settings,
    /// The main checkout.
    main: PathBuf,
}

impl Real {
    fn new(settings: Settings) -> Result<Self> {
        let list = output("git", &["worktree", "list", "--porcelain"])?;
        let main = list
            .lines()
            .find_map(|line| line.strip_prefix("worktree "))
            .ok_or("git lists no checkout")?;
        Ok(Self {
            settings,
            main: main.into(),
        })
    }

    fn checkout(&self, name: &str) -> PathBuf {
        self.main.join(CHECKOUTS).join(name)
    }

    fn harness(&self, args: &[&str]) -> Result<String> {
        output(&self.settings.harness, args)
    }
}

impl Host for Real {
    fn agents(&mut self) -> Result<Vec<Agent>> {
        parse_agents(&self.harness(&["ls", "--all", "--json"])?)
    }

    fn start(&mut self, agent: &Agent, refspec: &str, brief: &str) -> Result {
        let checkout = self.checkout(&agent.name);
        let at = checkout.display().to_string();
        output_in(&self.main, "git", &["fetch", "--quiet", "origin", refspec])?;
        let add = ["worktree", "add", "--detach", &at, "FETCH_HEAD"];
        output_in(&self.main, "git", &add)?;
        let args = start_args(&self.settings, agent, &checkout, brief);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        self.harness(&args).map(drop).map_err(|why| {
            // Without it, the start can be tried again once somebody takes `blocked` away.
            let remove = ["worktree", "remove", "--force", &at];
            match output_in(&self.main, "git", &remove) {
                Ok(_) => why,
                Err(also) => format!("{why}\nand its checkout stays: {also}"),
            }
        })
    }

    fn tell(&mut self, name: &str, text: &str) -> Result {
        self.harness(&["send", name, text]).map(drop)
    }

    fn stop(&mut self, name: &str) -> Result {
        // It may have ended already.
        let _ = self.harness(&["kill", name]);
        self.harness(&["rm", name]).map(drop)
    }

    fn branch(&mut self, name: &str) -> Result<Option<String>> {
        let branch = output_in(&self.checkout(name), "git", &["branch", "--show-current"])?;
        Ok(Some(branch).filter(|branch| !branch.is_empty()))
    }

    fn no_room(&mut self) -> Result<Vec<String>> {
        machine::no_room()
    }

    fn main(&mut self) -> Result<String> {
        let to_ours = "+refs/heads/main:refs/remotes/origin/main";
        output_in(&self.main, "git", &["fetch", "--quiet", "origin", to_ours])?;
        output_in(&self.main, "git", &["rev-parse", "origin/main"])
    }

    fn changed_self(&mut self, from: &str, to: &str) -> Result<bool> {
        let args = ["diff", "--name-only", from, to, "--", "xtask", "agents"];
        Ok(!output_in(&self.main, "git", &args)?.is_empty())
    }

    fn brief(&mut self, role: Role) -> Result<String> {
        read(Path::new(BRIEFS).join(format!("{}.md", role.name())))
    }

    fn tidy(&mut self) -> Result {
        tidy::run(false)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const DISPATCHER: &str = include_str!("../../agents/dispatcher.toml");
    const UNIT: &str = include_str!("../../agents/kepler-agents.service");

    fn pr(number: u64, head: &str, labels: &[&str]) -> Value {
        json!({
            "number": number,
            "headRefOid": head,
            "headRefName": format!("b{number}"),
            "baseRefName": "main",
            "isCrossRepository": false,
            "labels": labels.iter().map(|name| json!({ "name": name })).collect::<Vec<_>>(),
        })
    }

    /// A PR whose description closes these issues of these repositories, as GitHub reads it.
    fn pr_closing(number: u64, head: &str, labels: &[&str], closes: &[(&str, u64)]) -> Value {
        let mut pr = pr(number, head, labels);
        pr["closingIssuesReferences"] = closes
            .iter()
            .map(|(repo, issue)| {
                let (owner, name) = repo.split_once('/').unwrap();
                json!({ "number": issue, "repository": { "name": name, "owner": { "login": owner } } })
            })
            .collect();
        pr
    }

    fn issue(number: u64, labels: &[&str]) -> Value {
        json!({
            "number": number,
            "labels": labels.iter().map(|name| json!({ "name": name })).collect::<Vec<_>>(),
        })
    }

    fn agent(name: &str, role: Role, number: u64, head: &str, state: State) -> Agent {
        Agent {
            name: name.into(),
            role,
            number,
            head: head.into(),
            state,
        }
    }

    #[derive(Default)]
    struct Fake {
        agents: Vec<Agent>,
        branches: Vec<(String, String)>,
        no_room: Vec<String>,
        main: String,
        changed: bool,
        fail_changed: bool,
        fail_start: bool,
        fail_tell: Vec<String>,
        fail_branch: bool,
        calls: Vec<String>,
    }

    impl Host for Fake {
        fn agents(&mut self) -> Result<Vec<Agent>> {
            Ok(self.agents.clone())
        }
        fn start(&mut self, agent: &Agent, refspec: &str, brief: &str) -> Result {
            self.calls
                .push(format!("start {} {refspec} {brief}", agent.name));
            if self.fail_start {
                return Err("no disk".into());
            }
            Ok(())
        }
        fn tell(&mut self, name: &str, text: &str) -> Result {
            self.calls.push(format!("tell {name} {text}"));
            if self.fail_tell.iter().any(|n| n == name) {
                return Err("gone".into());
            }
            Ok(())
        }
        fn stop(&mut self, name: &str) -> Result {
            self.calls.push(format!("stop {name}"));
            Ok(())
        }
        fn branch(&mut self, name: &str) -> Result<Option<String>> {
            if self.fail_branch {
                return Err("git".into());
            }
            let found = self.branches.iter().find(|(n, _)| n == name);
            Ok(found.map(|(_, branch)| branch.clone()))
        }
        fn no_room(&mut self) -> Result<Vec<String>> {
            Ok(self.no_room.clone())
        }
        fn main(&mut self) -> Result<String> {
            Ok(self.main.clone())
        }
        fn changed_self(&mut self, from: &str, to: &str) -> Result<bool> {
            self.calls.push(format!("changed {from} {to}"));
            if self.fail_changed {
                return Err("git".into());
            }
            Ok(self.changed)
        }
        fn brief(&mut self, role: Role) -> Result<String> {
            Ok(format!("{} #{{number}} {{branch}} {{head}}", role.name()))
        }
        fn tidy(&mut self) -> Result {
            self.calls.push("tidy".into());
            Ok(())
        }
    }

    /// A fake `gh`: open PRs, `ready` issues and comments of each number.
    struct Github {
        prs: Value,
        issues: Value,
        comments: Vec<(u64, String)>,
        calls: Vec<String>,
    }

    impl Github {
        fn new(prs: Value, issues: Value) -> Self {
            Self {
                prs,
                issues,
                comments: vec![],
                calls: vec![],
            }
        }

        fn answer(&mut self, args: &[&str]) -> Result<String> {
            let call = args.join(" ");
            self.calls.push(call.clone());
            if call.starts_with("pr list") {
                return Ok(self.prs.to_string());
            }
            if call.starts_with("issue list") {
                return Ok(self.issues.to_string());
            }
            if let ["api", "--paginate", path, ..] = args {
                let number: u64 = path.split('/').nth(4).unwrap().parse().unwrap();
                let bodies = self.comments.iter().filter(|(n, _)| *n == number);
                return Ok(bodies
                    .map(|(_, body)| serde_json::to_string(body).unwrap() + "\n")
                    .collect());
            }
            if let ["api", path, "-f", body] = args {
                let number: u64 = path.split('/').nth(4).unwrap().parse().unwrap();
                let body = body.strip_prefix("body=").unwrap();
                self.comments.push((number, body.to_owned()));
            }
            Ok(String::new())
        }

        /// The comment that `pipeline` posts with `label` on a head.
        fn mark(&mut self, number: u64, label: &str, head: &str) {
            self.comments
                .push((number, format!("{}\nwhy", pipeline::mark(label, head))));
        }

        /// The calls that change something.
        fn changes(&self) -> Vec<&str> {
            self.calls
                .iter()
                .map(String::as_str)
                .filter(|c| c.contains(" edit ") || (c.starts_with("api") && c.contains(" -f ")))
                .collect()
        }
    }

    fn pass(dispatcher: &mut Dispatcher, host: &mut Fake, github: &mut Github) -> Result<Next> {
        dispatcher.pass("o/r", 3, host, &mut |args: &[&str]| github.answer(args))
    }

    #[test]
    fn a_conflict_comes_before_a_red_pr_and_new_work() {
        let prs = json!([
            pr(5, "aaaaaaaaa", &[NEEDS_FIX]),
            pr(6, "bbbbbbbbb", &[NEEDS_MERGE]),
            pr(7, "ccccccccc", &[NEEDS_MERGE, IN_PROGRESS]),
        ]);
        let mut github = Github::new(prs, json!([issue(3, &[READY])]));
        github.mark(5, NEEDS_FIX, "aaaaaaaaa");
        github.mark(6, NEEDS_MERGE, "bbbbbbbbb");
        github.mark(7, NEEDS_MERGE, "ccccccccc");
        let mut host = Fake::default();
        let mut dispatcher = Dispatcher::default();
        assert_eq!(
            pass(&mut dispatcher, &mut host, &mut github),
            Ok(Next::Again)
        );
        assert_eq!(
            host.calls,
            ["start m6-bbbbbbb refs/pull/6/head merge-fixer #6 b6 bbbbbbbbb"]
        );
        assert_eq!(
            github.changes(),
            [
                "pr edit 6 --repo o/r --add-label in-progress",
                "api repos/o/r/issues/6/comments -f body=<!-- kepler-agent merge-fixer bbbbbbbbb \
                 -->\nAgent `m6-bbbbbbb` (merge-fixer) works on this. On the agents' machine: \
                 `hc attach m6-bbbbbbb`.",
            ]
        );
    }

    #[test]
    fn nothing_starts_twice() {
        // A fixer started on this head of 5 and ended without a push, then somebody took `blocked`
        // away: a second fixer on the same head would do no better.
        let prs = json!([pr(5, "aaaaaaaaa", &[NEEDS_FIX])]);
        let mut github = Github::new(prs, json!([issue(3, &[READY, IN_PROGRESS]), issue(4, &[])]));
        github.mark(5, NEEDS_FIX, "aaaaaaaaa");
        github
            .comments
            .push((5, "<!-- kepler-agent fixer aaaaaaaaa -->\nAgent".into()));
        // The worker of 4 runs, but its labels didn't make it.
        let mut host = Fake {
            agents: vec![agent("w4", Role::Worker, 4, "", State::Working)],
            ..Fake::default()
        };
        pass(&mut Dispatcher::default(), &mut host, &mut github).unwrap();
        assert_eq!(host.calls, Vec::<String>::new());
        assert_eq!(github.changes(), Vec::<&str>::new());
    }

    #[test]
    fn only_this_repository_s_own_prs_close_an_issue() {
        // A fork's PR is anybody's, and an issue of another repository has its own numbers.
        let mut fork = pr_closing(9, "aaaaaaaaa", &[], &[("o/r", 5)]);
        fork["isCrossRepository"] = true.into();
        let prs = json!([
            fork,
            pr_closing(10, "bbbbbbbbb", &[], &[("x/r", 5), ("O/R", 4)])
        ]);
        let mut github = Github::new(prs, json!([issue(4, &[READY]), issue(5, &[READY])]));
        let mut host = Fake::default();
        pass(&mut Dispatcher::default(), &mut host, &mut github).unwrap();
        assert_eq!(host.calls, ["start w5 refs/heads/main worker #5  "]);
        assert_eq!(
            github.changes()[..2],
            [
                "issue edit 4 --repo o/r --remove-label ready",
                "issue edit 5 --repo o/r --add-label in-progress",
            ]
        );
    }

    #[test]
    fn a_live_worker_whose_branch_is_unknown_holds_every_pr() {
        let prs = json!([pr(7, "seven", &[NEEDS_FIX])]);
        let mut github = Github::new(prs, json!([]));
        github.mark(7, NEEDS_FIX, "seven");
        let mut host = Fake {
            agents: vec![agent("w2", Role::Worker, 2, "", State::Working)],
            fail_branch: true,
            ..Fake::default()
        };
        let error = pass(&mut Dispatcher::default(), &mut host, &mut github).unwrap_err();
        assert!(error.to_string().contains("the branch of w2"), "{error}");
        assert!(host.calls.iter().all(|call| !call.starts_with("start")));

        // One that ended holds nothing: a failed lookup of its checkout is no reason to stop.
        host.agents = vec![agent("w2", Role::Worker, 2, "", State::Done)];
        host.calls.clear();
        pass(&mut Dispatcher::default(), &mut host, &mut github).ok();
        assert!(
            host.calls
                .contains(&"start f7-seven refs/pull/7/head fixer #7 b7 seven".into())
        );
    }

    #[test]
    fn an_issue_with_an_open_pr_gets_no_worker_after_a_restart() {
        // The worker of 723 opened #727 and was reported, then somebody put `ready` back. A new
        // dispatcher remembers none of it: GitHub does.
        let prs = json!([pr_closing(727, "aaaaaaaaa", &[], &[("o/r", 723)])]);
        let mut github = Github::new(prs, json!([issue(723, &[READY]), issue(800, &[READY])]));
        let mut host = Fake::default();
        pass(&mut Dispatcher::default(), &mut host, &mut github).unwrap();
        assert_eq!(host.calls, ["start w800 refs/heads/main worker #800  "]);
        assert_eq!(
            github.changes()[..2],
            [
                "issue edit 723 --repo o/r --remove-label ready",
                "issue edit 800 --repo o/r --add-label in-progress",
            ]
        );
    }

    #[test]
    fn a_worker_s_branch_links_its_pr_without_fixes() {
        let prs = json!([pr(9, "aaaaaaaaa", &[])]);
        let mut github = Github::new(prs, json!([issue(4, &[READY])]));
        let mut host = Fake {
            agents: vec![agent("w4", Role::Worker, 4, "", State::Done)],
            branches: vec![("w4".into(), "b9".into())],
            ..Fake::default()
        };
        // A new dispatcher: the done worker is reported, and its issue gets no second worker.
        pass(&mut Dispatcher::default(), &mut host, &mut github).unwrap();
        assert_eq!(host.calls, ["stop w4", "tidy"]);
        assert!(
            github
                .changes()
                .contains(&"issue edit 4 --repo o/r --remove-label ready")
        );
    }

    #[test]
    fn one_agent_per_pr_whatever_its_role_after_a_restart() {
        // 5 fails, but its worker still runs; 6 conflicts, but a fixer of 6 runs without its
        // labels; 7 has its worker's branch and that worker waits for a person; nobody is on 8.
        let prs = json!([
            pr_closing(5, "five", &[NEEDS_FIX], &[("o/r", 3)]),
            pr(6, "six", &[NEEDS_MERGE]),
            pr(7, "seven", &[NEEDS_FIX]),
            pr(8, "eight", &[NEEDS_FIX]),
        ]);
        let mut github = Github::new(prs, json!([]));
        for (number, head) in [(5, "five"), (7, "seven"), (8, "eight")] {
            github.mark(number, NEEDS_FIX, head);
        }
        github.mark(6, NEEDS_MERGE, "six");
        let mut host = Fake {
            agents: vec![
                agent("w3", Role::Worker, 3, "", State::Working),
                agent("f6-old", Role::Fixer, 6, "old", State::Working),
                agent("w2", Role::Worker, 2, "", State::Blocked),
            ],
            branches: vec![("w2".into(), "b7".into())],
            ..Fake::default()
        };
        let mut dispatcher = Dispatcher::default();
        pass(&mut dispatcher, &mut host, &mut github).unwrap();
        assert_eq!(
            host.calls,
            ["start f8-eight refs/pull/8/head fixer #8 b8 eight"]
        );

        // Once they end, each PR may get its fixer.
        host.calls.clear();
        host.agents.clear();
        pass(&mut Dispatcher::default(), &mut host, &mut github).unwrap();
        assert_eq!(
            host.calls,
            ["start m6-six refs/pull/6/head merge-fixer #6 b6 six"]
        );
    }

    #[test]
    fn new_work_waits_for_room_and_for_fewer_agents() {
        let issues = json!([
            issue(9, &[READY]),
            issue(8, &[READY]),
            issue(7, &[READY, BLOCKED])
        ]);
        let mut github = Github::new(json!([]), issues);
        let mut host = Fake {
            no_room: vec!["it's hot".into()],
            ..Fake::default()
        };
        let mut dispatcher = Dispatcher::default();
        pass(&mut dispatcher, &mut host, &mut github).unwrap();
        assert_eq!(host.calls, Vec::<String>::new());

        host.agents = ["a", "b", "c"]
            .map(|name| agent(name, Role::Worker, 1, "", State::Starting))
            .into();
        host.no_room.clear();
        pass(&mut dispatcher, &mut host, &mut github).unwrap();
        assert_eq!(host.calls, Vec::<String>::new());

        host.agents.pop();
        pass(&mut dispatcher, &mut host, &mut github).unwrap();
        assert_eq!(host.calls, ["start w8 refs/heads/main worker #8  "]);
        assert_eq!(
            github.changes()[..2],
            [
                "issue edit 8 --repo o/r --add-label in-progress",
                "issue edit 8 --repo o/r --remove-label ready",
            ]
        );
    }

    #[test]
    fn a_fixer_starts_only_on_a_head_that_failed() {
        // The fixer of 5 started on `old`, pushed `new` and ended. `needs-fix` stays until CI ends
        // on `new`, and only a red `gate` marks `new`.
        let prs = json!([
            pr(5, "new", &[NEEDS_FIX, IN_PROGRESS]),
            pr(6, "six", &[NEEDS_MERGE])
        ]);
        let mut github = Github::new(prs, json!([]));
        github.mark(5, NEEDS_FIX, "old");
        github
            .comments
            .push((5, "<!-- kepler-agent fixer old -->\nAgent".into()));
        let mut host = Fake {
            agents: vec![agent("f5-old", Role::Fixer, 5, "old", State::Done)],
            ..Fake::default()
        };
        let mut dispatcher = Dispatcher::default();
        pass(&mut dispatcher, &mut host, &mut github).unwrap();
        // The dispatcher took `in-progress` away and removed the agent.
        host.agents.clear();
        github.prs = json!([pr(5, "new", &[NEEDS_FIX]), pr(6, "six", &[NEEDS_MERGE])]);
        pass(&mut dispatcher, &mut host, &mut github).unwrap();
        assert_eq!(host.calls, ["stop f5-old", "tidy"]);

        github.mark(5, NEEDS_FIX, "new");
        pass(&mut dispatcher, &mut host, &mut github).unwrap();
        assert_eq!(
            host.calls[2..],
            ["start f5-new refs/pull/5/head fixer #5 b5 new"]
        );
    }

    #[test]
    fn a_failed_start_is_blocked() {
        let mut github = Github::new(json!([]), json!([issue(8, &[READY])]));
        let mut host = Fake {
            fail_start: true,
            ..Fake::default()
        };
        let result = pass(&mut Dispatcher::default(), &mut host, &mut github);
        assert_eq!(result, Err("no disk".into()));
        let changes = github.changes();
        assert!(
            changes[2].ends_with("Agent `w8` couldn't start: no disk"),
            "{changes:?}"
        );
        assert_eq!(
            changes[3..],
            [
                "issue edit 8 --repo o/r --add-label blocked",
                "issue edit 8 --repo o/r --remove-label in-progress",
            ]
        );
    }

    #[test]
    fn a_fixer_that_failed_to_start_starts_once_unblocked() {
        let mut github = Github::new(json!([pr(5, "aaa", &[NEEDS_FIX])]), json!([]));
        github.mark(5, NEEDS_FIX, "aaa");
        let mut host = Fake {
            fail_start: true,
            ..Fake::default()
        };
        let mut dispatcher = Dispatcher::default();
        assert!(pass(&mut dispatcher, &mut host, &mut github).is_err());
        // Somebody mended the machine and took `blocked` away.
        host.fail_start = false;
        pass(&mut dispatcher, &mut host, &mut github).unwrap();
        let start = "start f5-aaa refs/pull/5/head fixer #5 b5 aaa";
        assert_eq!(host.calls, [start, start]);
        let marks = github
            .comments
            .iter()
            .filter(|(_, body)| body.starts_with("<!-- kepler-agent fixer"));
        assert_eq!(marks.count(), 1);
    }

    #[test]
    fn a_finished_agent_is_reported_and_goes() {
        let prs = json!([pr(5, "new", &[NEEDS_FIX]), pr(12, "x", &[])]);
        let mut github = Github::new(prs, json!([]));
        let mut host = Fake {
            agents: vec![
                agent("f5-old", Role::Fixer, 5, "old", State::Done),
                agent("w4", Role::Worker, 4, "", State::Exited(Some(0))),
                agent("m9-x", Role::MergeFixer, 9, "x", State::Done),
            ],
            branches: vec![("w4".into(), "b12".into())],
            ..Fake::default()
        };
        github
            .comments
            .push((5, "<!-- kepler-agent fixer new -->".into()));
        pass(&mut Dispatcher::default(), &mut host, &mut github).unwrap();
        assert_eq!(host.calls, ["stop f5-old", "stop w4", "stop m9-x", "tidy"]);
        assert_eq!(
            github.changes(),
            [
                "api repos/o/r/issues/5/comments -f body=<!-- kepler-agent-done f5-old -->\nAgent \
                 `f5-old` pushed new.",
                "pr edit 5 --repo o/r --remove-label in-progress",
                "api repos/o/r/issues/4/comments -f body=<!-- kepler-agent-done w4 -->\nAgent \
                 `w4` opened #12.",
                "issue edit 4 --repo o/r --remove-label in-progress",
                "api repos/o/r/issues/9/comments -f body=<!-- kepler-agent-done m9-x -->\nAgent \
                 `m9-x` ends: the PR is no longer open.",
                "pr edit 9 --repo o/r --remove-label in-progress",
            ]
        );
    }

    #[test]
    fn an_agent_that_got_nowhere_is_blocked_once() {
        let mut fork = pr(13, "y", &[]);
        fork["headRefName"] = "nothing-open".into();
        fork["isCrossRepository"] = true.into();
        let prs = json!([pr(5, "old", &[NEEDS_FIX, IN_PROGRESS]), fork]);
        let mut github = Github::new(prs, json!([]));
        let mut host = Fake {
            agents: vec![
                agent("f5-old", Role::Fixer, 5, "old", State::Done),
                agent("w4", Role::Worker, 4, "", State::Done),
                agent("w6", Role::Worker, 6, "", State::Blocked),
                agent("w7", Role::Worker, 7, "", State::Error),
                agent("w8", Role::Worker, 8, "", State::Exited(Some(2))),
            ],
            branches: vec![("w4".into(), "nothing-open".into())],
            ..Fake::default()
        };
        let mut dispatcher = Dispatcher::default();
        pass(&mut dispatcher, &mut host, &mut github).unwrap();
        // A person may still look at them.
        assert_eq!(host.calls, Vec::<String>::new());
        let comments: Vec<_> = github
            .comments
            .iter()
            .map(|(n, b)| (*n, b.as_str()))
            .collect();
        assert_eq!(
            comments,
            [
                (
                    5,
                    "<!-- kepler-agent-stopped f5-old -->\nAgent `f5-old` stopped without a push. \
                     See why with `hc attach f5-old` on the agents' machine."
                ),
                (
                    4,
                    "<!-- kepler-agent-stopped w4 -->\nAgent `w4` stopped without a PR. See why \
                     with `hc attach w4` on the agents' machine."
                ),
                (
                    6,
                    "<!-- kepler-agent-waits w6 -->\nAgent `w6` waits for an answer or a \
                     permission. Answer it with `hc attach w6` on the agents' machine."
                ),
                (
                    7,
                    "<!-- kepler-agent-error w7 -->\nAgent `w7` hit an error. Its screen: `hc \
                     read w7` on the agents' machine."
                ),
                (
                    8,
                    "<!-- kepler-agent-stopped w8 -->\nAgent `w8` ended with 2, and nothing came \
                     of it. Its screen: `hc read w8`."
                ),
            ]
        );
        let edits: Vec<_> = github
            .changes()
            .into_iter()
            .filter(|c| c.contains(" edit "))
            .collect();
        assert_eq!(
            edits,
            [
                "pr edit 5 --repo o/r --add-label blocked",
                "pr edit 5 --repo o/r --remove-label in-progress",
                "issue edit 4 --repo o/r --add-label blocked",
                "issue edit 4 --repo o/r --remove-label in-progress",
                // It still works on it, once somebody answers.
                "issue edit 6 --repo o/r --add-label blocked",
                "issue edit 7 --repo o/r --add-label blocked",
                "issue edit 7 --repo o/r --remove-label in-progress",
                "issue edit 8 --repo o/r --add-label blocked",
                "issue edit 8 --repo o/r --remove-label in-progress",
            ]
        );
        let before = github.calls.len();
        pass(&mut dispatcher, &mut host, &mut github).unwrap();
        let again: Vec<_> = github.calls[before..]
            .iter()
            .filter(|c| !c.contains("list"))
            .collect();
        assert_eq!(again, Vec::<&String>::new());
    }

    #[test]
    fn agents_hear_when_main_moves() {
        let mut github = Github::new(json!([]), json!([]));
        let mut host = Fake {
            agents: vec![
                agent("w4", Role::Worker, 4, "", State::Working),
                agent("w5", Role::Worker, 5, "", State::Blocked),
            ],
            branches: vec![],
            main: "one".into(),
            ..Fake::default()
        };
        let mut dispatcher = Dispatcher::default();
        pass(&mut dispatcher, &mut host, &mut github).unwrap();
        pass(&mut dispatcher, &mut host, &mut github).unwrap();
        assert_eq!(host.calls, Vec::<String>::new());
        host.main = "two".into();
        assert_eq!(
            pass(&mut dispatcher, &mut host, &mut github),
            Ok(Next::Again)
        );
        assert_eq!(
            host.calls,
            [
                "tell w4 main moved to two. Before your next push: git fetch origin && git merge \
                 origin/main, and rerun the quick checks if anything came in. No need to reply.",
                "changed one two",
            ]
        );
        host.main = "three".into();
        host.changed = true;
        assert_eq!(
            pass(&mut dispatcher, &mut host, &mut github),
            Ok(Next::Restart)
        );
    }

    #[test]
    fn a_failed_check_or_message_is_tried_again() {
        let mut github = Github::new(json!([]), json!([]));
        let mut host = Fake {
            agents: vec![
                agent("w4", Role::Worker, 4, "", State::Working),
                agent("w5", Role::Worker, 5, "", State::Working),
            ],
            main: "one".into(),
            fail_tell: vec!["w5".into()],
            fail_changed: true,
            ..Fake::default()
        };
        let mut dispatcher = Dispatcher::default();
        pass(&mut dispatcher, &mut host, &mut github).unwrap();
        host.main = "two".into();
        assert!(pass(&mut dispatcher, &mut host, &mut github).is_err());
        host.calls.clear();
        host.fail_tell.clear();
        host.fail_changed = false;
        host.changed = true;
        assert_eq!(
            pass(&mut dispatcher, &mut host, &mut github),
            Ok(Next::Restart)
        );
        // Only w5 hears again: w4 heard of `two` already.
        assert_eq!(host.calls.len(), 2, "{:?}", host.calls);
        assert!(host.calls[0].starts_with("tell w5 main moved to two."));
        assert_eq!(host.calls[1], "changed one two");
    }

    #[test]
    fn reads_the_harness() {
        let list = json!({ "terminals": [
            { "name": "x", "state": "live", "status": "working", "labels": {} },
            { "name": "f5-a", "state": "live", "status": "working", "turn": 0,
              "labels": { ROLE: "fixer", NUMBER: "5", HEAD: "a" } },
            { "name": "w1", "state": "live", "status": null, "turn": 0,
              "labels": { ROLE: "worker", NUMBER: "1" } },
            { "name": "w2", "state": "live", "status": "idle", "turn": 1,
              "labels": { ROLE: "worker", NUMBER: "2" } },
            { "name": "w3", "state": "live", "status": "blocked", "turn": 1,
              "labels": { ROLE: "worker", NUMBER: "3" } },
            { "name": "w4", "state": "live", "status": "error",
              "labels": { ROLE: "worker", NUMBER: "4" } },
            { "name": "m6-b", "state": "finished", "exit_code": 1,
              "labels": { ROLE: "merge-fixer", NUMBER: "6", HEAD: "b" } },
            { "name": "w7", "state": "live", "status": "done",
              "labels": { ROLE: "worker", NUMBER: "7" } },
        ]});
        let agents = parse_agents(&list.to_string()).unwrap();
        assert_eq!(
            agents,
            [
                agent("f5-a", Role::Fixer, 5, "a", State::Working),
                agent("w1", Role::Worker, 1, "", State::Starting),
                agent("w2", Role::Worker, 2, "", State::Done),
                agent("w3", Role::Worker, 3, "", State::Blocked),
                agent("w4", Role::Worker, 4, "", State::Error),
                agent("m6-b", Role::MergeFixer, 6, "b", State::Exited(Some(1))),
                agent("w7", Role::Worker, 7, "", State::Done),
            ]
        );
        let bad = json!({ "terminals": [{ "name": "w", "labels": { ROLE: "worker" } }] });
        assert!(parse_agents(&bad.to_string()).is_err());
        let bad = json!({ "terminals": [{ "labels": { ROLE: "worker", NUMBER: "1" } }] });
        assert!(parse_agents(&bad.to_string()).is_err());
        assert!(parse_agents("{}").is_err());
        assert!(parse_agents("no").is_err());
    }

    #[test]
    fn reads_the_settings_and_starts_with_them() {
        let settings = Settings::parse(DISPATCHER).unwrap();
        assert_eq!(settings.harness, "hc");
        let worker = agent("w8", Role::Worker, 8, "", State::Starting);
        let args = start_args(&settings, &worker, Path::new("/c/w8"), "the brief");
        let at = args.iter().position(|arg| arg == "--").unwrap();
        assert_eq!(
            args[..at].join(" "),
            "run --bg --no-parent --outlive-parent --name w8 --cwd /c/w8 --label \
             kepler.role=worker --label kepler.number=8 --label kepler.head="
        );
        assert_eq!(args.last().unwrap(), "the brief");
        for bad in [
            "harness = 'hc'\nagent = ['claude']\nmost = 1\npass = 1",
            "harness = 'hc'\nagent = ['{brief}', 1]\nmost = 1\npass = 1",
            "harness = 'hc'\nagent = ['{brief}']\nmost = 0\npass = 1",
            "harness = 'hc'\nmost = 1\npass = 1",
            "agent = ['{brief}']\nmost = 1\npass = 1",
            "not toml",
        ] {
            assert!(Settings::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn each_brief_fills_in() {
        for role in Role::ALL {
            let brief = read(
                Path::new("..")
                    .join(BRIEFS)
                    .join(format!("{}.md", role.name())),
            )
            .unwrap();
            let prs = list_one();
            let agent = agent("f5-a", role, 5, "abc", State::Starting);
            let filled = fill(&brief, "o/r", &agent, &prs);
            for key in ["{repo}", "{name}", "{number}", "{head}", "{branch}"] {
                assert!(brief.contains(key) || key != "{number}", "{role:?}");
                assert!(!filled.contains(key), "{role:?}: {filled}");
            }
            assert!(filled.contains("#5"), "{role:?}");
            if role.on_pr() {
                assert!(filled.contains("b5") && filled.contains("abc"), "{role:?}");
            }
            // The rules that each brief carries.
            for rule in ["Co-Authored-By", "\"${VAR:?}\"", "git merge origin/main"] {
                assert!(filled.contains(rule), "{role:?} lacks {rule}");
            }
        }
    }

    fn list_one() -> Vec<Pr> {
        pipeline::open("o/r", &mut |_: &[&str]| {
            Ok(json!([pr(5, "abc", &[])]).to_string())
        })
        .unwrap()
    }

    #[test]
    fn a_start_that_fails_takes_its_checkout_away() {
        let main = std::env::temp_dir().join(format!("kepler-agents-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&main);
        std::fs::create_dir_all(&main).unwrap();
        let git = |args: &[&str]| output_in(&main, "git", args).unwrap();
        git(&["init", "--quiet", "--initial-branch", "main"]);
        let commit = [
            "-c",
            "user.name=k",
            "-c",
            "user.email=k@k",
            "commit",
            "--quiet",
        ];
        git(&[&commit[..], &["--allow-empty", "-m", "one"]].concat());
        git(&["remote", "add", "origin", "."]);
        let settings = Settings {
            harness: "false".into(),
            ..Settings::parse(DISPATCHER).unwrap()
        };
        let mut real = Real {
            settings,
            main: main.clone(),
        };
        let worker = agent("w8", Role::Worker, 8, "", State::Starting);
        assert!(real.start(&worker, "refs/heads/main", "b").is_err());
        assert!(!real.checkout("w8").exists());
        // So the next try finds the place free.
        assert!(real.start(&worker, "refs/heads/main", "b").is_err());
        assert!(!git(&["worktree", "list"]).contains("w8"));
        std::fs::remove_dir_all(&main).unwrap();
    }

    #[test]
    fn the_unit_runs_the_dispatcher() {
        assert!(UNIT.contains("ExecStart=") && UNIT.contains("xtask agents"));
        assert!(UNIT.contains("Restart=always"));
    }
}
