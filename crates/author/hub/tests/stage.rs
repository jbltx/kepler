//! Sessions with the role `player` drive characters in the games of a stage.

mod support;

use std::sync::{Arc, Mutex};

use kepler_hub::Stage;
use kepler_protocol::{
    GameId,
    hub::{Code, Refusal, Reply, Request},
};
use serde_json::{Value, json};
use support::{Agent, Project};

/// One game with a goblin that can be driven and a hero that can't. It writes down each action.
#[derive(Default)]
struct Toy {
    tick: u64,
    journal: Vec<(u64, String, Value)>,
}

fn refusal(code: Code, message: &str) -> Refusal {
    Refusal {
        code,
        message: message.into(),
    }
}

impl Toy {
    fn find(game: &GameId, character: &str) -> Result<(), Refusal> {
        if game.0 != "g" || !["goblin", "hero"].contains(&character) {
            return Err(refusal(Code::NotFound, "no such game or character"));
        }
        Ok(())
    }
}

impl Stage for Toy {
    fn drive(&mut self, game: &GameId, character: &str) -> Result<u64, Refusal> {
        Self::find(game, character)?;
        if character == "hero" {
            return Err(refusal(Code::NotAllowed, "the hero has its keys"));
        }
        Ok(120)
    }

    fn sense(&mut self, game: &GameId, character: &str) -> Result<(u64, Value), Refusal> {
        Self::find(game, character)?;
        Ok((self.tick, json!({ "me": character })))
    }

    fn act(&mut self, game: &GameId, character: &str, action: &Value) -> Result<u64, Refusal> {
        Self::find(game, character)?;
        if action != "stand" && action.get("walk").is_none() {
            return Err(refusal(Code::BadRequest, "no such action"));
        }
        self.journal
            .push((self.tick, character.into(), action.clone()));
        Ok(self.tick)
    }
}

fn drive(character: &str) -> Request {
    Request::Drive {
        game: GameId("g".into()),
        character: character.into(),
    }
}

fn act(action: Value) -> Request {
    Request::Act { action }
}

#[test]
fn a_player_drives_one_character_and_the_journal_has_each_decision() {
    let project = Project::new(&[]);
    let mut hub = project.open();
    let toy = Arc::new(Mutex::new(Toy::default()));
    hub.play_on(Box::new(Arc::clone(&toy)));
    let mut pat = Agent::join(&mut hub, "pat");

    assert_eq!(pat.code(&mut hub, Request::Sense {}), Code::BadRequest);
    assert_eq!(pat.code(&mut hub, drive("nobody")), Code::NotFound);
    assert_eq!(pat.code(&mut hub, drive("hero")), Code::NotAllowed);
    let driving = pat.call(&mut hub, drive("goblin")).unwrap();
    assert_eq!(driving, Reply::Driving { deadline: 120 });

    toy.lock().unwrap().tick = 30;
    let sensed = pat.call(&mut hub, Request::Sense {}).unwrap();
    let sight = json!({ "me": "goblin" });
    assert_eq!(sensed, Reply::Sensed { tick: 30, sight });
    let acted = pat.call(&mut hub, act(json!({ "walk": [1, 0] }))).unwrap();
    assert_eq!(acted, Reply::Acted { tick: 30 });
    toy.lock().unwrap().tick = 45;
    assert_eq!(
        pat.call(&mut hub, act(json!("stand"))).unwrap(),
        Reply::Acted { tick: 45 }
    );
    assert_eq!(pat.code(&mut hub, act(json!("fly"))), Code::BadRequest);
    let long = json!({ "walk": "x".repeat(9 << 10) });
    assert_eq!(pat.code(&mut hub, act(long)), Code::BadRequest);

    let journal = toy.lock().unwrap().journal.clone();
    let goblin = String::from("goblin");
    assert_eq!(
        journal,
        [
            (30, goblin.clone(), json!({ "walk": [1, 0] })),
            (45, goblin, json!("stand")),
        ]
    );
}

#[test]
fn a_character_has_one_driver_until_that_session_closes() {
    let project = Project::new(&[]);
    let mut hub = project.open();
    hub.play_on(Box::new(Toy::default()));
    let mut pat = Agent::join(&mut hub, "pat");
    let mut other = Agent::join(&mut hub, "pat");
    pat.call(&mut hub, drive("goblin")).unwrap();
    // Taking it again changes nothing.
    pat.call(&mut hub, drive("goblin")).unwrap();
    assert_eq!(other.code(&mut hub, drive("goblin")), Code::Claimed);
    assert_eq!(other.code(&mut hub, act(json!("stand"))), Code::BadRequest);
    pat.call(&mut hub, Request::Close {}).unwrap();
    other.call(&mut hub, drive("goblin")).unwrap();
    other.call(&mut hub, act(json!("stand"))).unwrap();
}

#[test]
fn only_players_drive_and_only_where_a_game_runs() {
    let project = Project::new(&[]);
    let mut hub = project.open();
    let mut pat = Agent::join(&mut hub, "pat");
    assert_eq!(pat.code(&mut hub, drive("goblin")), Code::Unsupported);
    hub.play_on(Box::new(Toy::default()));
    for name in ["ada", "rev", "cora"] {
        let mut agent = Agent::join(&mut hub, name);
        for request in [drive("goblin"), Request::Sense {}, act(json!("stand"))] {
            assert_eq!(agent.code(&mut hub, request), Code::NotAllowed, "{name}");
        }
    }
    pat.call(&mut hub, drive("goblin")).unwrap();
}
