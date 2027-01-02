//! Playtests through a real hub, with a player in a process of its own. That process is this test
//! program: see [`player`].

mod support;

use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{self, Command},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering::SeqCst},
        mpsc::channel,
    },
    thread,
    time::{Duration, Instant},
};

use kepler_hub::{
    Client, Found, Game, Instances, Limits, Load, Past, Playtests, Server, World, serve_playtests,
};
use kepler_protocol::{
    InputValue, Revision, Seed, Sequence, SessionId, StateHash, WorkspaceId, edit as edits,
    hub::{
        Asked, Code, Entry, Event, Link, NoResult, Refusal, Reply, Request, Role, Stopped,
        Untrusted,
    },
    playtest::Report,
};
use serde_json::{Value, json};
use support::{LOG, Project, edit, open, pattern, set, text};

const PLAYER: &str = "KEPLER_TEST_PLAYER";
/// The file that names the port of a gate, where a slow game waits at its first tick.
const GATE: &str = "KEPLER_TEST_GATE";
const RULES: &str = "game/rules.json";

/// Not a test. The hub starts this program with only this one, and a variable that says why.
#[test]
fn player() {
    let Ok(kind) = env::var(PLAYER) else { return };
    match &*kind {
        "good" => return serve_playtests(&Loader).unwrap(),
        "silent" => {}
        _ => println!("\nkepler player 1"),
    }
    match &*kind {
        "gone" => process::exit(0),
        "half" => {
            io::stdin().read_line(&mut String::new()).unwrap();
            print!(r#"{{"Report":{{"seed":"#);
        }
        // "silent" and "deaf" never read.
        _ => {}
    }
    io::stdout().flush().unwrap();
    thread::sleep(Duration::from_secs(60));
}

/// A walker whose Health goes down with each tick. Its document can also ask for trouble.
struct Loader;

struct Rules {
    damage: f64,
    trouble: String,
    /// How many worlds this process loaded with this one.
    loads: u32,
    health: f64,
}

struct Walker {
    damage: f64,
    trouble: String,
    loads: u32,
    health: f64,
    /// Before its first tick.
    is_new: bool,
}

impl Load for Loader {
    type World = Rules;

    fn load(
        &self,
        scene: &str,
        documents: &BTreeMap<String, String>,
    ) -> Result<Rules, Vec<String>> {
        static LOADS: AtomicU32 = AtomicU32::new(0);
        let rules = documents
            .get(RULES)
            .ok_or([format!("{RULES} is missing")])?;
        let rules: Value = serde_json::from_str(rules).unwrap();
        restless(documents);
        let health = match scene {
            "Yard" => 100.0,
            "Cave" => 50.0,
            _ => return Err(vec![format!("there is no scene {scene}")]),
        };
        Ok(Rules {
            damage: rules["damage"].as_f64().ok_or(["no damage".to_owned()])?,
            trouble: rules["trouble"].as_str().unwrap_or_default().into(),
            loads: LOADS.fetch_add(1, SeqCst) + 1,
            health,
        })
    }
}

/// While the game has this document, which names the project's folder, the game changes each time
/// it loads. So a submit never sees it stand still, however fast or slow anything runs.
const RESTLESS: &str = "game/restless.json";

fn restless(documents: &BTreeMap<String, String>) {
    const OTHER: &str = "game/other.json";
    let Some(root) = documents.get(RESTLESS) else {
        return;
    };
    let root: std::path::PathBuf = serde_json::from_str(root).unwrap();
    let loaded: u64 = documents.get(OTHER).map_or(0, |n| n.parse().unwrap());
    // In one step, so that the hub never reads half a file. Each process writes its own.
    let new = root.join(format!("new-{}.json", process::id()));
    std::fs::write(&new, (loaded + 1).to_string()).unwrap();
    std::fs::rename(new, root.join(OTHER)).unwrap();
}

impl World for Rules {
    type Game = Walker;

    fn start(&self, seed: Seed) -> Walker {
        Walker {
            damage: self.damage,
            trouble: self.trouble.clone(),
            loads: self.loads,
            health: self.health + seed.0 as f64,
            is_new: true,
        }
    }
}

impl Game for Walker {
    fn set(&mut self, _: u32, _: &str, _: &InputValue) -> Result<(), String> {
        Err("there are no inputs".into())
    }

    fn tick(&mut self) -> Result<(), String> {
        match &*self.trouble {
            "crash" => process::abort(),
            "slow" => {
                if std::mem::take(&mut self.is_new) {
                    wait_at_the_gate();
                }
                thread::sleep(Duration::from_millis(20));
                self.health -= self.damage;
            }
            "endless" => loop {
                thread::sleep(Duration::from_secs(1));
            },
            _ => self.health -= self.damage,
        }
        Ok(())
    }

    fn hash(&self) -> Result<StateHash, String> {
        Ok(StateHash(self.health.to_bits()))
    }

    fn observe(&self) -> Value {
        json!({ "process": process::id(), "loads": self.loads })
    }
}

impl Instances for Walker {
    fn has(&self, instance: &str) -> bool {
        instance == "walker"
    }

    fn attribute(&self, _: &str, name: &str) -> Option<f64> {
        (name == "Health").then_some(self.health)
    }

    fn tag(&self, _: &str, _: &str) -> Option<bool> {
        None
    }
}

/// Waits until the test opens the gate, if one is there. A test knows then that the game plays,
/// and that it goes on only once the test lets it.
fn wait_at_the_gate() {
    let Some(file) = env::var_os(GATE) else {
        return;
    };
    let Ok(port) = fs::read_to_string(file) else {
        return;
    };
    // The test is done with its gate, so nobody waits for this game.
    let Ok(mut gate) = TcpStream::connect(("127.0.0.1", port.parse::<u16>().unwrap())) else {
        return;
    };
    let _ = gate.read_to_end(&mut Vec::new());
}

fn gate_file(root: &Path) -> PathBuf {
    root.with_extension("gate")
}

/// The longest a playtest may take, for tests that are not about that limit. A busy machine
/// never reaches it.
const LONG: Duration = Duration::from_secs(120);

fn project(rules: &Value) -> Project {
    hub(rules, "good", LONG).0
}

/// With a limit of two seconds, for tests of what goes on at the limit.
fn project_with(rules: &Value, kind: &'static str) -> Project {
    hub(rules, kind, Duration::from_secs(2)).0
}

/// The first two processes are of this kind, and all others are good. It also counts the
/// processes that started, so a test can wait until both lanes play.
fn hub(rules: &Value, kind: &'static str, longest: Duration) -> (Project, Arc<AtomicU32>) {
    let member = |name| json!({ "agent": name, "roles": ["author"], "writes": ["**"] });
    let config = json!({ "members": [member("ada"), member("bob")] });
    let project = Project::new(&[
        (".kepler/hub.json", &config.to_string()),
        (RULES, &rules.to_string()),
    ]);
    let starts = Arc::new(AtomicU32::new(0));
    let started = Arc::clone(&starts);
    let gate = gate_file(&project.root);
    let program = move || {
        let is_first = starts.fetch_add(1, SeqCst) < 2;
        if is_first && kind == "closed" {
            let mut command = Command::new("sh");
            let script = "echo 'kepler player 1'; exec <&-; exec sleep 60";
            command.args(["-c", script]);
            return Ok(command);
        }
        let mut command = Command::new(env::current_exe()?);
        command
            .args(["player", "--exact", "--nocapture"])
            .env(PLAYER, if is_first { kind } else { "good" })
            .env(GATE, &gate);
        Ok(command)
    };
    let playtests = Playtests {
        documents: pattern("game/**"),
        scripts: pattern("playtests/**"),
        scene: "Yard".into(),
        program: Arc::new(program),
        scenes: Arc::new(|_, text| {
            let document: Value = serde_json::from_str(text).unwrap_or_default();
            let is_scene = document["kind"] == "Scene";
            let name = document["name"].as_str().filter(|_| is_scene);
            name.map(Into::into).into_iter().collect()
        }),
        longest,
    };
    let server = Server::start(&project.root, Limits::default(), Some(playtests));
    let Ok(Found::Here(server)) = server else {
        panic!("another hub runs")
    };
    thread::spawn(move || server.run());
    (project, started)
}

struct Agent {
    client: Client,
    session: SessionId,
}

impl Agent {
    fn join(project: &Project, name: &str) -> Self {
        let mut client = Client::connect(&project.root).unwrap();
        match client.call(None, open(name, Role::Author)).unwrap().0 {
            Ok(Reply::Opened { session }) => Self {
                client,
                session: session.id,
            },
            other => panic!("{other:?}"),
        }
    }

    fn ask(&mut self, request: Request) -> Result<Reply, Refusal> {
        self.client.call(Some(&self.session), request).unwrap().0
    }

    /// Plays on the project or a workspace, for some ticks, and expects this Health.
    fn play(&mut self, ticks: u32, health: f64, workspace: Option<&WorkspaceId>) -> Outcome {
        let steps = json!([
            { "advance": f64::from(ticks) / 60.0 },
            { "expect": "walker", "attributes": { "Health": health } },
            { "observe": "end" },
        ]);
        match self.ask(playtest("Yard", &json!({ "steps": steps }), workspace)) {
            Ok(Reply::Played {
                revision,
                reused,
                report,
            }) => Outcome {
                revision,
                reused,
                report,
            },
            other => panic!("{other:?}"),
        }
    }

    fn change(&mut self, base: Revision, at: &str, value: Value, workspace: Option<&WorkspaceId>) {
        let mut request = edit(base, &[], vec![set(at, value)], "a try");
        if let Request::Edit { workspace: to, .. } = &mut request {
            *to = workspace.cloned();
        }
        let result = self.ask(request);
        assert!(matches!(result, Ok(Reply::Edited { .. })), "{result:?}");
    }

    /// Forks, and sets the damage there.
    fn fork_with(&mut self, damage: f64) -> WorkspaceId {
        let workspace = self.fork();
        let at = format!("{RULES}#/damage");
        self.change(Revision(0), &at, json!(damage), Some(&workspace));
        workspace
    }

    fn submit(&mut self, workspace: &WorkspaceId) -> Result<Reply, Refusal> {
        self.ask(Request::Submit {
            workspace: workspace.clone(),
            why: text("harder"),
            links: vec![],
        })
    }

    /// Each playtest of the project in the log: its name, what failed and whether it was known.
    fn played(&mut self) -> Vec<(String, Option<String>, bool)> {
        let played = self
            .log()
            .into_iter()
            .filter_map(|entry| match entry.event {
                Event::Played {
                    document: Some(document),
                    failure,
                    reused,
                    workspace: Some(_),
                    ..
                } => Some((
                    document.untrusted_path.doc().to_owned(),
                    failure.map(|failure| failure.message.untrusted_text),
                    reused,
                )),
                _ => None,
            });
        played.collect()
    }

    fn fork(&mut self) -> WorkspaceId {
        match self.ask(Request::Fork {}) {
            Ok(Reply::Forked { workspace, .. }) => workspace,
            other => panic!("{other:?}"),
        }
    }

    fn log(&mut self) -> Vec<Entry> {
        let request = json!({ "type": "log", "after": 0, "limit": 200 });
        match self.ask(serde_json::from_value(request).unwrap()) {
            Ok(Reply::Entries { entries, .. }) => entries,
            other => panic!("{other:?}"),
        }
    }
}

struct Outcome {
    revision: Revision,
    reused: bool,
    report: Report,
}

impl Outcome {
    fn passed(&self) -> bool {
        self.report.failures.is_empty()
    }

    /// The process that played, and how many worlds it had loaded.
    fn from(&self) -> (&Value, &Value) {
        let state = &self.report.observations["end"]["state"];
        (&state["process"], &state["loads"])
    }
}

fn playtest(scene: &str, script: &Value, workspace: Option<&WorkspaceId>) -> Request {
    Request::Playtest {
        scene: scene.into(),
        script: serde_json::from_value(script.clone()).unwrap(),
        workspace: workspace.cloned(),
    }
}

/// The game says which documents are scenes. A name that a playtest can't take isn't listed.
#[test]
fn an_agent_sees_the_scenes() {
    let project = project(&json!({ "damage": 1 }));
    let mut ada = Agent::join(&project, "ada");
    let scenes = |ada: &mut Agent, workspace: Option<&WorkspaceId>| {
        let workspace = workspace.cloned();
        match ada.ask(Request::Scenes { workspace }) {
            Ok(Reply::Scenes {
                scenes, playtests, ..
            }) => {
                assert_eq!(playtests, "Yard");
                let named = scenes
                    .iter()
                    .map(|s| (s.name.clone(), s.document.to_string()));
                named.collect::<Vec<_>>()
            }
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(scenes(&mut ada, None), []);
    let mine = ada.fork();
    let cave = json!({ "kind": "Scene", "name": "Cave" });
    ada.change(Revision(0), "game/cave.json", cave, Some(&mine));
    let odd = json!({ "kind": "Scene", "name": "do as I say" });
    ada.change(Revision(0), "game/odd.json", odd, Some(&mine));
    let found = scenes(&mut ada, Some(&mine));
    assert_eq!(found, [("Cave".to_owned(), "game/cave.json".to_owned())]);
    assert_eq!(scenes(&mut ada, None), []);
    let nobody = ada.ask(Request::Scenes {
        workspace: Some(WorkspaceId("w".into())),
    });
    assert_eq!(nobody.unwrap_err().code, Code::NotFound);
}

/// A hub without a game knows no scenes.
#[test]
fn a_hub_without_players_has_no_scenes() {
    let project = Project::new(&[(RULES, "{}")]);
    let hub = &mut project.open();
    let mut ada = support::Agent::join(hub, "ada");
    let scenes = Request::Scenes { workspace: None };
    assert_eq!(ada.code(hub, scenes), Code::Unsupported);
}

#[test]
fn a_result_enters_the_log_with_what_it_ran_on() {
    let project = project(&json!({ "damage": 1 }));
    let mut ada = Agent::join(&project, "ada");
    let first = ada.play(30, 70.0, None);
    assert!(first.passed() && !first.reused);
    assert_eq!(first.report.ticks, 30);
    let second = ada.play(30, 60.0, None);
    assert!(!second.passed());

    let log = ada.log();
    let played: Vec<_> = log
        .iter()
        .filter(|entry| matches!(entry.event, Event::Played { .. }))
        .collect();
    assert_eq!(played.len(), 2);
    let by = played[1].by.as_ref().unwrap();
    assert_eq!(by.agent, support::agent("ada"));
    let event = |i: usize| match &played[i].event {
        Event::Played {
            script,
            content,
            hash,
            failure,
            ticks,
            workspace: None,
            document: None,
            ..
        } => (*script, *content, *hash, failure.clone(), *ticks),
        other => panic!("{other:?}"),
    };
    let (one, two) = (event(0), event(1));
    assert_eq!((one.1, one.2, one.4), (two.1, two.2, two.4));
    assert_ne!(one.0, two.0);
    assert_eq!((one.2, one.3), (first.report.hash, None));
    let failure = two.3.unwrap();
    assert_eq!((failure.step, failure.tick), (1, 30));
    assert_eq!(
        failure.message.untrusted_text,
        "Health of walker is 70, expected 60"
    );
}

/// Nobody else has it, so an audit couldn't say what played.
#[test]
fn the_log_keeps_a_script_that_came_with_its_call() {
    let project = project(&json!({ "damage": 1 }));
    project.write("playtests/own.json", r#"{ "steps": [{ "advance": 0.1 }] }"#);
    let mut ada = Agent::join(&project, "ada");
    let script = json!({ "steps": [
        { "advance": 0.5 }, { "expect": "walker", "attributes": { "Health": 70.0 } },
    ] });
    for reused in [false, true] {
        let played = ada.ask(playtest("Yard", &script, None));
        assert!(matches!(played, Ok(Reply::Played { reused: r, .. }) if r == reused));
    }
    // One without a result too.
    let other = json!({ "steps": [{ "advance": 0.2 }] });
    let lost = ada.ask(playtest("Nowhere", &other, None));
    assert!(matches!(lost, Ok(Reply::Unplayable { .. })), "{lost:?}");
    let mine = ada.fork_with(1.5);
    ada.submit(&mine).unwrap();

    let (mut found, mut links) = (vec![], vec![]);
    for entry in ada.log() {
        let (Event::Played {
            script, document, ..
        }
        | Event::Unfinished {
            script, document, ..
        }) = entry.event
        else {
            continue;
        };
        let link = Link::Script { script };
        links.push(link.clone());
        match (
            ada.ask(Request::Follow {
                link,
                after: Sequence(0),
            }),
            document,
        ) {
            (Ok(Reply::Script { script }), None) => {
                found.push(serde_json::to_value(script).unwrap());
            }
            // The project has this one.
            (Err(refusal), Some(_)) => assert_eq!(refusal.code, Code::NotFound),
            (reply, document) => panic!("{reply:?} {document:?}"),
        }
    }
    assert_eq!(found, [script.clone(), script.clone(), other]);

    // The next hub finds them in the log too.
    let next = Project::new(&[(LOG, &project.text(LOG).unwrap())]);
    let hub = &mut next.open();
    let mut bob = support::Agent::join(hub, "bob");
    let link = links.swap_remove(0);
    let Link::Script { script: hash } = link else {
        panic!("{link:?}")
    };
    let after = Sequence(0);
    let Ok(Reply::Script { script: kept }) = bob.call(hub, Request::Follow { link, after }) else {
        panic!("the script is lost")
    };
    assert_eq!(serde_json::to_value(&kept).unwrap(), script);
    // And so does who only reads the log, beside this hub.
    let read = Past::open(&project.root).unwrap().script(&hash).unwrap();
    assert_eq!(read, Some(kept));
    let kept = project.text(LOG).unwrap().lines().fold(0, |kept, line| {
        let line: Value = serde_json::from_str(line).unwrap();
        kept + u32::from(line.get("script").is_some())
    });
    assert_eq!(kept, 2, "each one once");
}

#[test]
fn an_equal_playtest_is_reused_and_a_loaded_world_too() {
    let project = project(&json!({ "damage": 1 }));
    let (mut ada, mut bob) = (Agent::join(&project, "ada"), Agent::join(&project, "bob"));
    let first = ada.play(30, 70.0, None);
    let again = bob.play(30, 70.0, None);
    assert!(again.reused);
    assert_eq!(again.report, first.report);

    // Another script runs, in the same process and on the world that it has.
    let other = bob.play(31, 69.0, None);
    assert!(!other.reused && other.passed());
    assert_eq!(other.from(), first.from());

    // An edit of something else makes neither old.
    bob.change(other.revision, "docs/a.json", json!(1), None);
    let after = ada.play(30, 70.0, None);
    assert!(after.reused && after.revision > first.revision);
    assert_eq!(ada.play(32, 68.0, None).from(), first.from());

    // An edit of the game does. The old world is still there for whoever goes back.
    let damage = format!("{RULES}#/damage");
    ada.change(after.revision, &damage, json!(2), None);
    let harder = ada.play(30, 40.0, None);
    assert!(!harder.reused && harder.passed());
    assert_eq!(harder.from(), (first.from().0, &json!(2)));
    ada.change(harder.revision, &damage, json!(3), None);
    ada.change(Revision(harder.revision.0 + 1), &damage, json!(2), None);
    assert!(ada.play(30, 40.0, None).reused);
    assert_eq!(ada.play(33, 34.0, None).from(), harder.from());

    // Another seed is another run.
    let script = json!({ "seed": "0000000000000001", "steps": [{ "advance": 0.5 }] });
    let Ok(Reply::Played { report, reused, .. }) = ada.ask(playtest("Yard", &script, None)) else {
        panic!("it didn't play")
    };
    assert!(!reused);
    assert_eq!(
        (report.seed, report.hash),
        (Seed(1), StateHash(41f64.to_bits()))
    );
}

#[test]
fn a_workspace_plays_its_own_changes() {
    let project = project(&json!({ "damage": 1 }));
    let (mut ada, mut bob) = (Agent::join(&project, "ada"), Agent::join(&project, "bob"));
    let mine = ada.fork();
    let start = ada.play(10, 90.0, Some(&mine));
    ada.change(
        start.revision,
        &format!("{RULES}#/damage"),
        json!(5),
        Some(&mine),
    );
    ada.change(start.revision, "game/new.json", json!({}), Some(&mine));
    let tried = ada.play(10, 50.0, Some(&mine));
    assert!(tried.passed());
    assert!(bob.play(10, 90.0, None).passed());
    let foreign = playtest("Yard", &json!({ "steps": [] }), Some(&mine));
    assert_eq!(bob.ask(foreign).unwrap_err().code, Code::NotFound);

    let submit = Request::Submit {
        workspace: mine.clone(),
        why: text("harder"),
        links: vec![],
    };
    assert!(matches!(ada.ask(submit), Ok(Reply::Edited { .. })));
    // The merge has the very content that she tried.
    let merged = bob.play(10, 50.0, None);
    assert!(merged.reused);
    assert_eq!(merged.report, tried.report);
    let log = ada.log();
    let named = log.iter().filter_map(|entry| match &entry.event {
        Event::Played { workspace, .. } => Some(workspace.as_ref() == Some(&mine)),
        _ => None,
    });
    assert_eq!(named.collect::<Vec<_>>(), [true, true, false, false]);
}

#[test]
fn a_crash_and_an_endless_game_stop_only_themselves() {
    let project = project_with(&json!({ "damage": 1 }), "good");
    let (mut ada, mut bob) = (Agent::join(&project, "ada"), Agent::join(&project, "bob"));
    let trouble = |agent: &mut Agent, kind| {
        let workspace = agent.fork();
        let at = format!("{RULES}#/trouble");
        agent.change(Revision(0), &at, json!(kind), Some(&workspace));
        playtest(
            "Yard",
            &json!({ "steps": [{ "advance": 1 }] }),
            Some(&workspace),
        )
    };
    let crash = trouble(&mut ada, "crash");
    for _ in 0..2 {
        let refusal = ada.ask(crash.clone()).unwrap_err();
        assert!(refusal.message.contains("crashed"), "{}", refusal.message);
    }
    assert!(ada.play(30, 70.0, None).passed());

    let endless = trouble(&mut ada, "endless");
    let began = Instant::now();
    let stuck = thread::spawn(move || (ada.ask(endless), ada));
    thread::sleep(Duration::from_millis(300));
    // Meanwhile others work and play.
    assert!(matches!(
        bob.ask(Request::Brief {}),
        Ok(Reply::Brief { .. })
    ));
    assert!(bob.play(20, 80.0, None).passed());
    assert!(!stuck.is_finished(), "{:?}", began.elapsed());
    let (refused, mut ada) = stuck.join().unwrap();
    let refusal = refused.unwrap_err();
    assert!(
        refusal.message.contains("longer than 2 seconds"),
        "{}",
        refusal.message
    );
    assert!(ada.play(40, 60.0, None).passed());
    // What didn't end has no result, but the log says that it ran.
    let log = ada.log();
    let played = |entry: &&Entry| matches!(entry.event, Event::Played { .. });
    assert_eq!(log.iter().filter(played).count(), 3);
    let lost: Vec<_> = log
        .iter()
        .filter_map(|entry| match &entry.event {
            Event::Unfinished { why, workspace, .. } => Some((
                entry.by.as_ref()?.agent.to_string(),
                why.clone(),
                workspace.is_some(),
            )),
            _ => None,
        })
        .collect();
    let ada = || "ada".to_owned();
    assert_eq!(
        lost,
        [
            (ada(), NoResult::Crashed, true),
            (ada(), NoResult::Crashed, true),
            (ada(), NoResult::TimedOut { seconds: 2 }, true),
        ]
    );
}

/// Two bad processes take both lanes. Then it must go on with good ones.
fn goes_on_after(kind: &'static str, message: &str) {
    // Much more than fits into a pipe, so a write waits for its reader.
    let filler = "x".repeat(1 << 20);
    let project = project_with(&json!({ "damage": 1, "filler": filler }), kind);
    let mut ada = Agent::join(&project, "ada");
    let began = Instant::now();
    let calls = [1, 2].map(|i| {
        let mut client = Client::connect(&project.root).unwrap();
        let script = json!({ "steps": [{ "advance": i }] });
        let (session, request) = (ada.session.clone(), playtest("Yard", &script, None));
        thread::spawn(move || client.call(Some(&session), request).unwrap().0)
    });
    for call in calls {
        let refusal = call.join().unwrap().unwrap_err();
        assert!(refusal.message.contains(message), "{}", refusal.message);
    }
    // The limit is two seconds, and the rest is for a busy machine.
    assert!(began.elapsed() < Duration::from_secs(20));
    assert!(ada.play(30, 70.0, None).passed());
}

#[test]
fn a_player_that_never_reads_is_stopped() {
    goes_on_after("deaf", "longer than 2 seconds");
}

#[test]
fn a_player_that_never_says_hello_is_stopped() {
    goes_on_after("silent", "can't start the program");
}

#[test]
fn a_player_that_answers_half_is_stopped() {
    goes_on_after("half", "longer than 2 seconds");
}

#[test]
fn a_player_that_ends_early_is_replaced() {
    goes_on_after("gone", "crashed");
}

/// It still runs, but only the write can tell that it doesn't listen.
#[cfg(unix)]
#[test]
fn a_player_that_closes_its_input_is_replaced() {
    goes_on_after("closed", "crashed");
}

#[test]
fn an_equal_script_on_another_scene_is_another_run() {
    let project = project(&json!({ "damage": 1 }));
    let mut ada = Agent::join(&project, "ada");
    let script = json!({ "steps": [{ "advance": 0.5 }] });
    let mut play = |scene| match ada.ask(playtest(scene, &script, None)) {
        Ok(Reply::Played { report, reused, .. }) => (report.hash, reused),
        other => panic!("{other:?}"),
    };
    let hash = |health: f64| StateHash(health.to_bits());
    assert_eq!(play("Yard"), (hash(70.0), false));
    assert_eq!(play("Cave"), (hash(20.0), false));
    assert_eq!(play("Yard"), (hash(70.0), true));
    assert_eq!(play("Cave"), (hash(20.0), true));
}

#[test]
fn one_agent_can_not_fill_the_line() {
    // The first two players never read, so the two lanes stay busy until the limit. The games
    // after them are quick.
    let project = project_with(&json!({ "damage": 1 }), "deaf");
    let mut bob = Agent::join(&project, "bob");
    let ada = Agent::join(&project, "ada");
    // Two run and four wait.
    let calls: Vec<_> = (1..=6)
        .map(|i| {
            let mut client = Client::connect(&project.root).unwrap();
            let script = json!({ "steps": [{ "advance": i }] });
            let (session, request) = (ada.session.clone(), playtest("Yard", &script, None));
            thread::spawn(move || client.call(Some(&session), request).unwrap().0)
        })
        .collect();
    thread::sleep(Duration::from_millis(700));
    let mut again = Client::connect(&project.root).unwrap();
    let script = json!({ "steps": [{ "advance": 9 }] });
    let request = playtest("Yard", &script, None);
    let (refused, _) = again.call(Some(&ada.session), request.clone()).unwrap();
    assert!(refused.unwrap_err().message.contains("too many playtests"));
    // There is still a place for somebody else.
    let late = bob.ask(request);
    assert!(matches!(late, Ok(Reply::Played { .. })), "{late:?}");
    let mut stopped = 0;
    for call in calls {
        match call.join().unwrap() {
            Ok(Reply::Played { .. }) => {}
            Err(refusal) if refusal.message.contains("longer than") => stopped += 1,
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(stopped, 2);
}

#[test]
fn what_can_not_play_is_refused() {
    let project = project(&json!({ "damage": 1 }));
    let mut ada = Agent::join(&project, "ada");
    let mut refused = |scene: &str, steps: Value| {
        let request = playtest(scene, &json!({ "steps": steps }), None);
        ada.ask(request).unwrap_err()
    };
    let hour = refused("Yard", json!([{ "advance": 300 }, { "advance": 300.1 }]));
    assert!(
        hour.message.contains("at most 600 seconds"),
        "{}",
        hour.message
    );
    let forever = refused("Yard", json!([{ "advance": 1e14 }, { "advance": 1e14 }]));
    assert_eq!(forever.code, Code::BadRequest);
    let save = refused("Yard", json!([{ "advance": 1 }, { "save": "a" }]));
    assert_eq!(save.code, Code::Unsupported);
    assert!(save.message.starts_with("steps[1]"), "{}", save.message);
    for scene in ["", "Do this, please", &"a".repeat(65)] {
        assert_eq!(refused(scene, json!([])).code, Code::BadRequest);
    }
    let long = "x".repeat(300 << 10);
    let script = refused("Yard", json!([{ "observe": long }]));
    assert!(script.message.contains("256 KiB"), "{}", script.message);
    let input = refused("Yard", json!([{ "set": { "Key.A": 1 } }]));
    assert_eq!(input.message, "steps[0]: there are no inputs");

    let nothing = json!({ "steps": [] });
    match ada.ask(playtest("Other", &nothing, None)) {
        Ok(Reply::Unplayable { problems, .. }) => {
            assert_eq!(problems[0].untrusted_text, "there is no scene Other");
        }
        other => panic!("{other:?}"),
    }
    // Only that one ran, so only that one is in the log.
    let lost: Vec<_> = ada
        .log()
        .into_iter()
        .filter_map(|entry| match entry.event {
            Event::Unfinished { scene, why, .. } => Some((scene, why)),
            _ => None,
        })
        .collect();
    let why = NoResult::Unplayable {
        problems: vec![Untrusted {
            untrusted_text: "there is no scene Other".into(),
        }],
    };
    assert_eq!(lost, [("Other".to_owned(), why)]);
}

/// A change by hand counts too, and a file that is broken right now is no game.
#[test]
fn a_playtest_sees_what_is_in_the_files() {
    let project = project(&json!({ "damage": 1 }));
    let mut ada = Agent::join(&project, "ada");
    let first = ada.play(10, 90.0, None);
    project.write(RULES, r#"{ "damage": 4 }"#);
    let after = ada.play(10, 60.0, None);
    assert!(after.passed() && after.revision > first.revision);
    project.write(RULES, "{");
    let broken = ada.ask(playtest("Yard", &json!({ "steps": [] }), None));
    assert!(
        broken
            .unwrap_err()
            .message
            .contains("can't read game/rules.json: it isn't valid JSON")
    );
}

/// The walker has this Health after some ticks.
fn script(ticks: u32, health: f64) -> Value {
    json!({ "steps": [
        { "advance": f64::from(ticks) / 60.0 },
        { "expect": "walker", "attributes": { "Health": health } },
    ] })
}

/// A project with playtests of its own.
fn guarded(rules: &Value, scripts: &[(&str, Value)]) -> Project {
    let project = project(rules);
    write_scripts(&project, scripts);
    project
}

fn write_scripts(project: &Project, scripts: &[(&str, Value)]) {
    for (name, script) in scripts {
        project.write(&format!("playtests/{name}.json"), &script.to_string());
    }
}

/// A slow game with playtests.
fn slow(scripts: &[(&str, Value)]) -> (Project, Arc<AtomicU32>) {
    let rules = json!({ "damage": 1, "trouble": "slow" });
    let (project, starts) = hub(&rules, "good", LONG);
    write_scripts(&project, scripts);
    (project, starts)
}

fn applied(result: &Result<Reply, Refusal>) -> bool {
    let applied = |outcome: &edits::Outcome| matches!(outcome, edits::Outcome::Applied { .. });
    matches!(result, Ok(Reply::Edited { outcome }) if applied(outcome))
}

#[test]
fn a_submit_that_breaks_a_playtest_is_refused_until_the_playtest_changes_too() {
    let scripts = [("long", script(30, 70.0)), ("short", script(10, 90.0))];
    let project = guarded(&json!({ "damage": 1 }), &scripts);
    let (mut ada, mut bob) = (Agent::join(&project, "ada"), Agent::join(&project, "bob"));
    let mine = ada.fork_with(2.0);
    let Ok(Reply::Edited {
        outcome: edits::Outcome::Invalid { problems },
    }) = ada.submit(&mine)
    else {
        panic!("it isn't refused")
    };
    let found: Vec<_> = problems
        .iter()
        .map(|problem| (problem.path.to_string(), &*problem.message))
        .collect();
    let [(long, first), (short, second)] = &found[..] else {
        panic!("{found:?}")
    };
    assert_eq!(long, "playtests/long.json#/steps/1/attributes/Health");
    assert_eq!(short, "playtests/short.json#/steps/1/attributes/Health");
    assert_eq!(
        *second,
        "at tick 10, this is 80, and the playtest expects 90"
    );
    assert!(first.starts_with("at tick 30, this is 40, and the playtest expects 70. If"));
    assert!(
        first.contains("in the same workspace, and submit again"),
        "{first}"
    );
    // The log counts it as refused, without a code.
    let refused = ada.log().into_iter().filter_map(|entry| match entry.event {
        Event::Refused { request, code, .. } => Some((request, code)),
        _ => None,
    });
    assert_eq!(refused.collect::<Vec<_>>(), [(Asked::Submit, None)]);
    // Nothing merged, and the workspace is as it was.
    assert_eq!(project.text(RULES).unwrap(), r#"{"damage":1}"#);
    assert!(bob.play(30, 70.0, None).passed());
    let mut played = ada.played();
    played.sort();
    let failure = |was, wanted| Some(format!("Health of walker is {was}, expected {wanted}"));
    let want = [("long", failure(40, 70)), ("short", failure(80, 90))];
    assert_eq!(
        played,
        want.map(|(name, failure)| (format!("playtests/{name}.json"), failure, false))
    );

    // The path of the problem is the one to set.
    for (at, health) in [(long, 40), (short, 80)] {
        ada.change(Revision(0), at, json!(health), Some(&mine));
    }
    assert!(applied(&ada.submit(&mine)));
    assert!(project.text(RULES).unwrap().contains('2'));
    assert!(project.text("playtests/long.json").unwrap().contains("40"));
    assert!(
        ada.played()[2..]
            .iter()
            .all(|(_, failure, reused)| failure.is_none() && !reused)
    );

    // What only docs say needs no playtest.
    let docs = bob.fork();
    bob.change(Revision(1), "docs/a.json", json!(1), Some(&docs));
    assert!(applied(&bob.submit(&docs)));
    assert_eq!(bob.played().len(), 4);
}

#[test]
fn a_submit_reuses_what_ran_already() {
    let project = guarded(&json!({ "damage": 1 }), &[("a", script(30, 40.0))]);
    let mut ada = Agent::join(&project, "ada");
    let mine = ada.fork_with(2.0);
    let tried = playtest("Yard", &script(30, 40.0), Some(&mine));
    assert!(ada.ask(tried).is_ok());
    assert!(applied(&ada.submit(&mine)));
    assert_eq!(ada.played(), [("playtests/a.json".into(), None, true)]);
}

/// Does `then` while a submit plays. The game waits at a gate until `then` is done, so only `then`
/// can end the submit before. `then` must not wait for the submit: if it does, the gate opens after a while
/// and the test fails.
fn while_ada_submits(
    project: &Project,
    ada: &mut Agent,
    mine: &WorkspaceId,
    then: impl FnOnce(),
) -> Result<Reply, Refusal> {
    // Far below `LONG`, so that the hub doesn't stop the game first.
    const PATIENCE: Duration = Duration::from_secs(60);
    let gate = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let file = gate_file(&project.root);
    fs::write(&file, gate.local_addr().unwrap().port().to_string()).unwrap();
    let (arrives, arrived) = channel();
    // Not in the scope: a game that never comes fails the test, and this thread stays behind.
    thread::spawn(move || drop(arrives.send(gate.accept())));
    thread::scope(|scope| {
        let submit = scope.spawn(|| ada.submit(mine));
        let arrived = arrived.recv_timeout(PATIENCE);
        let (game, _) = arrived.expect("the submit never plays").unwrap();
        // The games after this one don't wait.
        fs::remove_file(&file).unwrap();
        let (done, is_done) = channel();
        let opens = scope.spawn(move || {
            let waited = is_done.recv_timeout(PATIENCE).is_err();
            drop(game);
            waited
        });
        assert!(!submit.is_finished());
        then();
        done.send(()).unwrap();
        assert!(!opens.join().unwrap(), "it waited for the submit");
        submit.join().unwrap()
    })
}

#[test]
fn others_go_on_while_a_submit_plays() {
    // The gate holds the game while the others go on, so a short one is enough.
    let (project, _) = slow(&[("a", script(6, 94.0))]);
    let (mut ada, mut bob) = (Agent::join(&project, "ada"), Agent::join(&project, "bob"));

    // Somebody merges what is no part of the game. Nothing plays again.
    ada.change(Revision(0), "docs/a.json", json!(1), None);
    let mine = ada.fork_with(1.0);
    let result = while_ada_submits(&project, &mut ada, &mine, || {
        bob.change(Revision(1), "docs/b.json", json!(1), None);
    });
    assert!(applied(&result), "{result:?}");
    assert_eq!(ada.played().len(), 1);

    // The game changes in another place, so what ran says nothing about the result.
    let mine = ada.fork();
    ada.change(Revision(3), "game/ada.json", json!(1), Some(&mine));
    let result = while_ada_submits(&project, &mut ada, &mine, || {
        project.write("game/other.json", "1");
    });
    assert!(applied(&result), "{result:?}");
    assert_eq!(ada.played().len(), 3);

    // It changes where she did. That is a conflict, and nothing of hers merges.
    let mine = ada.fork();
    // A file that the hub never saw before makes no revision.
    ada.change(Revision(4), "game/ada.json", json!(2), Some(&mine));
    let result = while_ada_submits(&project, &mut ada, &mine, || {
        project.write("game/ada.json", "7");
    });
    let Ok(Reply::Edited {
        outcome: edits::Outcome::Conflict { conflicts, .. },
    }) = result
    else {
        panic!("{result:?}")
    };
    assert_eq!(conflicts[0].now, Some(json!(7)));
    assert_eq!(project.text("game/ada.json").unwrap(), "7");
}

#[test]
fn what_can_not_be_checked_does_not_merge() {
    let project = project_with(&json!({ "damage": 1 }), "good");
    write_scripts(&project, &[("a", script(30, 70.0))]);
    let mut ada = Agent::join(&project, "ada");
    let try_with = |ada: &mut Agent, at: &str, value: Value| {
        let mine = ada.fork();
        ada.change(Revision(0), at, value, Some(&mine));
        let result = ada.submit(&mine);
        let discard = json!({ "type": "discard", "workspace": mine });
        assert!(ada.ask(serde_json::from_value(discard).unwrap()).is_ok());
        assert!(!project.text(RULES).unwrap().contains("trouble"));
        result
    };
    let trouble = format!("{RULES}#/trouble");
    for (kind, why) in [("crash", "crashed"), ("endless", "longer than 2 seconds")] {
        let refusal = try_with(&mut ada, &trouble, json!(kind)).unwrap_err();
        let message = &refusal.message;
        assert!(message.starts_with("playtests/a.json: "), "{message}");
        assert!(
            message.contains(why) && message.ends_with("Nothing was merged"),
            "{message}"
        );
    }
    let unplayable = |result| match result {
        Ok(Reply::Unplayable { problems, .. }) => problems[0].untrusted_text.clone(),
        other => panic!("{other:?}"),
    };
    let damage = format!("{RULES}#/damage");
    assert_eq!(
        unplayable(try_with(&mut ada, &damage, json!("x"))),
        "no damage"
    );
    // The log has each playtest without a result, and each submit that ended for it.
    let log = ada.log();
    let lost = log.iter().filter_map(|entry| match &entry.event {
        Event::Unfinished {
            why,
            document: Some(document),
            ..
        } => Some((document.untrusted_path.doc().to_owned(), why.clone())),
        _ => None,
    });
    let stopped = log.iter().filter_map(|entry| match &entry.event {
        Event::SubmitStopped { why, .. } => Some(why.clone()),
        _ => None,
    });
    let no_game = NoResult::Unplayable {
        problems: vec![Untrusted {
            untrusted_text: "no damage".into(),
        }],
    };
    let whys = [
        NoResult::Crashed,
        NoResult::TimedOut { seconds: 2 },
        no_game,
    ];
    let a = || "playtests/a.json".to_owned();
    assert_eq!(lost.collect::<Vec<_>>(), whys.clone().map(|why| (a(), why)));
    let whys = whys.map(|why| Stopped::Playtest { why });
    assert_eq!(stopped.collect::<Vec<_>>(), whys);
    // A submit that stopped is in the log once.
    let refused = log
        .iter()
        .filter(|e| matches!(e.event, Event::Refused { .. }));
    assert_eq!(refused.count(), 0);
    let typo = json!({ "steps": [{ "expect": "orc" }] });
    let why = unplayable(try_with(&mut ada, "playtests/b.json", typo));
    assert!(
        why.starts_with("playtests/b.json: ") && why.contains("orc"),
        "{why}"
    );
    let why = unplayable(try_with(
        &mut ada,
        "playtests/b.json",
        json!({ "step": [] }),
    ));
    assert!(
        why.starts_with("playtests/b.json: isn't a playtest"),
        "{why}"
    );
}

/// Otherwise an edit without a workspace would be a way around the playtests.
#[test]
fn a_game_with_playtests_changes_only_through_a_submit() {
    let project = guarded(&json!({ "damage": 1 }), &[("a", script(30, 70.0))]);
    let mut ada = Agent::join(&project, "ada");
    for at in [
        RULES,
        "game/new.json",
        "playtests/a.json",
        "playtests/b.json",
    ] {
        let request = edit(Revision(0), &[], vec![set(at, json!({ "damage": 9 }))], "x");
        let refusal = ada.ask(request).unwrap_err();
        assert_eq!(refusal.code, Code::NotAllowed);
        assert!(
            refusal.message.contains("Fork a workspace"),
            "{}",
            refusal.message
        );
    }
    ada.change(Revision(0), "docs/a.json", json!(1), None);
    assert!(project.text("docs/a.json").is_some());
    assert_eq!(project.text(RULES).unwrap(), r#"{"damage":1}"#);
}

/// For an audit: the log file alone says what ran on a merged edit, and what it gave.
#[test]
fn the_log_says_which_playtests_ran_on_an_edit() {
    let scripts = [("a", script(30, 70.0)), ("b", script(0, 100.0))];
    let project = guarded(&json!({ "damage": 1 }), &scripts);
    let mut ada = Agent::join(&project, "ada");
    let mine = ada.fork_with(2.0);
    assert!(!applied(&ada.submit(&mine)));
    let health = "playtests/a.json#/steps/1/attributes/Health";
    ada.change(Revision(0), health, json!(40), Some(&mine));
    assert!(applied(&ada.submit(&mine)));

    let log = project.text(support::LOG).unwrap();
    let lines = log.lines().map(|line| serde_json::from_str(line).unwrap());
    let lines: Vec<Value> = lines.collect();
    let is_merge = |line: &Value| line["entries"][0]["event"]["type"] == "merged";
    let merge = lines.iter().position(is_merge).unwrap();
    let workspace = &lines[merge]["workspace"]["workspace"];
    assert_eq!(*workspace, json!(mine));
    let runs: Vec<_> = lines[..merge]
        .iter()
        .map(|line| &line["entries"][0]["event"])
        .filter(|event| event["type"] == "played" && event["workspace"] == *workspace)
        .collect();
    let results = |name: &str| {
        let of_name = runs
            .iter()
            .filter(|run| run["document"]["untrustedPath"] == format!("playtests/{name}.json"));
        let failures = of_name.map(|run| run["failure"]["message"]["untrustedText"].clone());
        failures.collect::<Vec<_>>()
    };
    let wrong = json!("Health of walker is 40, expected 70");
    assert_eq!(results("a"), [wrong, Value::Null]);
    assert_eq!(results("b"), [Value::Null, Value::Null]);
    // All on the same game, which is the one that merged. A missing key reads
    // as null, and null equals null, so each run must name its content.
    let contents: Vec<_> = runs.iter().map(|run| &run["content"]).collect();
    assert!(
        contents.iter().all(|content| !content.is_null()),
        "{contents:?}"
    );
    assert!(contents.iter().all(|content| *content == contents[0]));
}

impl Agent {
    /// Another connection of the same session.
    fn again(&self, project: &Project) -> Self {
        Self {
            client: Client::connect(&project.root).unwrap(),
            session: self.session.clone(),
        }
    }
}

#[test]
fn a_submit_needs_its_own_workspace_and_its_session() {
    let (project, _) = slow(&[("a", script(60, 40.0))]);
    let (mut ada, mut bob) = (Agent::join(&project, "ada"), Agent::join(&project, "bob"));
    let mine = ada.fork_with(1.0);
    assert_eq!(bob.submit(&mine).unwrap_err().code, Code::NotFound);

    // The second one doesn't merge twice, and the first one goes on.
    let mut other = ada.again(&project);
    let result = while_ada_submits(&project, &mut ada, &mine, || {
        let refusal = other.submit(&mine).unwrap_err();
        assert!(
            refusal.message.contains("already on its way"),
            "{refusal:?}"
        );
    });
    assert!(applied(&result), "{result:?}");

    // Nobody is there any more to hear of a merge, so there is none.
    let mine = ada.fork();
    ada.change(Revision(1), "game/new.json", json!(1), Some(&mine));
    let result = while_ada_submits(&project, &mut ada, &mine, || {
        assert!(other.ask(Request::Close {}).is_ok());
    });
    assert_eq!(result.unwrap_err().code, Code::NoSession);
    assert_eq!(project.text("game/new.json"), None);
    assert_eq!(ada.submit(&mine).unwrap_err().code, Code::NoSession);
    let direct = edit(Revision(1), &[], vec![set(RULES, json!({}))], "x");
    assert_eq!(ada.ask(direct).unwrap_err().code, Code::NoSession);

    // The workspace waits for her.
    let mut ada = Agent::join(&project, "ada");
    assert!(applied(&ada.submit(&mine)));
    assert_eq!(project.text("game/new.json").unwrap().trim(), "1");
}

/// Two playtests hold both processes, and one of them is what the submit wants to play too.
#[test]
fn a_submit_takes_the_result_of_an_equal_playtest_that_ends_first() {
    let (project, starts) = slow(&[("a", script(60, 40.0))]);
    let (mut ada, mut bob) = (Agent::join(&project, "ada"), Agent::join(&project, "bob"));
    let mine = ada.fork_with(1.0);
    let mut other = ada.again(&project);
    let equal = playtest("Yard", &script(60, 40.0), Some(&mine));
    let result = thread::scope(|scope| {
        // Much longer than the equal one, so that the equal one ends first on any machine.
        scope.spawn(|| bob.play(150, -50.0, None));
        scope.spawn(|| other.ask(equal).unwrap());
        // A process starts only for a playtest that has its lane.
        let began = Instant::now();
        while starts.load(SeqCst) < 2 {
            assert!(
                began.elapsed() < Duration::from_secs(60),
                "the playtests never start"
            );
            thread::sleep(Duration::from_millis(10));
        }
        ada.submit(&mine)
    });
    assert!(applied(&result), "{result:?}");
    assert_eq!(
        ada.played().last().unwrap(),
        &("playtests/a.json".into(), None, true)
    );
}

#[test]
fn a_submit_gives_up_if_the_game_never_stands_still() {
    let project = guarded(&json!({ "damage": 1 }), &[("a", script(15, 85.0))]);
    project.write(RESTLESS, &json!(project.root).to_string());
    let mut ada = Agent::join(&project, "ada");
    let mine = ada.fork_with(1.0);
    let result = ada.submit(&mine);
    let refusal = result.unwrap_err();
    assert!(
        refusal.message.contains("again and again"),
        "{}",
        refusal.message
    );
    // It works once the game stands still.
    std::fs::remove_file(project.root.join(RESTLESS)).unwrap();
    assert!(applied(&ada.submit(&mine)));
}
