//! From device inputs to the values of actions, with the action sets that are on (§11.2, §11.5,
//! §11.6, §11.10).

use crate::{ActionSet, Controls, DeviceInput, Inputs, Mapping, Side, ValueType};
use std::collections::{BTreeMap, BTreeSet};

/// What changed for an action in an [`update`](Router::update).
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A digital action went on.
    Started(String),
    /// A digital action went off.
    Completed(String),
    /// An axis action has another value.
    Changed(String, [f32; 3]),
}

/// The action sets that are on, and the inputs that are down, of one local player.
///
/// A game turns sets on and off as it goes, such as `Menu` over `OnFoot`. When several sets are
/// on, the one with the highest priority goes first, and on a tie the one turned on last. An
/// exclusive set turns off the sets that aren't exclusive at its priority and below, so a menu
/// blocks gameplay. A set that isn't exclusive only hides the inputs that its actions use.
///
/// Within that order, the bindings of an action with a higher priority go first. The first binding
/// of an action that is on gives its value; values are never summed. An on binding of an action
/// with `consumeInput` hides its inputs from the bindings of other actions with a lower priority, so
/// Shift+F with a higher priority than F leaves F alone.
#[derive(Clone, Debug, Default)]
pub struct Router {
    enabled: Vec<String>,
    held: BTreeMap<DeviceInput, f32>,
    values: BTreeMap<String, [f32; 3]>,
}

/// A binding that applies, with where it ranks.
struct Ranked<'a> {
    rank: (i64, i64),
    binding: &'a crate::Binding,
}

impl Router {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Turns a set on, above the others of its priority.
    pub fn enable(&mut self, action_set: &str) {
        self.disable(action_set);
        self.enabled.push(action_set.to_owned());
    }

    /// Turns a set off.
    pub fn disable(&mut self, action_set: &str) {
        self.enabled.retain(|set| set != action_set);
    }

    /// The sets that are turned on, in the order they were.
    #[must_use]
    pub fn enabled(&self) -> &[String] {
        &self.enabled
    }

    /// The sets that work now, first the one that goes first. A set without a document never works.
    #[must_use]
    pub fn active<'c>(&self, controls: &'c Controls) -> Vec<&'c ActionSet> {
        let enabled: Vec<(usize, &ActionSet)> = self
            .enabled
            .iter()
            .enumerate()
            .filter_map(|(i, name)| Some((i, controls.action_set(name)?)))
            .collect();
        let blocked = |set: &ActionSet| {
            !set.exclusive
                && enabled
                    .iter()
                    .any(|(_, e)| e.exclusive && e.name != set.name && e.priority >= set.priority)
        };
        let mut active: Vec<(usize, &ActionSet)> = enabled
            .iter()
            .copied()
            .filter(|(_, s)| !blocked(s))
            .collect();
        active.sort_by_key(|(i, set)| (std::cmp::Reverse(set.priority), std::cmp::Reverse(*i)));
        active.into_iter().map(|(_, set)| set).collect()
    }

    /// An input went to this value: 1 or 0 for a button, from -1 to 1 for an axis. A stick gives
    /// its components, such as `Gamepad.LeftStick.X`.
    pub fn input(&mut self, input: &DeviceInput, value: f32) {
        if value == 0.0 || !value.is_finite() {
            self.held.remove(input);
        } else {
            self.held.insert(input.clone(), value);
        }
    }

    /// Every input went up, such as when the window lost the focus.
    pub fn release_all(&mut self) {
        self.held.clear();
    }

    /// The value of an action after the last [`update`](Self::update). Digital actions are 1 or 0.
    #[must_use]
    pub fn value(&self, action: &str) -> [f32; 3] {
        self.values.get(action).copied().unwrap_or_default()
    }

    /// Whether a digital action is on after the last update.
    #[must_use]
    pub fn is_on(&self, action: &str) -> bool {
        self.value(action) != [0.0; 3]
    }

    /// Computes the actions from the inputs that are down, with the bindings, remaps and modifiers
    /// of `controls`. Returns what changed, by action name.
    pub fn update(&mut self, controls: &Controls) -> Vec<Event> {
        let active = self.active(controls);
        let mappings = controls.mapper().mappings();
        let platform = controls.mapper().platform();
        let applies = |m: &&Mapping| m.platform.is_none() || m.platform.as_deref() == platform;
        let mut ranked: Vec<(usize, usize, Ranked)> = vec![];
        for (order, set) in active.iter().enumerate() {
            let of_set = mappings
                .iter()
                .filter(applies)
                .filter(|m| m.action_set == set.name);
            let bindings = of_set.flat_map(|m| &m.bindings).enumerate();
            for (index, binding) in bindings.filter(|(_, b)| set.actions.contains(&b.action)) {
                let rank = (set.priority, binding.priority);
                ranked.push((order, index, Ranked { rank, binding }));
            }
        }
        // Higher ranks first, then the set that goes first, then the order of the documents.
        ranked.sort_by_key(|(order, index, r)| (std::cmp::Reverse(r.rank), *order, *index));

        let mut values: BTreeMap<String, [f32; 3]> = BTreeMap::new();
        // Each hidden input, with the action that hid it and the rank of its binding.
        let mut consumed: BTreeMap<DeviceInput, (String, (i64, i64))> = BTreeMap::new();
        for (_, _, ranked) in &ranked {
            let binding = ranked.binding;
            let action = controls.action(&binding.action);
            let hidden = |input: &DeviceInput| {
                consumed
                    .get(input)
                    .is_some_and(|(by, rank)| *by != action.name && *rank > ranked.rank)
            };
            let read = |input: &DeviceInput| {
                if hidden(input) {
                    0.0
                } else {
                    self.held.get(input).copied().unwrap_or(0.0)
                }
            };
            let n = action.value_type.components();
            let mut value = raw(&binding.inputs, action.value_type, &read);
            for name in &binding.modifiers {
                if let Some(modify) = controls.modifier(name) {
                    value = modify.apply(value, n);
                }
            }
            if action.value_type == ValueType::Digital {
                value = [f32::from(u8::from(value[0] != 0.0)), 0.0, 0.0];
            }
            let on = value != [0.0; 3];
            if !on {
                continue;
            }
            if action.consume_input {
                for input in leaves(&binding.inputs) {
                    consumed
                        .entry(input)
                        .or_insert_with(|| (action.name.clone(), ranked.rank));
                }
            }
            values.entry(action.name.clone()).or_insert(value);
        }

        let mut events = vec![];
        let names: BTreeSet<&String> = self.values.keys().chain(values.keys()).collect();
        for name in names {
            let (before, now) = (self.values.get(name), values.get(name));
            if before == now {
                continue;
            }
            if controls.action(name).value_type == ValueType::Digital {
                events.push(if now.is_some() {
                    Event::Started(name.clone())
                } else {
                    Event::Completed(name.clone())
                });
            } else {
                events.push(Event::Changed(
                    name.clone(),
                    now.copied().unwrap_or_default(),
                ));
            }
        }
        self.values = values;
        events
    }
}

/// The inputs that a binding reads, with the components of a stick in place of the stick.
fn leaves(inputs: &Inputs) -> Vec<DeviceInput> {
    let mut leaves = vec![];
    for input in inputs.iter() {
        if input.components() == 2 {
            for axis in ["X", "Y"] {
                leaves.push(DeviceInput {
                    input: format!("{}.{axis}", input.input),
                    ..input.clone()
                });
            }
        } else {
            leaves.push(input.clone());
        }
    }
    leaves
}

/// The value of a binding before its modifiers.
fn raw(inputs: &Inputs, value_type: ValueType, read: &dyn Fn(&DeviceInput) -> f32) -> [f32; 3] {
    match inputs {
        Inputs::List(_) if value_type == ValueType::Digital => {
            // A chord: as far as the least pressed of its inputs.
            let all = leaves(inputs)
                .iter()
                .map(|i| read(i).abs())
                .fold(f32::INFINITY, f32::min);
            [if all.is_finite() { all } else { 0.0 }, 0.0, 0.0]
        }
        Inputs::List(_) => {
            // The components in the order of the documents.
            let mut value = [0.0; 3];
            for (i, input) in leaves(inputs).iter().take(3).enumerate() {
                value[i] = read(input);
            }
            value
        }
        Inputs::Composite(sides) => {
            let side = |want: Side| {
                let of = sides.iter().filter(|(s, _)| *s == want);
                of.map(|(_, input)| read(input).abs()).fold(0.0, f32::max)
            };
            let x = side(Side::Right) - side(Side::Left);
            let y = side(Side::Up) - side(Side::Down);
            let z = side(Side::Forward) - side(Side::Backward);
            match value_type {
                ValueType::Digital => {
                    let any = Side::ALL.iter().map(|s| side(*s)).fold(0.0, f32::max);
                    [any, 0.0, 0.0]
                }
                ValueType::Axis1D => [x + y + z, 0.0, 0.0],
                ValueType::Axis2D => [x, y, 0.0],
                ValueType::Axis3D => [x, y, z],
            }
        }
    }
}
