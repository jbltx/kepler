use crate::{Binding, DeviceInput, Inputs, Mapping};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// A slot of a binding, named by what it holds in the documents and never by an index. So a saved
/// remap still finds its slot after somebody added a binding above it (§11.8).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Slot {
    pub action_set: String,
    /// The platform of the mapping, `None` for the one of every platform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    pub action: String,
    /// The input that the document gives this slot.
    pub authored: DeviceInput,
}

/// What a remap does to the other actions of the set that use the new input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// They keep it, and the result lists them.
    #[default]
    Report,
    /// They get the old input.
    Swap,
}

/// Why a remap changed nothing. When several apply, the first in this order wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No device has the new input.
    InvalidInput,
    /// No binding of the action that the player may change has the old input.
    NoMatch,
    /// The new input gives another number of components than the old one.
    ComponentMismatch,
    /// A swap would change a binding that the player may not change.
    SwapNotRebindable,
    /// A binding would hold the same input twice.
    DuplicateInput,
    /// The game keeps this input for itself, such as Escape for its menu.
    Reserved,
    /// This platform doesn't let the player use this device.
    DeviceNotAllowed,
    /// The slot isn't one of the documents, or the player may not change it.
    NoSlot,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidInput => "no device has this input",
            Self::NoMatch => "no binding of the action that can change has this input",
            Self::ComponentMismatch => "the new input has another number of components",
            Self::SwapNotRebindable => "the other action can't give up this input",
            Self::DuplicateInput => "a binding would have the same input twice",
            Self::Reserved => "the game keeps this input for itself",
            Self::DeviceNotAllowed => "this platform doesn't allow this device",
            Self::NoSlot => "no binding that the player may change has this slot",
        })
    }
}

impl std::error::Error for Refusal {}

/// Another action of the same set that uses the new input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub action: String,
    pub is_rebindable: bool,
}

/// What a remap did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Remapped {
    /// In `Report` mode the actions that use the new input too. Empty in `Swap` mode: they got the
    /// old one, and their slots are in `changed`.
    pub conflicts: Vec<Conflict>,
    /// The slots that hold another input now. A binding with one of them must release first (§11.10).
    pub changed: Vec<Slot>,
}

/// The input mapper of one local player (§11.8). It keeps the documents as they are and the remaps
/// of the player beside them. The simulation never sees it: it gets the same actions, whatever key
/// does them.
#[derive(Clone, Debug)]
pub struct Mapper {
    platform: Option<String>,
    mappings: Vec<Mapping>,
    /// `None` for a slot that the player unbound.
    remaps: Remaps,
}

type Remaps = BTreeMap<Slot, Option<DeviceInput>>;

/// A slot of a binding that applies, with its input now.
struct Place {
    mapping: usize,
    binding: usize,
    slot: Slot,
    rebindable: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    remaps: Vec<SavedRemap>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedRemap {
    action_set: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    platform: Option<String>,
    action: String,
    authored: DeviceInput,
    /// `null` for a slot that the player unbound.
    input: Option<DeviceInput>,
}

impl Mapper {
    /// The mappings of a game, on a platform such as `PC`. Those of other platforms are kept, so
    /// that loading keeps their remaps, but never apply.
    #[must_use]
    pub fn new(mappings: Vec<Mapping>, platform: Option<&str>) -> Self {
        Self {
            platform: platform.map(str::to_owned),
            mappings,
            remaps: BTreeMap::new(),
        }
    }

    /// The input of a slot now: the remap of the player, or the one of the document. `None` if the
    /// player unbound it.
    #[must_use]
    pub fn current<'a>(&'a self, slot: &'a Slot) -> Option<&'a DeviceInput> {
        match self.remaps.get(slot) {
            Some(remap) => remap.as_ref(),
            None => Some(&slot.authored),
        }
    }

    /// The remaps of the player, each with its slot. `None` for an unbound slot.
    pub fn remaps(&self) -> impl Iterator<Item = (&Slot, Option<&DeviceInput>)> {
        self.remaps
            .iter()
            .map(|(slot, input)| (slot, input.as_ref()))
    }

    /// The platform that the mappings apply on.
    #[must_use]
    pub fn platform(&self) -> Option<&str> {
        self.platform.as_deref()
    }

    /// The mappings of the documents, as they are.
    #[must_use]
    pub fn authored(&self) -> &[Mapping] {
        &self.mappings
    }

    /// Every slot of the bindings of an action that apply on this platform, in the order of the
    /// documents, with whether the player may change it.
    #[must_use]
    pub fn slots(&self, action_set: &str, action: &str) -> Vec<(Slot, bool)> {
        let places = self.places(action_set).into_iter();
        let places = places.filter(|p| p.slot.action == action);
        places.map(|p| (p.slot, p.rebindable)).collect()
    }

    /// The bindings of an action that apply on this platform, with the inputs of now. Also those that
    /// the player may not change: a settings screen leaves them out. An unbound slot drops its side
    /// of a composite, and the whole binding of a list: a chord or an axis without one of its inputs
    /// would do something else.
    #[must_use]
    pub fn bindings_for_action(&self, action_set: &str, action: &str) -> Vec<Binding> {
        let mappings = self.mappings.iter().filter(|m| self.applies(m, action_set));
        let bindings = mappings.flat_map(|m| m.bindings.iter().map(move |b| (m, b)));
        let bindings = bindings.filter(|(_, b)| b.action == action);
        bindings
            .filter_map(|(m, b)| self.now(m, b, &self.remaps))
            .collect()
    }

    /// All mappings, with the inputs of now. Unbound slots are left out as in
    /// [`bindings_for_action`](Self::bindings_for_action).
    #[must_use]
    pub fn mappings(&self) -> Vec<Mapping> {
        let now = |m: &Mapping| Mapping {
            bindings: m
                .bindings
                .iter()
                .filter_map(|b| self.now(m, b, &self.remaps))
                .collect(),
            ..m.clone()
        };
        self.mappings.iter().map(now).collect()
    }

    /// Puts `new` in place of `old` in every binding of the action that the player may change, in
    /// every slot, in the mapping of this platform and in the one of all platforms. A refused call
    /// changes nothing.
    ///
    /// # Errors
    /// The first [`Refusal`] that applies.
    pub fn remap_binding(
        &mut self,
        action_set: &str,
        action: &str,
        old: &DeviceInput,
        new: &DeviceInput,
        mode: Mode,
    ) -> Result<Remapped, Refusal> {
        if !new.is_valid() {
            return Err(Refusal::InvalidInput);
        }
        let places = self.places(action_set);
        let matches: Vec<&Place> = places
            .iter()
            .filter(|p| p.slot.action == action && p.rebindable)
            .filter(|p| self.current(&p.slot) == Some(old))
            .collect();
        self.apply(&places, &matches, Some(old), new, mode)
    }

    /// Puts `new` in a slot. A slot with an input does as
    /// [`remap_binding`](Self::remap_binding) from that input, so every binding of the action with
    /// it changes. An unbound slot gets `new` alone, and in `Swap` mode the other actions with `new`
    /// lose it.
    ///
    /// # Errors
    /// [`Refusal::NoSlot`] if no binding that the player may change on this platform has the slot,
    /// or else as [`remap_binding`](Self::remap_binding).
    pub fn rebind_slot(
        &mut self,
        slot: &Slot,
        new: &DeviceInput,
        mode: Mode,
    ) -> Result<Remapped, Refusal> {
        if !self.has_slot(slot) {
            return Err(Refusal::NoSlot);
        }
        if let Some(old) = self.current(slot).cloned() {
            return self.remap_binding(&slot.action_set, &slot.action, &old, new, mode);
        }
        if !new.is_valid() {
            return Err(Refusal::InvalidInput);
        }
        let places = self.places(&slot.action_set);
        let matches: Vec<&Place> = places.iter().filter(|p| p.slot == *slot).collect();
        self.apply(&places, &matches, None, new, mode)
    }

    /// Takes the input of a slot away, and of every other binding of the action with the same input,
    /// as a remap would change them. Returns the slots that changed.
    ///
    /// # Errors
    /// [`Refusal::NoSlot`] if no binding that the player may change on this platform has the slot.
    pub fn unbind(&mut self, slot: &Slot) -> Result<Vec<Slot>, Refusal> {
        if !self.has_slot(slot) {
            return Err(Refusal::NoSlot);
        }
        let Some(old) = self.current(slot).cloned() else {
            return Ok(vec![]);
        };
        let mut remaps = self.remaps.clone();
        for place in self.places(&slot.action_set) {
            let same = place.slot.action == slot.action && place.rebindable;
            if same && self.current(&place.slot) == Some(&old) {
                remaps.insert(place.slot, None);
            }
        }
        Ok(self.replace(remaps))
    }

    /// Whether a binding that the player may change, and that applies here, has this slot.
    fn has_slot(&self, slot: &Slot) -> bool {
        let places = self.places(&slot.action_set);
        places.iter().any(|p| p.rebindable && p.slot == *slot)
    }

    /// Puts `new` in the slots of `matches`, which held `old`. Changes nothing if it refuses.
    fn apply(
        &mut self,
        places: &[Place],
        matches: &[&Place],
        old: Option<&DeviceInput>,
        new: &DeviceInput,
        mode: Mode,
    ) -> Result<Remapped, Refusal> {
        let Some(first) = matches.first() else {
            return Err(Refusal::NoMatch);
        };
        let action = first.slot.action.clone();
        let components =
            old.map_or_else(|| first.slot.authored.components(), DeviceInput::components);
        if new.components() != components {
            return Err(Refusal::ComponentMismatch);
        }
        if old == Some(new) {
            return Ok(Remapped::default());
        }
        let others: Vec<&Place> = places
            .iter()
            .filter(|p| p.slot.action != action && self.now_of(p) == Some(new))
            .collect();
        if mode == Mode::Swap && others.iter().any(|p| !p.rebindable) {
            return Err(Refusal::SwapNotRebindable);
        }

        let mut remaps = self.remaps.clone();
        let mut set = |slot: &Slot, input: Option<&DeviceInput>| {
            if input == Some(&slot.authored) {
                remaps.remove(slot);
            } else {
                remaps.insert(slot.clone(), input.cloned());
            }
        };
        for place in matches {
            set(&place.slot, Some(new));
        }
        let mut conflicts = vec![];
        for place in &others {
            if mode == Mode::Swap {
                set(&place.slot, old);
            } else {
                add_conflict(&mut conflicts, place);
            }
        }
        let touched = matches.iter().chain(&others);
        let touched: BTreeSet<_> = touched.map(|p| (p.mapping, p.binding)).collect();
        if touched.into_iter().any(|at| self.has_twice(at, &remaps)) {
            return Err(Refusal::DuplicateInput);
        }
        let changed = self.replace(remaps);
        Ok(Remapped { conflicts, changed })
    }

    /// Forgets the remaps of a set. Returns the slots that changed.
    pub fn reset_to_defaults(&mut self, action_set: &str) -> Vec<Slot> {
        let mut remaps = self.remaps.clone();
        remaps.retain(|slot, _| slot.action_set != action_set);
        self.replace(remaps)
    }

    /// Forgets the remaps of one action. Returns the slots that changed.
    ///
    /// The other actions keep theirs, so one of them may share an input with this one again: a
    /// menu asks [`conflicts`](Self::conflicts) afterwards.
    pub fn reset_action(&mut self, action_set: &str, action: &str) -> Vec<Slot> {
        let mut remaps = self.remaps.clone();
        remaps.retain(|slot, _| slot.action_set != action_set || slot.action != action);
        self.replace(remaps)
    }

    /// Forgets every remap. Returns the slots that changed.
    pub fn reset_all(&mut self) -> Vec<Slot> {
        self.replace(BTreeMap::new())
    }

    /// The other actions of the set that have an input of this action now, on this platform, each
    /// once and in the order of the documents.
    #[must_use]
    pub fn conflicts(&self, action_set: &str, action: &str) -> Vec<Conflict> {
        let places = self.places(action_set);
        let mine: Vec<&DeviceInput> = places
            .iter()
            .filter(|p| p.slot.action == action)
            .filter_map(|p| self.now_of(p))
            .collect();
        let mut conflicts: Vec<Conflict> = vec![];
        for place in places.iter().filter(|p| p.slot.action != action) {
            let shared = self
                .now_of(place)
                .is_some_and(|input| mine.contains(&input));
            if shared {
                add_conflict(&mut conflicts, place);
            }
        }
        conflicts
    }

    /// The remaps, as a text for their own file. Never in the save of a game: they belong to the
    /// player (§14).
    #[must_use]
    pub fn save_mappings(&self) -> String {
        let remaps = self.remaps.iter().map(|(slot, input)| SavedRemap {
            action_set: slot.action_set.clone(),
            platform: slot.platform.clone(),
            action: slot.action.clone(),
            authored: slot.authored.clone(),
            input: input.clone(),
        });
        let saved = Saved {
            remaps: remaps.collect(),
        };
        serde_json::to_string_pretty(&saved).expect("a remap is always JSON")
    }

    /// Takes the remaps of [`save_mappings`](Self::save_mappings) in place of those of now. Drops
    /// without a word what doesn't fit the documents any more, and all of a text that isn't one of
    /// ours. Returns the slots that changed.
    pub fn load_mappings(&mut self, text: &str) -> Vec<Slot> {
        self.load_mappings_if(text, |_| true)
    }

    /// As [`load_mappings`](Self::load_mappings), and drops each remap to an input that `keep`
    /// refuses. It sees the typed remaps, so a remap written in another form of JSON, such as an
    /// array, can't slip past it.
    pub(crate) fn load_mappings_if(
        &mut self,
        text: &str,
        keep: impl Fn(&DeviceInput) -> bool,
    ) -> Vec<Slot> {
        let saved = serde_json::from_str(text).unwrap_or(Saved { remaps: vec![] });
        let mut remaps = BTreeMap::new();
        for remap in saved.remaps {
            let slot = Slot {
                action_set: remap.action_set,
                platform: remap.platform,
                action: remap.action,
                authored: remap.authored,
            };
            let input = remap.input;
            let usable = |input: &DeviceInput| {
                input.is_valid() && input.components() == slot.authored.components()
            };
            if !input.as_ref().is_none_or(|i| usable(i) && keep(i)) {
                continue;
            }
            if input.as_ref() == Some(&slot.authored) || remaps.contains_key(&slot) {
                continue;
            }
            let fits = self
                .all_places()
                .iter()
                .any(|p| p.rebindable && p.slot == slot);
            if fits {
                remaps.insert(slot, input);
            }
        }
        // Duplicates are checked against all the remaps together: one remap alone can clash with
        // an input that another one moves away. A binding with an input twice loses its remaps,
        // and that can change another binding that shares a slot, so this runs until none has.
        loop {
            let places = self.all_places();
            let none = BTreeMap::new();
            // A binding authored with an input twice stays so: that is not the remaps' fault.
            let twice = places.iter().find(|p| {
                let at = (p.mapping, p.binding);
                p.rebindable && self.has_twice(at, &remaps) && !self.has_twice(at, &none)
            });
            let Some(twice) = twice else { break };
            let (i, j) = (twice.mapping, twice.binding);
            remaps.retain(|slot, _| {
                !places
                    .iter()
                    .any(|p| (p.mapping, p.binding) == (i, j) && p.slot == *slot)
            });
        }
        self.replace(remaps)
    }

    fn applies(&self, mapping: &Mapping, action_set: &str) -> bool {
        mapping.action_set == action_set
            && (mapping.platform.is_none() || mapping.platform == self.platform)
    }

    /// Every slot of every mapping.
    fn all_places(&self) -> Vec<Place> {
        let mut places = vec![];
        for (i, mapping) in self.mappings.iter().enumerate() {
            for (j, binding) in mapping.bindings.iter().enumerate() {
                for input in binding.inputs.iter() {
                    places.push(Place {
                        mapping: i,
                        binding: j,
                        slot: slot(mapping, binding, input),
                        rebindable: binding.is_rebindable,
                    });
                }
            }
        }
        places
    }

    /// The slots of the mappings of a set that apply on this platform.
    fn places(&self, action_set: &str) -> Vec<Place> {
        let mut places = self.all_places();
        places.retain(|p| self.applies(&self.mappings[p.mapping], action_set));
        places
    }

    /// The input of a place now. A binding that the player may not change keeps its own.
    fn now_of<'a>(&'a self, place: &'a Place) -> Option<&'a DeviceInput> {
        if place.rebindable {
            self.current(&place.slot)
        } else {
            Some(&place.slot.authored)
        }
    }

    /// The input of each slot of a binding with these remaps, in order. `None` if unbound.
    fn inputs_now(
        mapping: &Mapping,
        binding: &Binding,
        remaps: &Remaps,
    ) -> Vec<Option<DeviceInput>> {
        let inputs = binding.inputs.iter();
        let now = |input: &DeviceInput| {
            if !binding.is_rebindable {
                return Some(input.clone());
            }
            match remaps.get(&slot(mapping, binding, input)) {
                Some(remap) => remap.clone(),
                None => Some(input.clone()),
            }
        };
        inputs.map(now).collect()
    }

    /// A binding with the inputs that these remaps give it. `None` if it has none left that work.
    fn now(&self, mapping: &Mapping, binding: &Binding, remaps: &Remaps) -> Option<Binding> {
        let mut inputs = Self::inputs_now(mapping, binding, remaps).into_iter();
        let mut now = binding.clone();
        now.inputs = match &binding.inputs {
            Inputs::List(_) => Inputs::List(inputs.collect::<Option<_>>()?),
            Inputs::Composite(sides) => {
                let sides = sides.iter().zip(&mut inputs);
                let sides: Vec<_> = sides
                    .filter_map(|((side, _), i)| Some((*side, i?)))
                    .collect();
                if sides.is_empty() {
                    return None;
                }
                Inputs::Composite(sides)
            }
        };
        Some(now)
    }

    fn has_twice(&self, (i, j): (usize, usize), remaps: &Remaps) -> bool {
        let mapping = &self.mappings[i];
        let now = Self::inputs_now(mapping, &mapping.bindings[j], remaps);
        let mut seen = BTreeSet::new();
        now.iter().flatten().any(|input| !seen.insert(input))
    }

    /// Takes these remaps. Returns the slots whose input changed.
    fn replace(&mut self, remaps: Remaps) -> Vec<Slot> {
        let slots: BTreeSet<&Slot> = self.remaps.keys().chain(remaps.keys()).collect();
        let changed = slots
            .into_iter()
            .filter(|slot| self.remaps.get(*slot) != remaps.get(*slot))
            .cloned()
            .collect();
        self.remaps = remaps;
        changed
    }
}

/// Lists the action of a place once. One binding of it that the player may not change makes the
/// whole action so: a swap would refuse it.
fn add_conflict(conflicts: &mut Vec<Conflict>, place: &Place) {
    match conflicts.iter_mut().find(|c| c.action == place.slot.action) {
        Some(conflict) => conflict.is_rebindable &= place.rebindable,
        None => conflicts.push(Conflict {
            action: place.slot.action.clone(),
            is_rebindable: place.rebindable,
        }),
    }
}

fn slot(mapping: &Mapping, binding: &Binding, input: &DeviceInput) -> Slot {
    Slot {
        action_set: mapping.action_set.clone(),
        platform: mapping.platform.clone(),
        action: binding.action.clone(),
        authored: input.clone(),
    }
}
