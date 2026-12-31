//! How the hub's sessions drive goblins in `kepler serve-game --hub`.
//!
//! The hub runs on a thread of its own, and the server's loop owns the game. So a session's call
//! waits until the loop answers it, between two ticks. A decision or words go in as an input of
//! the server's own at the next tick: the replay has them, and each client sees them in the
//! snapshots. Players can't send them, see `Driver`.

use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use kepler_arena::{Action, Arena, DEADLINE, Input};
use kepler_hub::Stage;
use kepler_protocol::{
    GameId,
    hub::{Code, Refusal},
};
use kepler_replay::Game;
use kepler_server::{Host, Rules};
use serde_json::Value;

/// Calls that wait for the loop at once. A session makes one at a time, so this is many sessions.
const WAITING: usize = 64;

/// Something to do with the game, on the loop's thread.
type Job<S> = Box<dyn FnOnce(&mut S) + Send>;

/// The hub's side: it hands each call to the loop and waits for the answer.
pub struct Desk<S>(SyncSender<Job<S>>);

/// The loop's side. Once it is dropped, each call gets "the run ended".
pub struct Calls<S>(Receiver<Job<S>>);

pub fn desk<S>() -> (Desk<S>, Calls<S>) {
    let (to, from) = sync_channel(WAITING);
    (Desk(to), Calls(from))
}

impl<S> Calls<S> {
    /// Answers the calls that wait.
    pub fn answer(&self, state: &mut S) {
        while let Ok(job) = self.0.try_recv() {
            job(state);
        }
    }
}

fn refusal(code: Code, message: &str) -> Refusal {
    Refusal {
        code,
        message: message.into(),
    }
}

impl<S> Desk<S> {
    fn on_loop<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut S) -> Result<T, Refusal> + Send + 'static,
    ) -> Result<T, Refusal> {
        let ended = || refusal(Code::NotFound, "the run ended");
        let (to, from) = sync_channel(1);
        let job: Job<S> = Box::new(move |state| {
            // The hub may have stopped waiting. Then nobody needs the answer.
            let _ = to.send(job(state));
        });
        self.0.send(job).map_err(|_| ended())?;
        from.recv().map_err(|_| ended())?
    }
}

impl<R: Rules<Input> + 'static> Stage for Desk<Host<Arena, R>> {
    fn drive(&mut self, game: &GameId, character: &str) -> Result<u64, Refusal> {
        let (game, character) = (game.clone(), character.to_owned());
        self.on_loop(move |host| drive(host, &game, &character))
    }

    fn sense(&mut self, game: &GameId, character: &str) -> Result<(u64, Value), Refusal> {
        let (game, character) = (game.clone(), character.to_owned());
        self.on_loop(move |host| sense(host, &game, &character))
    }

    fn act(&mut self, game: &GameId, character: &str, action: &Value) -> Result<u64, Refusal> {
        let (game, character, action) = (game.clone(), character.to_owned(), action.clone());
        self.on_loop(move |host| act(host, &game, &character, &action))
    }
}

/// Whether a session may drive the character. Players drive the hero.
fn drive<R: Rules<Input>>(
    host: &Host<Arena, R>,
    game: &GameId,
    character: &str,
) -> Result<u64, Refusal> {
    let is_player = host
        .game()
        .actors()
        .find(|actor| actor.name == Some(character))
        .map(|actor| actor.is_player);
    match is_player {
        Some(false) if game.0 == Arena::NAME => Ok(DEADLINE),
        Some(true) if game.0 == Arena::NAME => {
            Err(refusal(Code::NotAllowed, "nobody can decide for that one"))
        }
        _ => Err(refusal(Code::NotFound, "no such game or character")),
    }
}

fn sense<R: Rules<Input>>(
    host: &Host<Arena, R>,
    game: &GameId,
    character: &str,
) -> Result<(u64, Value), Refusal> {
    drive(host, game, character)?;
    let sight = host.game().sight(character);
    let sight = sight.ok_or_else(|| refusal(Code::NotFound, "it stands nowhere"))?;
    let value = serde_json::to_value(&sight).map_err(|_| refusal(Code::Internal, "no JSON"))?;
    Ok((sight.tick, value))
}

/// Gives the game the decision or the words at the next tick. Returns that tick.
fn act<R: Rules<Input>>(
    host: &mut Host<Arena, R>,
    game: &GameId,
    character: &str,
    action: &Value,
) -> Result<u64, Refusal> {
    drive(host, game, character)?;
    let action: Action = serde_json::from_value(action.clone()).map_err(|_| {
        let says =
            r#"an action is {"walk": [x, z]}, {"chase": <name>}, "stand" or {"say": <words>}"#;
        refusal(Code::BadRequest, says)
    })?;
    let tick = host.next();
    host.input(action.input(character))
        .map_err(|refused| crate::live::refusal_of(&refused))?;
    Ok(tick)
}

#[cfg(test)]
mod tests {
    use std::thread;

    use kepler_server::{Anyone, Config};
    use serde_json::json;

    use super::*;
    use crate::games::Start;

    fn host() -> Host<Arena, Anyone> {
        let documents = crate::games::Documents::built_in().unwrap();
        let (start, header) = (documents.start(7).unwrap(), documents.header(7).unwrap());
        Host::new(start, header, Config::DEFAULT).unwrap()
    }

    #[test]
    fn a_session_drives_a_goblin_but_not_the_hero() {
        let mut host = host();
        let arena = GameId("arena".into());
        assert_eq!(drive(&host, &arena, "goblin-1"), Ok(DEADLINE));
        let code = |refused: Result<u64, Refusal>| refused.unwrap_err().code;
        assert_eq!(code(drive(&host, &arena, "player-1")), Code::NotAllowed);
        assert_eq!(code(drive(&host, &arena, "nobody")), Code::NotFound);
        let other = GameId("ugas".into());
        assert_eq!(code(drive(&host, &other, "goblin-1")), Code::NotFound);

        let (tick, sight) = sense(&host, &arena, "goblin-1").unwrap();
        assert_eq!((tick, &sight["me"]["name"]), (0, &json!("goblin-1")));

        let stand = json!("stand");
        assert_eq!(act(&mut host, &arena, "goblin-1", &stand), Ok(0));
        let hi = json!({ "say": "hi" });
        assert_eq!(act(&mut host, &arena, "goblin-1", &hi), Ok(0));
        for (action, want) in [
            (json!({ "fly": true }), Code::BadRequest),
            (json!({ "walk": [3.0, 0.0] }), Code::BadRequest),
            (json!({ "say": "a\nb" }), Code::BadRequest),
        ] {
            let refused = act(&mut host, &arena, "goblin-1", &action).unwrap_err();
            assert_eq!(refused.code, want, "{action}");
        }
        assert_eq!(
            code(act(&mut host, &arena, "player-1", &hi)),
            Code::NotAllowed
        );
        assert!(host.tick(0).unwrap().is_empty());
        let (replay, arena) = host.finish().unwrap();
        let inputs: Vec<(u64, &Input)> = replay.inputs.iter().map(|t| (t.tick, &t.input)).collect();
        let decide = Input::Decide {
            character: "goblin-1".into(),
            decision: kepler_arena::Decision::Stand,
        };
        let say = Input::Say {
            character: "goblin-1".into(),
            words: "hi".into(),
        };
        assert_eq!(inputs, [(0, &decide), (0, &say)]);
        let goblin = arena.actors().find(|a| a.name == Some("goblin-1")).unwrap();
        assert_eq!(goblin.says.as_deref(), Some("hi"));
    }

    #[test]
    fn a_call_waits_for_the_loop_and_ends_with_it() {
        let mut host = host();
        let (mut desk, calls) = desk();
        let acting = thread::spawn(move || {
            let acted = desk.act(&GameId("arena".into()), "goblin-1", &json!("stand"));
            (desk, acted)
        });
        // The loop answers between its ticks, as often as it looks.
        while !acting.is_finished() {
            calls.answer(&mut host);
            thread::yield_now();
        }
        let (mut desk, acted) = acting.join().unwrap();
        assert_eq!(acted, Ok(0));
        assert!(host.tick(0).unwrap().is_empty());

        drop(calls);
        let refused = desk.drive(&GameId("arena".into()), "goblin-1").unwrap_err();
        assert_eq!(refused, refusal(Code::NotFound, "the run ended"));
        let (replay, _) = host.finish().unwrap();
        assert_eq!(replay.inputs.len(), 1, "the decision is in the replay");
    }
}
