//! Characters that somebody outside the simulation drives, such as a language model through the hub.
//!
//! A decision comes as an [`Input::Decide`](crate::Input::Decide), so the journal of a replay has it
//! at its tick, and the replay needs nobody to decide again. A decision holds for [`DEADLINE`] ticks.
//! Without a newer one by then, the character does what its behavior does by itself. The deadline is
//! in ticks and never in seconds, so a slow answer changes when a decision comes, and the journal says
//! when.
//!
//! A driven character can also say words, with an [`Input::Say`](crate::Input::Say). They show for
//! [`SAYS_FOR`] ticks and change nothing else: what it does goes on. Words are state like a
//! decision, so a replay shows them at the same ticks. They are text and never markup.
//!
//! Only who has a behavior with `ChaseSpeed` takes decisions: it walks with that speed.
//! [`Arena::sight`](crate::Arena::sight) says what a character perceives: whom it saw when it last
//! looked, as for a goblin that decides by itself.

use kepler_ecs::{Entity, Resource};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How many ticks a decision holds: two seconds.
pub const DEADLINE: u64 = 120;

/// How many ticks words show: four seconds.
pub const SAYS_FOR: u64 = 240;

/// The most bytes of words at once. About two lines of a speech bubble.
pub const MOST_WORDS: usize = 200;

/// What a driven character does, until the next decision or the [`DEADLINE`].
///
/// In JSON: `{"walk": [x, z]}`, `{"chase": "player-1"}` or `"stand"`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Decision {
    /// Walks this way along the ground with its chase speed: X and Z of the world, each from -1 to
    /// 1. Longer than 1 walks as fast as 1.
    Walk([f32; 2]),
    /// Walks to somebody that it sees now, by name, and tries its attacks within reach, as a goblin
    /// does by itself. If that one goes down, the character does what it does by itself.
    Chase(String),
    /// Stands where it is.
    Stand,
}

/// What a session sends to act: a [`Decision`], or words.
///
/// In JSON: a decision, or `{"say": "words"}`. See [`Action::input`].
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Action {
    Decide(Decision),
    Say(Words),
}

/// What a character says, as in `{"say": "Who goes there?"}`. Only that form: a derived struct
/// would also take `["Who goes there?"]`, which no session should have to guess.
#[derive(Clone, Debug, PartialEq)]
pub struct Words {
    pub say: String,
}

impl<'de> Deserialize<'de> for Words {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Only;
        impl<'de> serde::de::Visitor<'de> for Only {
            type Value = Words;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(r#"{"say": <words>}"#)
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Words, A::Error> {
                let mut say = None;
                while let Some(key) = map.next_key::<String>()? {
                    if key != "say" {
                        return Err(serde::de::Error::unknown_field(&key, &["say"]));
                    }
                    if say.is_some() {
                        return Err(serde::de::Error::duplicate_field("say"));
                    }
                    say = Some(map.next_value()?);
                }
                let say = say.ok_or_else(|| serde::de::Error::missing_field("say"))?;
                Ok(Words { say })
            }
        }
        deserializer.deserialize_map(Only)
    }
}

impl Action {
    /// The input that does it for this character.
    #[must_use]
    pub fn input(self, character: &str) -> crate::Input {
        let character = character.to_owned();
        match self {
            Self::Decide(decision) => crate::Input::Decide {
                character,
                decision,
            },
            Self::Say(Words { say }) => crate::Input::Say {
                character,
                words: say,
            },
        }
    }
}

/// A decision, with the entity in place of a name.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum Order {
    Walk([f32; 2]),
    Chase(Entity),
    Stand,
}

/// A decision that holds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Holds {
    pub order: Order,
    /// The first tick that it no longer holds.
    pub until: u64,
}

/// Words that show.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Line {
    pub words: String,
    /// The first tick that they no longer show.
    pub until: u64,
}

/// What somebody outside decided for a character: what it does and what it says. Each ends by
/// itself.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Mind {
    pub holds: Option<Holds>,
    pub line: Option<Line>,
}

impl Mind {
    /// Drops what ended before `tick`. Whether something is left.
    pub fn forget(&mut self, tick: u64) -> bool {
        if self.holds.is_some_and(|h| tick >= h.until) {
            self.holds = None;
        }
        if self.line.as_ref().is_some_and(|l| tick >= l.until) {
            self.line = None;
        }
        self.holds.is_some() || self.line.is_some()
    }
}

/// The decisions that hold and the words that show, by character. Empty until somebody drives one,
/// so a game without drivers keeps its state hashes.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Minds(pub BTreeMap<Entity, Mind>);

impl Resource for Minds {
    const NAME: &str = "arena.minds";
}

/// What a character perceives, for whoever decides for it. Names and numbers come from the game's
/// documents.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sight {
    /// The tick that runs next. A decision now comes before it.
    pub tick: u64,
    /// The character itself.
    pub me: Seen,
    /// Which way it looks, along the ground.
    pub facing: [f64; 3],
    /// Whom it saw when it last looked, in the order of the scene.
    pub sees: Vec<Seen>,
    /// The decision that holds, if one does.
    pub decision: Option<Decision>,
    /// The first tick that it no longer holds.
    pub until: Option<u64>,
}

/// Somebody, as a character sees it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Seen {
    pub name: String,
    pub team: Option<String>,
    /// Of the feet.
    pub position: [f64; 3],
    pub health: Option<f64>,
}
