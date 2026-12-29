//! From keys to what the simulation takes.
//!
//! The simulation, and so a replay, gets actions and no keys. A replay then still plays after
//! somebody changed the key bindings, it is the same from a keyboard and from a touch screen, and an
//! agent can play without inventing keys. Which keys are down isn't state: only [`Keys`] knows it.

use crate::Decision;
use kepler_content::{Document, Game, Kind, Problem, Value};
use kepler_ugas::TagId;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The action that walks. The documents don't say what an action does, so its name decides.
const MOVE: &str = "Move";

/// What the player does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Input {
    /// Walks this way from now on: right and forward, each from -1 to 1. Zero stands still.
    Move([f32; 2]),
    /// Pressed an action, such as `Fire`. Tries the abilities that have it as their input.
    Press(String),
    /// A decision for a character that somebody drives, such as a goblin. See
    /// [`minds`](crate::minds).
    Decide {
        character: String,
        decision: Decision,
    },
    /// Words that a character that somebody drives says, for
    /// [`SAYS_FOR`](crate::minds::SAYS_FOR) ticks. Empty words end those that show. At most
    /// [`MOST_WORDS`](crate::minds::MOST_WORDS) bytes, and no control characters such as a line
    /// break.
    Say { character: String, words: String },
    /// Starts a new round, as the scene starts, at this tick: Enter does it. The tick goes on.
    /// Last, so that older replays keep their bytes.
    Restart,
}

/// What the input documents say.
#[derive(Clone, Debug, Default)]
pub(crate) struct Actions {
    /// The player can act while it has all of these tags and none of `blocked`.
    pub required: Vec<TagId>,
    pub blocked: Vec<TagId>,
    /// The actions that an ability has as its input.
    pub presses: BTreeSet<String>,
    bindings: Vec<Binding>,
    /// The mapping document, for the keys that a player changes.
    pub(crate) mapping: Option<Value>,
}

#[derive(Clone, Debug)]
enum Binding {
    /// Keys for right, left, forward and back.
    Move([String; 4]),
    /// The action is on while all of the keys are down.
    Press { action: String, keys: Vec<String> },
}

impl Binding {
    fn keys(&self) -> &[String] {
        match self {
            Self::Move(keys) => keys,
            Self::Press { keys, .. } => keys,
        }
    }
}

/// The keys of a player, with the names that the mapping document has, such as `Key.W` or
/// `Mouse.LeftButton`.
#[derive(Clone, Debug)]
pub struct Keys {
    /// As the document has them.
    authored: Vec<Binding>,
    /// With the keys that the player changed.
    bindings: Vec<Binding>,
    down: BTreeSet<String>,
    /// A binding, by its index, and a key that was down when the binding got it. The binding
    /// ignores the key until it goes up. Other bindings with the key still see it.
    waiting: BTreeSet<(usize, String)>,
}

impl Keys {
    /// No key is down.
    #[must_use]
    pub fn new(setup: &crate::Setup) -> Self {
        Self {
            authored: setup.actions.bindings.clone(),
            bindings: setup.actions.bindings.clone(),
            down: BTreeSet::new(),
            waiting: BTreeSet::new(),
        }
    }

    /// The player changed keys: `now(action, key)` gives the key of now for an action and a key of
    /// the document. A binding that changes lets go first, and a key that is down when a binding gets
    /// it waits until it goes up (UGAS §11.8). Returns what that changes for the game.
    ///
    /// The simulation sees none of it: it gets the same actions, from other keys.
    pub fn rebind(&mut self, now: impl Fn(&str, &str) -> String) -> Vec<Input> {
        let walked = self.walk();
        let rebound = self.authored.iter().map(|binding| match binding {
            Binding::Move(keys) => Binding::Move(keys.clone().map(|key| now(MOVE, &key))),
            Binding::Press { action, keys } => Binding::Press {
                action: action.clone(),
                keys: keys.iter().map(|key| now(action, key)).collect(),
            },
        });
        let before = std::mem::replace(&mut self.bindings, rebound.collect());
        for (i, (old, new)) in before.iter().zip(&self.bindings).enumerate() {
            for (old, new) in old.keys().iter().zip(new.keys()) {
                if old != new && self.down.contains(new) {
                    self.waiting.insert((i, new.clone()));
                }
            }
        }
        let bindings = &self.bindings;
        self.waiting
            .retain(|(i, key)| bindings[*i].keys().contains(key));
        if self.walk() == walked {
            return vec![];
        }
        vec![Input::Move(self.walk())]
    }

    /// Whether this key does anything in the game.
    #[must_use]
    pub fn uses(&self, key: &str) -> bool {
        self.bindings.iter().any(|binding| match binding {
            Binding::Move(keys) => keys.iter().any(|k| k == key),
            Binding::Press { keys, .. } => keys.iter().any(|k| k == key),
        })
    }

    /// A key went down or up. Returns what that changes for the game, often nothing.
    pub fn set(&mut self, key: &str, down: bool) -> Vec<Input> {
        let (walked, pressed) = (self.walk(), self.pressed());
        if down {
            // A repeat of a waiting key keeps it waiting: only going up ends the wait.
            self.down.insert(key.to_owned());
        } else {
            self.down.remove(key);
            self.waiting.retain(|(_, k)| k != key);
        }
        let mut inputs = vec![];
        if self.walk() != walked {
            inputs.push(Input::Move(self.walk()));
        }
        let mut now = self.pressed();
        now.retain(|action| !pressed.contains(action));
        inputs.extend(now.into_iter().map(Input::Press));
        inputs
    }

    /// All keys went up, for example because the window isn't in front any more and gets no keys.
    pub fn release(&mut self) -> Vec<Input> {
        let walked = self.walk();
        self.down.clear();
        self.waiting.clear();
        if walked == [0.0; 2] {
            return vec![];
        }
        vec![Input::Move([0.0; 2])]
    }

    /// Whether a key is down for the binding at this index.
    fn held(&self, binding: usize, key: &str) -> bool {
        self.down.contains(key) && !self.waiting.contains(&(binding, key.to_owned()))
    }

    /// The first binding that isn't zero.
    fn walk(&self) -> [f32; 2] {
        let bindings = self.bindings.iter().enumerate();
        let mut values = bindings.filter_map(|(i, binding)| match binding {
            Binding::Move([right, left, forward, back]) => {
                let one = |key| f32::from(u8::from(self.held(i, key)));
                Some([one(right) - one(left), one(forward) - one(back)])
            }
            Binding::Press { .. } => None,
        });
        values.find(|v| *v != [0.0; 2]).unwrap_or_default()
    }

    /// The actions that are on, each once, in the order of the document.
    fn pressed(&self) -> Vec<String> {
        let mut on = vec![];
        for (i, binding) in self.bindings.iter().enumerate() {
            if let Binding::Press { action, keys } = binding
                && keys.iter().all(|key| self.held(i, key))
                && !on.contains(action)
            {
                on.push(action.clone());
            }
        }
        on
    }
}

/// Reads the input documents. What the game needs and this can't do is a problem. What changes nothing
/// is a note.
pub(crate) fn read(game: &Game, problems: &mut Vec<Problem>, notes: &mut Vec<Problem>) -> Actions {
    let mut actions = Actions {
        presses: game.definitions.inputs.iter().cloned().collect(),
        ..Actions::default()
    };
    let Some((set, mapping)) =
        only(game, Kind::InputActionSet, problems).zip(only(game, Kind::InputMapping, problems))
    else {
        return actions;
    };

    actions.mapping = Some(mapping.value.clone());
    let name = set.name().unwrap_or_default();
    if text(&mapping.value, "actionSet") != Some(name) {
        let message = format!("this has to be `{name}`, the only action set");
        problems.push(problem(mapping, "/actionSet", message));
    }
    if !matches!(text(&mapping.value, "platform"), None | Some("PC")) {
        let message = "the game only has bindings for `PC` yet".into();
        problems.push(problem(mapping, "/platform", message));
    }
    if let Some(tags) = get(&set.value, "activationTags") {
        let ids = |key| texts(tags, key).map(TagId::of).collect();
        actions.required = ids("requiredTags");
        actions.blocked = ids("blockedTags");
    }
    let buffer = get(&set.value, "inputBuffer").and_then(|b| get(b, "enabled"));
    if buffer == Some(&Value::Bool(true)) {
        let message = "the game keeps no presses for later yet: one that starts nothing is lost";
        notes.push(problem(set, "/inputBuffer", message.into()));
    }

    let documents = game.documents.iter();
    let documents: BTreeMap<&str, &Document> = documents
        .filter(|d| d.kind == Kind::InputAction)
        .filter_map(|d| Some((d.name()?, d)))
        .collect();
    let mut bound = BTreeSet::new();
    for (i, binding) in list(&mapping.value, "bindings").iter().enumerate() {
        let action = text(binding, "action").unwrap_or_default();
        let at = |key: &str| format!("/bindings/{i}/{key}");
        if action != MOVE && !actions.presses.contains(action) {
            let message = format!("`{action}` does nothing in this game yet");
            notes.push(problem(mapping, &at("action"), message));
            continue;
        }
        bound.insert(action);
        if !texts(&set.value, "actions").any(|a| a == action) {
            let message = format!("the action set `{name}` doesn't have `{action}`");
            problems.push(problem(mapping, &at("action"), message));
        }
        if action == MOVE && actions.presses.contains(MOVE) {
            let message = "`Move` walks, so it can't trigger an ability too".into();
            problems.push(problem(mapping, &at("action"), message));
        }
        let (keys, value, trigger) = if action == MOVE {
            ("compositeInputs", "Axis2D", "WhileHeld")
        } else {
            ("inputs", "Digital", "OnPressed")
        };
        if let Some(document) = documents.get(action) {
            for (key, only) in [("valueType", value), ("triggerBehavior", trigger)] {
                if text(&document.value, key) != Some(only) {
                    let message = format!("the game can only use `{only}` for `{action}` yet");
                    problems.push(problem(document, &format!("/{key}"), message));
                }
            }
        }
        let entries = binding.as_map().into_iter().flat_map(|map| map.iter());
        for (key, _) in entries.filter(|(key, _)| !["action", keys].contains(key)) {
            let message = format!("the game can't use `{key}` for `{action}` yet");
            problems.push(problem(mapping, &at(key), message));
        }
        let key = |input: &Value| text(input, "input").unwrap_or_default().to_owned();
        if action == MOVE {
            let side = |side| get(binding, keys).and_then(|all| get(all, side)).map(key);
            let sides = [side("right"), side("left"), side("up"), side("down")];
            if let [Some(right), Some(left), Some(up), Some(down)] = sides {
                let binding = Binding::Move([right, left, up, down]);
                actions.bindings.push(binding);
            } else {
                let message = "`Move` needs keys for `up`, `down`, `left` and `right`".into();
                problems.push(problem(mapping, &at(keys), message));
            }
        } else {
            let keys: Vec<String> = list(binding, keys).iter().map(key).collect();
            if keys.is_empty() {
                let message = format!("`{action}` needs at least one key in `inputs`");
                problems.push(problem(mapping, &at("inputs"), message));
            }
            let action = action.to_owned();
            actions.bindings.push(Binding::Press { action, keys });
        }
    }
    let used = std::iter::once(MOVE).chain(actions.presses.iter().map(String::as_str));
    for action in used.filter(|action| !bound.contains(action)) {
        let message = format!("no key does `{action}`");
        notes.push(problem(mapping, "/bindings", message));
    }
    actions
}

/// The only document of a kind.
pub(crate) fn only<'g>(
    game: &'g Game,
    kind: Kind,
    problems: &mut Vec<Problem>,
) -> Option<&'g Document> {
    let documents: Vec<&Document> = game.documents.iter().filter(|d| d.kind == kind).collect();
    if let [document] = documents[..] {
        return Some(document);
    }
    problems.push(Problem {
        source: "the whole game".into(),
        document: 0,
        path: String::new(),
        rule: "unsupported",
        message: format!(
            "arena needs exactly one {kind:?}, and has {}",
            documents.len()
        ),
    });
    None
}

pub(crate) fn problem(document: &Document, path: &str, message: String) -> Problem {
    Problem {
        source: document.source.clone(),
        document: document.index,
        path: path.into(),
        rule: "unsupported",
        message,
    }
}

fn get<'v>(value: &'v Value, key: &str) -> Option<&'v Value> {
    value.as_map()?.get(key)
}

fn text<'v>(value: &'v Value, key: &str) -> Option<&'v str> {
    get(value, key)?.as_text()
}

fn list<'v>(value: &'v Value, key: &str) -> &'v [Value] {
    let list = get(value, key).and_then(Value::as_list);
    list.unwrap_or_default()
}

fn texts<'v>(value: &'v Value, key: &str) -> impl Iterator<Item = &'v str> {
    list(value, key).iter().filter_map(Value::as_text)
}
