use crate::cues::Told;
use crate::figure::Posed;
use kepler_ecs::Entity;
use kepler_math::{Quat, Vec3};
use kepler_render::{Thing, View};
use kepler_replay::Game;
use kepler_ui::{Tag, Values};
use std::collections::BTreeMap;
use std::time::Duration;

/// The bytes of a replay, and the hash of the state at its end.
pub type Taped = Result<(Vec<u8>, u64), Box<dyn std::error::Error>>;

/// How a game looks. It only ever reads the game, so a picture can't change the state.
pub trait Show {
    type Game: Game;

    /// The game at tick 0, the same each time. What this showed before is over.
    fn start(&mut self) -> Self::Game;

    /// The replay of a run to `ticks` with these inputs, each before its tick, and the hash of the
    /// state at its end. `None` if nothing can read a replay of this.
    fn replay(
        &self,
        _inputs: &BTreeMap<u64, Vec<<Self::Game as Game>::Input>>,
        _ticks: u64,
    ) -> Option<Taped> {
        None
    }

    /// The input before the first tick of a run that nobody owns, which gives the person their seat
    /// as a server does. `None` if the game has no seats.
    fn sit(&self) -> Option<<Self::Game as Game>::Input> {
        None
    }

    /// The input that starts the game again in a run that a host owns, as Enter does. The host puts
    /// it into the journal, so the replay starts again there too. `None` if the game has none.
    fn again(&self) -> Option<<Self::Game as Game>::Input> {
        None
    }

    /// Whether this input starts the game again. Then what this showed before is over.
    fn is_again(&self, _input: &<Self::Game as Game>::Input) -> bool {
        false
    }

    /// The game started again: what this showed before is over.
    fn forget(&mut self) {}

    /// The game goes back to an earlier state of the same run, and doesn't run to where it was
    /// again. What this remembers of the later ticks is over.
    fn rewind(&mut self) {
        self.forget();
    }

    /// The game took a state that it didn't run to itself, such as a server's snapshot.
    fn loaded(&self, _game: &mut Self::Game) {}

    /// The server had the state that the game ran to itself at the end of `tick`.
    fn confirmed(&self, _game: &mut Self::Game, _tick: u64) {}

    /// Whether the game shows a new round that started since the last [`see`](Self::see), for a
    /// player that gets states without the inputs that made them.
    fn is_new_round(&self, _game: &Self::Game) -> bool {
        false
    }

    /// What there is to see. Called once at tick 0 and once after each tick, so it may remember what
    /// happened earlier.
    fn see(&mut self, game: &Self::Game) -> Vec<Seen>;

    /// As [`see`](Self::see), while the others are shown at `shown`, by entity, and not where the
    /// game has them: see [`places`](Self::places). What follows from how they move, such as where
    /// they face and how they walk, follows from that way, so that nothing of the prediction shows
    /// on them.
    fn see_shown(&mut self, game: &Self::Game, _shown: &BTreeMap<Entity, Place>) -> Vec<Seen> {
        self.see(game)
    }

    /// Where each character is, by the entity that [`Seen::key`] begins with. While the person
    /// drives a run that a server owns, the others are shown where the server had them, slightly
    /// in the past, and only the own one is predicted. Those that this leaves out are shown as
    /// predicted.
    fn places(&self, _game: &Self::Game) -> BTreeMap<Entity, Vec3> {
        BTreeMap::new()
    }

    /// Where each entity that a cue may play from is, by the entity that [`Seen::key`] begins
    /// with, also one that nothing draws. A drawn one plays from where it is drawn instead.
    fn emitters(&self, _game: &Self::Game) -> BTreeMap<Entity, Vec3> {
        BTreeMap::new()
    }

    /// For the title of the window, where there is text.
    fn status(&self, game: &Self::Game) -> String;

    /// How the round ended, such as `Defeat`, once it did. `None` while it goes on, or if the game
    /// has no rounds.
    fn result(&self, _game: &Self::Game) -> Option<String> {
        None
    }

    /// The cues since the last call, for the sounds: each once, and those that a tick which ran
    /// again takes back. See [`crate::cues`].
    fn heard(&mut self) -> Vec<Told> {
        vec![]
    }

    /// What the screens of the game show now, such as its HUD. See [`crate::hud::read`].
    fn values(&self, _game: &Self::Game) -> Values {
        Values::default()
    }

    /// The player whom the screens show as the person's own, such as for an outcome that is
    /// theirs: the one that a server gave, or `None` while the person watches. Player 0 until then.
    /// `role` is the seat's role, if the server gave one.
    fn seat(&mut self, _player: Option<u32>, _role: Option<&str>) {}
}

/// Where a character is shown, if not where the game has it, and how fast it moves there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub at: Vec3,
    /// How far it is shown to move in a tick of time. A step between two frames would depend on
    /// the frame rate.
    pub per_tick: Vec3,
}

/// Something to draw. Between two ticks it's on the way from where it was to where it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    /// The same one in the next tick has the same key: whom it belongs to, and which part of it.
    pub key: (Entity, u16),
    pub thing: Thing,
    /// The camera follows this one.
    pub is_focus: bool,
    /// The camera keeps this one in the picture, with the others that it frames.
    pub framed: bool,
    /// A model that takes the place of the shape of `thing`, at its place.
    pub figure: Option<Posed>,
    /// UI that follows it in the world, such as its name or what it says. [`Tag::at`] is from the
    /// position of `thing`, so a tag moves with what is drawn between two ticks.
    pub tags: Vec<Tag>,
}

impl Seen {
    pub fn thing(entity: Entity, part: u16, thing: Thing) -> Self {
        Self {
            key: (entity, part),
            thing,
            is_focus: false,
            framed: false,
            figure: None,
            tags: vec![],
        }
    }
}

/// A camera, and what the keys and the mouse do. It doesn't know the state either: it gives inputs.
pub trait Controls<G: Game> {
    fn view(&self) -> View;

    /// The camera goes on to what it follows. After a long time it's there.
    fn follow(&mut self, focus: Vec3, elapsed: Duration);

    /// How what the camera follows is turned now. A camera that turns with it reads it.
    fn turn(&mut self, _turned: Quat) {}

    /// A camera that keeps several in the picture goes on to where these points all fit. After a
    /// long time it's there. Without points it stays where it is.
    fn frame(&mut self, _points: &[Vec3], _elapsed: Duration) {}

    /// The picture of this view is `aspect` times wider than high, for a camera that fits what it
    /// frames into it. Each view says its own, before each frame.
    fn shape(&mut self, _aspect: f32) {}

    /// The controls of the camera act for the time of one frame, whether or not it follows
    /// something. Apart from [`follow`](Self::follow), so that a camera put in place at once at a
    /// restart doesn't act for that long too.
    fn drive(&mut self, _elapsed: Duration) {}

    /// Puts the camera back.
    fn reset(&mut self);

    /// 1 brings the camera a step nearer, and -1 undoes that.
    fn zoom(&mut self, steps: f32);

    /// The mouse moved by this much, in points.
    fn mouse(&mut self, x: f32, y: f32);

    /// A key or a mouse button went down or up. The names are those of UGAS, such as `Key.W` or
    /// `Mouse.LeftButton`.
    fn key(&mut self, key: &str, down: bool) -> Vec<G::Input>;

    /// Whether the game reads this key, with the names of [`key`](Self::key).
    fn uses(&self, key: &str) -> bool;

    /// No key is down any more, for example because the window isn't in front.
    fn release(&mut self) -> Vec<G::Input>;

    /// What the keys that are down now say, for a new round that knows none of them yet. Without
    /// it, a key held through Enter does nothing until it is pressed again.
    fn held(&self) -> Vec<G::Input> {
        vec![]
    }

    /// What the keys do now, in a line for the person, such as `Turn: Q / E`. Empty if no key
    /// does anything.
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))] // Only the page has room for it.
    fn help(&self) -> String {
        String::new()
    }

    /// The server gave the person this player's number and this role. The keys send for them
    /// from now on, and the role's camera shows. The keys that were down are released.
    fn seat(&mut self, _player: u32, _role: &str) {}

    /// The person only watches: the keys send nothing, and the first camera shows. Called at each
    /// frame while they watch.
    fn watch(&mut self) {}
}
