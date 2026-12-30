//! A session with the role `player` drives a goblin of arena through the hub, as a Claude session
//! would. Here a script decides, so no model runs. The replay of the game's journal then gives the
//! same hashes without any session.

use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering::SeqCst},
    },
};

use kepler_arena::{Action, Arena, DEADLINE, DOCUMENTS, Input, NotTaken, Setup};
use kepler_hub::{Config, Folder, Host, Hub, Member, Stage};
use kepler_protocol::{
    AgentId, GameId, SessionId, Text, VERSION,
    hub::{Call, Code, FromHub, Refusal, Reply, Request, Role},
};
use kepler_replay::{Game, Recorder, Replay, play};
use serde_json::{Value, json};

const SEED: u64 = 7;

/// Arena as a hub's stage: one game, whose goblins sessions can drive. Each decision goes through
/// the recorder, so the journal has it at its tick.
struct ArenaStage {
    game: GameId,
    recorder: Recorder<Arena>,
}

fn refusal(code: Code, message: &str) -> Refusal {
    Refusal {
        code,
        message: message.into(),
    }
}

/// What a session reads when the arena doesn't take its action. No catch-all: a new kind of
/// refusal must get its own words here.
fn not_taken(refused: &NotTaken) -> Refusal {
    match refused {
        NotTaken::Undriven(_) => refusal(Code::NotAllowed, "nobody can decide for that one"),
        NotTaken::Unseen { .. } => refusal(Code::BadRequest, "it doesn't see that one"),
        NotTaken::Down(_) => refusal(Code::BadRequest, "that one is down"),
        NotTaken::Walk(_) => refusal(Code::BadRequest, "walk takes two numbers from -1 to 1"),
        NotTaken::Action(_) => refusal(Code::BadRequest, "no ability has that input"),
        NotTaken::Words(_) => refusal(Code::BadRequest, "words are too long"),
    }
}

impl ArenaStage {
    fn new(setup: &Arc<Setup>) -> Self {
        Self {
            game: GameId("arena".into()),
            recorder: Recorder::new(Arena::new(setup, SEED), setup.header(SEED), 60),
        }
    }

    fn arena(&self, game: &GameId, character: &str) -> Result<&Arena, Refusal> {
        let arena = self.recorder.game();
        if *game != self.game || arena.entity(character).is_none() {
            return Err(refusal(Code::NotFound, "no such game or character"));
        }
        Ok(arena)
    }
}

impl Stage for ArenaStage {
    fn drive(&mut self, game: &GameId, character: &str) -> Result<u64, Refusal> {
        self.arena(game, character)?;
        Ok(DEADLINE)
    }

    fn sense(&mut self, game: &GameId, character: &str) -> Result<(u64, Value), Refusal> {
        let sight = self.arena(game, character)?.sight(character);
        let sight = sight.ok_or_else(|| refusal(Code::NotFound, "it stands nowhere"))?;
        let value = serde_json::to_value(&sight).map_err(|_| refusal(Code::Internal, "no JSON"))?;
        Ok((sight.tick, value))
    }

    fn act(&mut self, game: &GameId, character: &str, action: &Value) -> Result<u64, Refusal> {
        self.arena(game, character)?;
        let action: Action = serde_json::from_value(action.clone()).map_err(|_| {
            let says =
                r#"an action is {"walk": [x, z]}, {"chase": <name>}, "stand" or {"say": <words>}"#;
            refusal(Code::BadRequest, says)
        })?;
        let tick = self.recorder.tick();
        let input = action.input(character);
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
            goal: Text::new("play goblin-1 in arena").unwrap(),
        };
        match session.call(hub, request) {
            Ok(Reply::Opened { session: opened }) => session.0 = Some(opened.id),
            other => panic!("{other:?}"),
        }
        session
    }
}

/// What the script decides from what it senses: the first one it sees, or else towards the middle
/// of the arena. A model gets the same sight and sends the same kind of action.
fn decide(sight: &Value) -> Value {
    if let Some(name) = sight["sees"][0]["name"].as_str() {
        return json!({ "chase": name });
    }
    let [x, z] = [0, 2].map(|i| sight["me"]["position"][i].as_f64().unwrap());
    let length = (x * x + z * z).sqrt().max(1e-6);
    json!({ "walk": [-x / length, -z / length] })
}

/// When the script senses and acts. Between 400 and 700 it is silent, as a model that takes long.
fn thinks_at(tick: u64) -> bool {
    tick.is_multiple_of(20) && !(400..700).contains(&tick)
}

const TICKS: u64 = 900;
/// When the script says something instead of deciding.
const SAYS_AT: u64 = 300;
const WORDS: &str = "I see you, hero!";

#[test]
fn a_scripted_player_drives_a_goblin_and_the_replay_needs_no_session() {
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    let stage = Arc::new(Mutex::new(ArenaStage::new(&setup)));
    let (mut hub, _folder) = hub();
    hub.play_on(Box::new(Arc::clone(&stage)));

    let mut ada = Session::open(&mut hub, "ada", Role::Author);
    let drive = Request::Drive {
        game: GameId("arena".into()),
        character: "goblin-1".into(),
    };
    let refused = ada.call(&mut hub, drive.clone()).unwrap_err();
    assert_eq!(refused.code, Code::NotAllowed);

    let mut claude = Session::open(&mut hub, "claude", Role::Player);
    let wrong = Request::Drive {
        game: GameId("arena".into()),
        character: "nobody".into(),
    };
    assert_eq!(
        claude.call(&mut hub, wrong).unwrap_err().code,
        Code::NotFound
    );
    let driving = claude.call(&mut hub, drive).unwrap();
    assert_eq!(driving, Reply::Driving { deadline: DEADLINE });

    let mut decided = vec![];
    let mut chased = false;
    let mut fell_back = false;
    for tick in 0..TICKS {
        if thinks_at(tick) {
            let Reply::Sensed { tick: at, sight } =
                claude.call(&mut hub, Request::Sense {}).unwrap()
            else {
                panic!("no sight");
            };
            assert_eq!(at, tick);
            let action = if tick == SAYS_AT {
                json!({ "say": WORDS })
            } else {
                decide(&sight)
            };
            chased |= action.get("chase").is_some();
            match claude.call(&mut hub, Request::Act { action }) {
                Ok(Reply::Acted { tick: at }) => decided.push(at),
                // A chase after one that went down. The script tries again later.
                Err(refused) => assert_eq!(
                    refused,
                    refusal(Code::BadRequest, "that one is down"),
                    "{refused:?}"
                ),
                Ok(other) => panic!("{other:?}"),
            }
        }
        if tick == SAYS_AT + 1 {
            let stage = stage.lock().unwrap();
            let mut actors = stage.recorder.game().actors();
            let goblin = actors.find(|a| a.name == Some("goblin-1")).unwrap();
            assert_eq!(goblin.says.as_deref(), Some(WORDS));
        }
        if tick == 400 + DEADLINE {
            let stage = stage.lock().unwrap();
            let sight = stage.recorder.game().sight("goblin-1").unwrap();
            // Nobody answered in time, so the goblin does what it does by itself.
            fell_back = sight.decision.is_none() && sight.until.is_none();
        }
        stage.lock().unwrap().recorder.advance(1).unwrap();
    }
    assert!(chased, "the goblin never saw the hero");
    assert!(fell_back);
    let far = Request::Act {
        action: json!({ "walk": [2.0, 0.0] }),
    };
    assert_eq!(
        claude.call(&mut hub, far).unwrap_err(),
        refusal(Code::BadRequest, "walk takes two numbers from -1 to 1")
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
    let journal: Vec<u64> = replay
        .inputs
        .iter()
        .filter(|timed| matches!(timed.input, Input::Decide { .. } | Input::Say { .. }))
        .map(|timed| timed.tick)
        .collect();
    assert_eq!(journal, decided);

    // The file of the replay, played without the hub, the stage or the script.
    let replay = Replay::<Input>::from_bytes(&replay.to_bytes().unwrap()).unwrap();
    replay.fits(&setup.header(SEED)).unwrap();
    let fresh = || Arena::new(&setup, SEED);
    let again = play(&replay, fresh(), fresh).unwrap();
    assert_eq!(again.world().hash(), live.world().hash());
    assert_eq!(replay.hashes.len() as u64, TICKS + 1);
    let health = |arena: &Arena| arena.value("player-1", "Health").unwrap();
    // The goblin that the script drove clawed the hero.
    assert!(health(&live) < health(&fresh()));

    // Without the session the goblin does other things.
    let mut alone = fresh();
    for _ in 0..TICKS {
        alone.tick().unwrap();
    }
    assert_ne!(alone.world().hash(), live.world().hash());
}

/// Each refusal has its own words, so a chase on one that fell doesn't read as a bad walk.
#[test]
fn every_refusal_says_what_it_is() {
    let name = || "goblin-1".to_owned();
    let all = [
        NotTaken::Undriven(name()),
        NotTaken::Unseen {
            character: name(),
            target: "player-1".into(),
        },
        NotTaken::Down("player-1".into()),
        NotTaken::Walk([2.0, 0.0]),
        NotTaken::Action("jump".into()),
        NotTaken::Words(name()),
    ];
    let mut messages: Vec<String> = all.iter().map(|n| not_taken(n).message).collect();
    assert_eq!(
        not_taken(&NotTaken::Down("player-1".into())),
        refusal(Code::BadRequest, "that one is down")
    );
    messages.sort();
    messages.dedup();
    assert_eq!(messages.len(), all.len(), "{messages:?}");
}
