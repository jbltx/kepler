use crate::{Binding, DeviceInput, Mapping};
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
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidInput => "no device has this input",
            Self::NoMatch => "no binding of the action that can change has this input",
            Self::ComponentMismatch => "the new input has another number of components",
            Self::SwapNotRebindable => "the other action can't give up this input",
            Self::DuplicateInput => "a binding would have the same input twice",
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
    remaps: BTreeMap<Slot, DeviceInput>,
}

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
    input: DeviceInput,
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

    /// The input of a slot now: the remap of the player, or the one of the document.
    #[must_use]
    pub fn current<'a>(&'a self, slot: &'a Slot) -> &'a DeviceInput {
        self.remaps.get(slot).unwrap_or(&slot.authored)
    }

    /// The remaps of the player, each with its slot.
    pub fn remaps(&self) -> impl Iterator<Item = (&Slot, &DeviceInput)> {
        self.remaps.iter()
    }

    /// The bindings of an action that apply on this platform, with the inputs of now. Also those that
    /// the player may not change: a settings screen leaves them out.
    #[must_use]
    pub fn bindings_for_action(&self, action_set: &str, action: &str) -> Vec<Binding> {
        let mappings = self.mappings.iter().filter(|m| self.applies(m, action_set));
        let bindings = mappings.flat_map(|m| m.bindings.iter().map(move |b| (m, b)));
        let bindings = bindings.filter(|(_, b)| b.action == action);
        bindings
            .map(|(m, b)| self.now(m, b, &self.remaps))
            .collect()
    }

    /// All mappings, with the inputs of now.
    #[must_use]
    pub fn mappings(&self) -> Vec<Mapping> {
        let now = |m: &Mapping| Mapping {
            bindings: m
                .bindings
                .iter()
                .map(|b| self.now(m, b, &self.remaps))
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
        let holds = |p: &&Place, input| p.rebindable && self.current(&p.slot) == input;
        let matches: Vec<&Place> = places
            .iter()
            .filter(|p| p.slot.action == action && holds(p, old))
            .collect();
        if matches.is_empty() {
            return Err(Refusal::NoMatch);
        }
        if new.components() != old.components() {
            return Err(Refusal::ComponentMismatch);
        }
        if new == old {
            return Ok(Remapped::default());
        }
        let others: Vec<&Place> = places
            .iter()
            .filter(|p| p.slot.action != action && self.now_of(p) == new)
            .collect();
        if mode == Mode::Swap && others.iter().any(|p| !p.rebindable) {
            return Err(Refusal::SwapNotRebindable);
        }

        let mut remaps = self.remaps.clone();
        let mut set = |slot: &Slot, input: &DeviceInput| {
            if *input == slot.authored {
                remaps.remove(slot);
            } else {
                remaps.insert(slot.clone(), input.clone());
            }
        };
        for place in &matches {
            set(&place.slot, new);
        }
        let mut conflicts = vec![];
        for place in &others {
            if mode == Mode::Swap {
                set(&place.slot, old);
            } else if !conflicts
                .iter()
                .any(|c: &Conflict| c.action == place.slot.action)
            {
                conflicts.push(Conflict {
                    action: place.slot.action.clone(),
                    is_rebindable: place.rebindable,
                });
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
            if !input.is_valid() || input.components() != slot.authored.components() {
                continue;
            }
            if input == slot.authored || remaps.contains_key(&slot) {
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
    fn now_of<'a>(&'a self, place: &'a Place) -> &'a DeviceInput {
        if place.rebindable {
            self.current(&place.slot)
        } else {
            &place.slot.authored
        }
    }

    /// A binding with the inputs that these remaps give it.
    fn now(
        &self,
        mapping: &Mapping,
        binding: &Binding,
        remaps: &BTreeMap<Slot, DeviceInput>,
    ) -> Binding {
        let mut now = binding.clone();
        if binding.is_rebindable {
            for input in now.inputs.iter_mut() {
                let slot = slot(mapping, binding, input);
                if let Some(remap) = remaps.get(&slot) {
                    *input = remap.clone();
                }
            }
        }
        now
    }

    fn has_twice(&self, (i, j): (usize, usize), remaps: &BTreeMap<Slot, DeviceInput>) -> bool {
        let mapping = &self.mappings[i];
        let now = self.now(mapping, &mapping.bindings[j], remaps);
        let mut seen = BTreeSet::new();
        now.inputs.iter().any(|input| !seen.insert(input))
    }

    /// Takes these remaps. Returns the slots whose input changed.
    fn replace(&mut self, remaps: BTreeMap<Slot, DeviceInput>) -> Vec<Slot> {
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

fn slot(mapping: &Mapping, binding: &Binding, input: &DeviceInput) -> Slot {
    Slot {
        action_set: mapping.action_set.clone(),
        platform: mapping.platform.clone(),
        action: binding.action.clone(),
        authored: input.clone(),
    }
}
