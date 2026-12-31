use crate::figure::Posed;
use kepler_audio::Cue;
use kepler_ecs::Entity;
use kepler_math::Vec3;
use kepler_render::{Thing, View};
use kepler_replay::{Game, Header};
use kepler_ui::{Tag, Values};
use std::collections::BTreeMap;
use std::time::Duration;

/// How a game looks. It only ever reads the game, so a picture can't change the state.
pub trait Show {
    type Game: Game;

    /// The game at tick 0, the same each time. What this showed before is over.
    fn start(&mut self) -> Self::Game;

    /// Another game at tick 0, and what a replay of it depends on. `None` if nothing can read such a
    /// replay.
    fn record(&self) -> Option<(Self::Game, Header)> {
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

    /// Whether this part of what the camera follows, by [`Seen::key`], is part of its character,
    /// such as its body or its bars, and not of the world, such as a floor that the game keeps with
    /// it. A camera at its eyes leaves such parts out, as they would hide all else.
    fn is_of_character(&self, _key: (Entity, u16)) -> bool {
        true
    }

    /// For the title of the window, where there is text.
    fn status(&self, game: &Self::Game) -> String;

    /// How the round ended, such as `Defeat`, once it did. `None` while it goes on, or if the game
    /// has no rounds.
    fn result(&self, _game: &Self::Game) -> Option<&'static str> {
        None
    }

    /// The cues since the last call, for the sounds.
    fn heard(&mut self) -> Vec<Cue> {
        vec![]
    }

    /// What the screens of the game show now, such as its HUD. See [`crate::hud::NAMES`].
    fn values(&self, _game: &Self::Game) -> Values {
        Values::default()
    }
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
    /// See [`draw_with_signs`](kepler_render::Renderer::draw_with_signs).
    pub is_sign: bool,
    /// The camera follows this one.
    pub is_focus: bool,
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
            is_sign: false,
            is_focus: false,
            figure: None,
            tags: vec![],
        }
    }

    pub fn sign(entity: Entity, part: u16, thing: Thing) -> Self {
        Self {
            is_sign: true,
            ..Self::thing(entity, part, thing)
        }
    }
}

/// A camera, and what the keys and the mouse do. It doesn't know the state either: it gives inputs.
pub trait Controls<G: Game> {
    fn view(&self) -> View;

    /// The camera goes on to what it follows. After a long time it's there.
    fn follow(&mut self, focus: Vec3, elapsed: Duration);

    /// Puts the camera back.
    fn reset(&mut self);

    /// 1 brings the camera a step nearer, and -1 undoes that.
    fn zoom(&mut self, steps: f32);

    /// The mouse moved by this much, in points.
    fn mouse(&mut self, x: f32, y: f32);

    /// The mouse moved by this much, in points, while the window holds the pointer for a look:
    /// see [`is_looking`](Self::is_looking). The camera turns at once, and this gives the game's
    /// look inputs. A look says where the player looks, not how far it turned, so the last one of a
    /// frame says all that the others did.
    fn look(&mut self, x: f32, y: f32) -> Vec<G::Input> {
        self.mouse(x, y);
        vec![]
    }

    /// Whether the mouse looks: then a click holds the pointer, Escape lets it go, and a crosshair
    /// shows where the player looks.
    fn is_looking(&self) -> bool {
        false
    }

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
}
