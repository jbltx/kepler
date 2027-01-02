//! A session with the role `player` drives a thing of the neutral project through the hub, as a
//! Claude session would. Here a script decides, so no model runs. Each push counts on the thing, so
//! the decisions show in the state. The replay of the game's journal then gives the same hashes
//! without any session.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering::SeqCst},
    },
};

use kepler_hub::{Config, Folder, Host, Hub, Member, Stage};
use kepler_project::Project;
use kepler_protocol::{
    AgentId, GameId, SessionId, Text, VERSION,
    hub::{Call, Code, FromHub, Refusal, Reply, Request, Role},
};
use kepler_replay::{Game, Recorder, Replay, play};
use kepler_runtime::{Actions, Error, Runtime};
use serde_json::{Value, json};

const SEED: u64 = 7;
/// Ticks that a session has to decide.
const DEADLINE: u64 = 30;
/// The player whose actions the session sends.
const PLAYER: u32 = 0;

fn project() -> Project {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/projects/pushed");
    kepler_project::load(&folder).unwrap()
}

fn start(project: &Project) -> Runtime {
    Runtime::new(project, BTreeMap::new(), SEED).unwrap()
}

/// The project as a hub's stage: one game, whose things sessions can drive. Each decision goes
/// through the recorder, so the journal has it at its tick.
struct FieldStage {
    game: GameId,
    recorder: Recorder<Runtime>,
}

fn refusal(code: Code, message: &str) -> Refusal {
    Refusal {
        code,
        message: message.into(),
    }
}

/// What a session reads when the runtime doesn't take its actions.
fn not_taken(refused: &Error) -> Refusal {
    match refused {
        Error::NoAction(_) => refusal(Code::BadRequest, "the project has no such action"),
        Error::NotFinite(_) => refusal(Code::BadRequest, "an action takes a finite number"),
        Error::NoPlayer(_) => refusal(Code::NotAllowed, "nobody plays that one"),
        other => refusal(Code::Internal, &other.to_string()),
    }
}

impl FieldStage {
    fn new(project: &Project) -> Self {
        let runtime = start(project);
        let header = runtime.header();
        Self {
            game: GameId("field".into()),
            recorder: Recorder::new(runtime, header, 60),
        }
    }

    fn check(&self, game: &GameId, character: &str) -> Result<(), Refusal> {
        if *game != self.game || self.recorder.game().entity(character).is_none() {
            return Err(refusal(Code::NotFound, "no such game or character"));
        }
        Ok(())
    }
}

impl Stage for FieldStage {
    fn drive(&mut self, game: &GameId, character: &str) -> Result<u64, Refusal> {
        self.check(game, character)?;
        Ok(DEADLINE)
    }

    fn sense(&mut self, game: &GameId, character: &str) -> Result<(u64, Value), Refusal> {
        self.check(game, character)?;
        let runtime = self.recorder.game();
        let entity = runtime.entity(character).expect("checked");
        let view = kepler_ugas::view(runtime.world(), entity);
        let view = view.ok_or_else(|| refusal(Code::NotFound, "it has no attributes"))?;
        let attributes: serde_json::Map<String, Value> = view
            .attributes()
            .map(|name| {
                let value = view.current(kepler_ugas::AttributeId::of(name));
                (name.to_owned(), json!(value))
            })
            .collect();
        let tick = self.recorder.tick();
        Ok((tick, json!({ "tick": tick, "attributes": attributes })))
    }

    fn act(&mut self, game: &GameId, character: &str, action: &Value) -> Result<u64, Refusal> {
        self.check(game, character)?;
        let values: BTreeMap<String, f64> =
            serde_json::from_value(action["set"].clone()).map_err(|_| {
                refusal(
                    Code::BadRequest,
                    r#"an action is {"set": {<name>: <number>}}"#,
                )
            })?;
        let tick = self.recorder.tick();
        let input = Actions {
            player: PLAYER,
            values,
        };
        self.recorder
            .input(input)
            .map_err(|refused| not_taken(&refused))?;
        Ok(tick)
    }
}

/// Ids that never repeat, and a clock that stands.
struct TestHost(u64);

impl Host for TestHost {
    fn now(&mut self) -> u64 {
        1_000
    }

    fn id(&mut self) -> String {
        self.0 += 1;
        format!("id-{}", self.0)
    }
}

struct Temp {
    root: PathBuf,
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn hub() -> (Hub, Temp) {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let name = format!(
        "characters-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, SeqCst)
    );
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let member = |name: &str, role| Member {
        agent: AgentId(name.into()),
        roles: vec![role],
        writes: vec![],
    };
    let config = Config {
        members: vec![member("claude", Role::Player), member("ada", Role::Author)],
        lease: 600,
    };
    let disk = Box::new(Folder::open(&root).unwrap());
    let hub = Hub::open(disk, Box::new(TestHost(0)), config).unwrap();
    (hub, Temp { root })
}

/// A session, as a client on the other end of the hub's socket.
struct Session(Option<SessionId>);

impl Session {
    fn call(&mut self, hub: &mut Hub, request: Request) -> Result<Reply, Refusal> {
        let call = Call {
            id: 1,
            session: self.0.clone(),
            request,
        };
        // As it goes over the network.
        let call = serde_json::from_value(serde_json::to_value(&call).unwrap()).unwrap();
        let reply = serde_json::to_value(hub.call(call)).unwrap();
        match serde_json::from_value(reply).unwrap() {
            FromHub::Reply { result, .. } => result,
            other => panic!("{other:?}"),
        }
    }

    fn open(hub: &mut Hub, agent: &str, role: Role) -> Self {
        let mut session = Self(None);
        let request = Request::Open {
            version: VERSION,
            agent: AgentId(agent.into()),
            role,
            goal: Text::new("play thing-1 in the field").unwrap(),
        };
        match session.call(hub, request) {
            Ok(Reply::Opened { session: opened }) => session.0 = Some(opened.id),
            other => panic!("{other:?}"),
        }
        session
    }
}

/// What the script decides from what it senses: it pushes while the Speed is what it was, and
/// lets go every other time. A model gets the same sight and sends the same kind of action.
fn decide(sight: &Value, tick: u64) -> Value {
    assert_eq!(sight["attributes"]["Speed"], 1.0, "{sight}");
    let push = if tick.is_multiple_of(40) { 1 } else { 0 };
    json!({ "set": { "Push": push } })
}

/// When the script senses and acts. Between 400 and 700 it is silent, as a model that takes long.
fn thinks_at(tick: u64) -> bool {
    tick.is_multiple_of(20) && !(400..700).contains(&tick)
}

const TICKS: u64 = 900;

#[test]
fn a_scripted_player_drives_a_thing_and_the_replay_needs_no_session() {
    let project = project();
    let stage = Arc::new(Mutex::new(FieldStage::new(&project)));
    let (mut hub, _folder) = hub();
    hub.play_on(Box::new(Arc::clone(&stage)));

    let mut ada = Session::open(&mut hub, "ada", Role::Author);
    let drive = Request::Drive {
        game: GameId("field".into()),
        character: "thing-1".into(),
    };
    let refused = ada.call(&mut hub, drive.clone()).unwrap_err();
    assert_eq!(refused.code, Code::NotAllowed);

    let mut claude = Session::open(&mut hub, "claude", Role::Player);
    let wrong = Request::Drive {
        game: GameId("field".into()),
        character: "nobody".into(),
    };
    assert_eq!(
        claude.call(&mut hub, wrong).unwrap_err().code,
        Code::NotFound
    );
    let driving = claude.call(&mut hub, drive).unwrap();
    assert_eq!(driving, Reply::Driving { deadline: DEADLINE });

    let mut decided = vec![];
    for tick in 0..TICKS {
        if thinks_at(tick) {
            let Reply::Sensed { tick: at, sight } =
                claude.call(&mut hub, Request::Sense {}).unwrap()
            else {
                panic!("no sight");
            };
            assert_eq!(at, tick);
            let action = decide(&sight, tick);
            match claude.call(&mut hub, Request::Act { action }) {
                Ok(Reply::Acted { tick: at }) => decided.push(at),
                other => panic!("{other:?}"),
            }
        }
        stage.lock().unwrap().recorder.advance(1).unwrap();
    }
    let unknown = Request::Act {
        action: json!({ "set": { "Pull": 1 } }),
    };
    assert_eq!(
        claude.call(&mut hub, unknown).unwrap_err(),
        refusal(Code::BadRequest, "the project has no such action")
    );
    let bad = Request::Act {
        action: json!({ "fly": true }),
    };
    assert_eq!(
        claude.call(&mut hub, bad).unwrap_err().code,
        Code::BadRequest
    );
    drop(hub);

    let stage = Arc::into_inner(stage).unwrap().into_inner().unwrap();
    let (replay, live) = stage.recorder.finish().unwrap();
    let journal: Vec<u64> = replay.inputs.iter().map(|timed| timed.tick).collect();
    assert_eq!(journal, decided);

    // The file of the replay, played without the hub, the stage or the script.
    let replay = Replay::<Actions>::from_bytes(&replay.to_bytes().unwrap()).unwrap();
    replay.fits(&live.header()).unwrap();
    let fresh = || start(&project);
    let again = play(&replay, fresh(), fresh).unwrap();
    assert_eq!(again.world().hash(), live.world().hash());
    assert_eq!(replay.hashes.len() as u64, TICKS + 1);

    // The decisions took effect: each push counts, and a run without them ends elsewhere.
    let pushes = decided.iter().filter(|at| at.is_multiple_of(40)).count();
    assert_eq!(pushes, 15);
    assert_eq!(count(&live, "Pushes"), pushes as f64);
    let mut idle = fresh();
    for _ in 0..TICKS {
        idle.tick().unwrap();
    }
    assert_eq!(count(&idle, "Pushes"), 0.0);
    assert_ne!(idle.world().hash(), live.world().hash());
}

/// The current value of an attribute of thing-1.
fn count(runtime: &Runtime, attribute: &str) -> f64 {
    let entity = runtime.entity("thing-1").unwrap();
    let view = kepler_ugas::view(runtime.world(), entity).unwrap();
    view.current(kepler_ugas::AttributeId::of(attribute))
        .unwrap()
}

/// Each refusal has its own words, so an action that the project lacks doesn't read as a bad number.
#[test]
fn every_refusal_says_what_it_is() {
    let all = [
        Error::NoAction("Pull".into()),
        Error::NotFinite("Push".into()),
        Error::NoPlayer(99),
    ];
    let mut messages: Vec<String> = all.iter().map(|e| not_taken(e).message).collect();
    messages.sort();
    messages.dedup();
    assert_eq!(messages.len(), all.len(), "{messages:?}");
}
