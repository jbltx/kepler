//! A run that a host owns, such as `kepler play <project> --hub`. The player shows it and sends the
//! inputs of the person, but runs no tick of its own: it runs those of the host, with their inputs,
//! and checks each hash. See [`kepler_replay::live`]. It asks for a seat with [`TAKE`] and `person`,
//! as with `kepler serve-game`, and the host answers with a role of the project or with [`WATCH`]. Only the page has a way to a host yet, see
//! `web.rs`.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]

use crate::join::{WATCH, seat_of};
use kepler_replay::live::{Start, Step};
use serde::de::DeserializeOwned;
use std::collections::VecDeque;

/// The way to the host, such as a WebSocket.
pub trait Link<I> {
    /// To the host. It puts them into its journal at its tick, and they come back in a step.
    fn send(&mut self, inputs: Vec<I>);

    /// What came since the last call, in order.
    fn heard(&mut self) -> Vec<Heard>;

    /// The host ended the run, or went away. Tells the page where the run stopped.
    fn ended(&mut self, tick: u64, hash: u64, why: &str);
}

#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    Text(String),
    Bytes(Vec<u8>),
    /// The connection closed, for this reason.
    Closed(String),
}

/// Steps that wait, so that a late one doesn't stop the picture. More than this and the player
/// catches up: two ticks are 33 ms.
const BUFFER: usize = 2;

pub struct Live<I> {
    pub link: Box<dyn Link<I>>,
    /// The start, until the state comes with the next message.
    start: Option<Start>,
    /// Whether the state came.
    pub is_joined: bool,
    pub steps: VecDeque<Step<I>>,
    /// The person's player and role, once the host gave them.
    pub seat: Option<(u32, String)>,
    /// Why the run ended, once it did.
    pub over: Option<String>,
    /// Whether the page heard where it ended.
    pub told: bool,
}

/// What the player does with a message.
pub enum Then {
    /// Load this state, which must have this hash.
    Load(Vec<u8>, Start),
    Nothing,
}

impl<I: DeserializeOwned> Live<I> {
    pub fn new(link: Box<dyn Link<I>>) -> Self {
        Self {
            link,
            start: None,
            is_joined: false,
            steps: VecDeque::new(),
            seat: None,
            over: None,
            told: false,
        }
    }

    /// Takes in a message from the host.
    ///
    /// # Errors
    /// If it isn't what the host sends.
    pub fn hear(&mut self, heard: Heard) -> Result<Then, String> {
        let wrong = |e: serde_json::Error| format!("the host sent something else: {e}");
        match heard {
            // Before the state or after it.
            Heard::Text(text) if text.as_bytes() == WATCH => self.seat = None,
            Heard::Text(text) if seat_of(text.as_bytes()).is_some() => {
                self.seat = seat_of(text.as_bytes());
            }
            Heard::Text(text) if !self.is_joined => {
                self.start = Some(serde_json::from_str(&text).map_err(wrong)?);
            }
            Heard::Text(text) => self
                .steps
                .push_back(serde_json::from_str(&text).map_err(wrong)?),
            Heard::Bytes(bytes) => {
                let start = self
                    .start
                    .take()
                    .ok_or("the state came without its start")?;
                self.is_joined = true;
                return Ok(Then::Load(bytes, start));
            }
            Heard::Closed(why) => {
                self.over.get_or_insert(why);
            }
        }
        Ok(Then::Nothing)
    }

    /// Whether to tell the page now that the run ended: once, after the last step ran.
    pub fn is_over(&mut self) -> bool {
        let is_over = self.over.is_some() && self.steps.is_empty() && !self.told;
        self.told |= is_over;
        is_over
    }

    /// How many steps to run in a frame where the clock has `due` ticks.
    pub fn ticks(&self, due: u32) -> usize {
        let ready = self.steps.len();
        let due = usize::try_from(due).unwrap_or(usize::MAX);
        due.max(ready.saturating_sub(BUFFER)).min(ready)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::Player;
    use crate::scene::{Pile, Scene, Throw};
    use kepler_math::Vec3;
    use kepler_replay::Game;
    use std::{cell::RefCell, rc::Rc, time::Duration};

    /// A host on the other end, played by the test.
    #[derive(Clone, Default)]
    struct Pipe {
        heard: Rc<RefCell<Vec<Heard>>>,
        sent: Rc<RefCell<Vec<Throw>>>,
        ended: Rc<RefCell<Option<(u64, u64, String)>>>,
    }

    impl Link<Throw> for Pipe {
        fn send(&mut self, inputs: Vec<Throw>) {
            self.sent.borrow_mut().extend(inputs);
        }

        fn heard(&mut self) -> Vec<Heard> {
            self.heard.take()
        }

        fn ended(&mut self, tick: u64, hash: u64, why: &str) {
            *self.ended.borrow_mut() = Some((tick, hash, why.into()));
        }
    }

    const BODIES: u16 = 20;

    fn ball() -> Throw {
        Throw {
            from: Vec3::new(0.0, 3.0, 20.0),
            velocity: Vec3::Z * -25.0,
        }
    }

    /// The host: it runs to `from`, tells the start, then runs on and sends each step.
    struct Host {
        scene: Scene,
        pipe: Pipe,
    }

    impl Host {
        fn new(from: u64, pipe: &Pipe) -> Self {
            let mut scene = Scene::new(BODIES);
            for _ in 0..from {
                scene.tick().unwrap();
            }
            let start = Start {
                start: from,
                hash: scene.world().hash().unwrap(),
            };
            let text = serde_json::to_string(&start).unwrap();
            let bytes = scene.world().save().unwrap();
            pipe.heard
                .borrow_mut()
                .extend([Heard::Text(text), Heard::Bytes(bytes)]);
            Self {
                scene,
                pipe: pipe.clone(),
            }
        }

        fn tick(&mut self) {
            let inputs = self.pipe.sent.take();
            for input in &inputs {
                self.scene.input(input).unwrap();
            }
            let tick = self.scene.world().tick();
            self.scene.tick().unwrap();
            let hash = self.scene.world().hash().unwrap();
            let step = Step { tick, inputs, hash };
            let text = serde_json::to_string(&step).unwrap();
            self.pipe.heard.borrow_mut().push(Heard::Text(text));
        }
    }

    const FRAME: Duration = Duration::from_nanos(1_000_000_000 / 60 + 1);

    #[test]
    fn the_player_shows_the_run_of_the_host() {
        let pipe = Pipe::default();
        let mut player = Player::live(Pile { bodies: BODIES }, Box::new(pipe.clone()));
        player.advance(FRAME).unwrap();
        assert!(!player.is_joined());
        let mut host = Host::new(30, &pipe);
        player.advance(FRAME).unwrap();
        assert_eq!(player.ticks(), 30);
        assert_eq!(player.hash().unwrap(), host.scene.world().hash().unwrap());

        // The host's answer to the page that asked for a seat.
        assert_eq!(player.seat(), None);
        let answer = Heard::Text("seat 1 helper".into());
        pipe.heard.borrow_mut().push(answer);
        player.advance(Duration::ZERO).unwrap();
        assert_eq!(player.seat(), Some((1, "helper".into())));
        pipe.heard.borrow_mut().push(Heard::Text("watch".into()));
        player.advance(Duration::ZERO).unwrap();
        assert_eq!(player.seat(), None);

        // The person throws a ball. It reaches the run through the host only.
        player.input(vec![ball()]);
        assert_eq!(pipe.sent.borrow().len(), 1);
        for _ in 0..60 {
            host.tick();
            player.advance(FRAME).unwrap();
        }
        assert_eq!(player.ticks(), 90);
        assert_eq!(player.hash().unwrap(), host.scene.world().hash().unwrap());

        // A late batch of steps: the player catches up, but not all at once.
        for _ in 0..30 {
            host.tick();
        }
        player.advance(FRAME).unwrap();
        assert_eq!(player.ticks(), 90 + 30 - 2);
        player.advance(FRAME * 3).unwrap();
        assert_eq!(player.ticks(), 120);
        // Nothing came, so nothing runs: the host owns the time.
        player.advance(FRAME * 3).unwrap();
        assert_eq!(player.ticks(), 120);
        // Nor does a pause, a step or a restart change the run.
        player.pause_or_go_on();
        assert!(!player.is_paused());
        player.step().unwrap();
        player.restart();
        assert_eq!(player.ticks(), 120);
        assert!(player.replay().is_err());

        // The last steps come with the end. The page hears of it after it ran them.
        for _ in 0..5 {
            host.tick();
        }
        pipe.heard
            .borrow_mut()
            .push(Heard::Closed("the run ended".into()));
        player.advance(FRAME).unwrap();
        assert_eq!(*pipe.ended.borrow(), None);
        player.advance(FRAME * 2).unwrap();
        let hash = host.scene.world().hash().unwrap();
        assert_eq!(player.ticks(), 125);
        assert_eq!(
            *pipe.ended.borrow(),
            Some((125, hash, "the run ended".into()))
        );
        assert!(player.status().contains("the run ended"));
        // Once.
        *pipe.ended.borrow_mut() = None;
        player.input(vec![ball()]);
        player.advance(FRAME).unwrap();
        assert_eq!(*pipe.ended.borrow(), None);
        assert_eq!(
            pipe.sent.borrow().len(),
            0,
            "nobody hears keys after the end"
        );
    }

    #[test]
    fn another_state_than_the_host_has_stops_the_player() {
        let pipe = Pipe::default();
        let mut player = Player::live(Pile { bodies: BODIES }, Box::new(pipe.clone()));
        let mut host = Host::new(0, &pipe);
        host.tick();
        // The host got the ball, but says that it didn't.
        host.scene.input(&ball()).unwrap();
        host.tick();
        let said = player.advance(FRAME * 2).unwrap_err().to_string();
        assert!(said.contains("tick 1"), "{said}");

        let pipe = Pipe::default();
        let mut player = Player::live(Pile { bodies: BODIES }, Box::new(pipe.clone()));
        pipe.heard.borrow_mut().push(Heard::Bytes(vec![1, 2, 3]));
        assert!(player.advance(FRAME).is_err());
        pipe.heard.borrow_mut().push(Heard::Text("{}".into()));
        assert!(player.advance(FRAME).is_err());
    }
}
