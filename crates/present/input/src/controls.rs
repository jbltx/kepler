//! The settings of the controls, the API that a controls menu built with the game UI uses.

use crate::{
    Action, ActionSet, Capture, Conflict, Device, DeviceInput, Documents, Mapper, Mode, Modifier,
    Modify, Refusal, Remapped, Side, Slot,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One action in a menu, with the slots of its bindings.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub action: Action,
    pub slots: Vec<SlotView>,
}

/// A slot of a binding, as a menu shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct SlotView {
    pub slot: Slot,
    /// The side of a composite, such as `Up` for W in WASD.
    pub side: Option<Side>,
    /// `None` if the player unbound it.
    pub input: Option<DeviceInput>,
    /// `false` for a binding that the documents keep as they are: a menu shows it greyed out.
    pub is_rebindable: bool,
}

/// Why a player can't tune a modifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TuneRefusal {
    /// No document has a modifier of this name.
    NoModifier,
    /// The documents don't let the player change it (`userConfigurable` isn't `true`).
    NotConfigurable,
    /// Another kind of modifier, or a number out of its range, such as a dead zone above 1.
    OutOfRange,
}

impl std::fmt::Display for TuneRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoModifier => "no modifier has this name",
            Self::NotConfigurable => "the game doesn't let the player change this modifier",
            Self::OutOfRange => "these values don't fit this modifier",
        })
    }
}

impl std::error::Error for TuneRefusal {}

/// The controls of one local player: the action sets, actions and mappings of the game, with the
/// player's remaps, unbound slots and tuned modifiers beside them.
///
/// A menu lists [`rows`](Self::rows), [`preview`](Self::preview)s a change for conflicts,
/// [`capture`](Self::capture)s the next input and [`rebind`](Self::rebind)s with it. None of it
/// reaches the simulation: it gets the same actions from other inputs, so no state hash changes.
#[derive(Clone, Debug)]
pub struct Controls {
    sets: Vec<ActionSet>,
    actions: BTreeMap<String, Action>,
    modifiers: BTreeMap<String, Modifier>,
    mapper: Mapper,
    tuning: BTreeMap<String, Modify>,
    devices: Vec<Device>,
    reserved: Vec<DeviceInput>,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    tuning: BTreeMap<String, Modify>,
}

impl Controls {
    /// The controls of a game on a platform such as `PC`. The player may use the devices that the
    /// mappings of this platform name, and the game reserves Escape and the Start button of a
    /// gamepad for its own menu.
    #[must_use]
    pub fn new(documents: Documents, platform: Option<&str>) -> Self {
        let mapper = Mapper::new(documents.mappings, platform);
        let mut devices: Vec<Device> = vec![];
        for mapping in mapper.authored() {
            if mapping.platform.is_some() && mapping.platform.as_deref() != platform {
                continue;
            }
            for binding in &mapping.bindings {
                for input in binding.inputs.iter() {
                    if !devices.contains(&input.device) {
                        devices.push(input.device);
                    }
                }
            }
        }
        devices.sort();
        let reserved = ["Key.Escape", "Gamepad.Start"];
        Self {
            sets: documents.sets,
            actions: documents.actions,
            modifiers: documents.modifiers,
            mapper,
            tuning: BTreeMap::new(),
            devices,
            reserved: reserved
                .iter()
                .filter_map(|n| DeviceInput::named(n))
                .collect(),
        }
    }

    /// The devices that the player may bind, in place of those of the mappings: the ones that this
    /// platform allows, such as no keyboard on a console.
    pub fn allow_devices(&mut self, devices: &[Device]) {
        self.devices = devices.to_vec();
    }

    /// The devices that the player may bind.
    #[must_use]
    pub fn devices(&self) -> &[Device] {
        &self.devices
    }

    /// The inputs that the game keeps for itself, in place of Escape and Start. A capture cancels
    /// with them, and a rebind refuses them.
    pub fn reserve(&mut self, inputs: &[DeviceInput]) {
        self.reserved = inputs.to_vec();
    }

    #[must_use]
    pub fn reserved(&self) -> &[DeviceInput] {
        &self.reserved
    }

    /// The action sets, in the order of the documents.
    #[must_use]
    pub fn action_sets(&self) -> &[ActionSet] {
        &self.sets
    }

    /// An action set by name.
    #[must_use]
    pub fn action_set(&self, name: &str) -> Option<&ActionSet> {
        self.sets.iter().find(|set| set.name == name)
    }

    /// An action by name: its document, or the defaults of the schema.
    #[must_use]
    pub fn action(&self, name: &str) -> Action {
        self.actions
            .get(name)
            .cloned()
            .unwrap_or_else(|| Action::named(name))
    }

    /// The remaps of the player, beside the documents.
    #[must_use]
    pub fn mapper(&self) -> &Mapper {
        &self.mapper
    }

    /// The actions of a set in its order, each with the slots of its bindings on this platform.
    #[must_use]
    pub fn rows(&self, action_set: &str) -> Vec<Row> {
        let Some(set) = self.action_set(action_set) else {
            return vec![];
        };
        let row = |name: &String| {
            let sides = self.sides(action_set, name);
            let slots = self.mapper.slots(action_set, name).into_iter().zip(sides);
            let slots = slots.map(|((slot, is_rebindable), side)| SlotView {
                input: self.mapper.current(&slot).cloned(),
                slot,
                side,
                is_rebindable,
            });
            Row {
                action: self.action(name),
                slots: slots.collect(),
            }
        };
        set.actions.iter().map(row).collect()
    }

    /// The side of each slot of an action, in the order of [`Mapper::slots`].
    fn sides(&self, action_set: &str, action: &str) -> Vec<Option<Side>> {
        let platform = self.mapper.platform();
        let mappings = self.mapper.authored().iter().filter(|m| {
            m.action_set == action_set
                && (m.platform.is_none() || m.platform.as_deref() == platform)
        });
        let bindings = mappings.flat_map(|m| &m.bindings);
        let bindings = bindings.filter(|b| b.action == action);
        bindings.flat_map(|b| b.inputs.sides()).collect()
    }

    /// What [`rebind`](Self::rebind) in `Report` mode would say, without a change: the other
    /// actions that have `new` too.
    ///
    /// # Errors
    /// The [`Refusal`] that the rebind would give.
    pub fn preview(&self, slot: &Slot, new: &DeviceInput) -> Result<Vec<Conflict>, Refusal> {
        let mut other = self.clone();
        other
            .rebind(slot, new, Mode::Report)
            .map(|done| done.conflicts)
    }

    /// Puts `new` in a slot, and in every other slot of the action with the same input, as
    /// [`Mapper::rebind_slot`] does. A refused call changes nothing.
    ///
    /// # Errors
    /// [`Refusal::Reserved`] for an input the game keeps, [`Refusal::DeviceNotAllowed`] for a
    /// device this platform doesn't allow, and else as [`Mapper::rebind_slot`].
    pub fn rebind(
        &mut self,
        slot: &Slot,
        new: &DeviceInput,
        mode: Mode,
    ) -> Result<Remapped, Refusal> {
        if !new.is_valid() {
            return Err(Refusal::InvalidInput);
        }
        if self.reserved.contains(new) {
            return Err(Refusal::Reserved);
        }
        if !self.devices.contains(&new.device) {
            return Err(Refusal::DeviceNotAllowed);
        }
        self.mapper.rebind_slot(slot, new, mode)
    }

    /// Takes the input of a slot away. Returns the slots that changed.
    ///
    /// # Errors
    /// As [`Mapper::unbind`].
    pub fn unbind(&mut self, slot: &Slot) -> Result<Vec<Slot>, Refusal> {
        self.mapper.unbind(slot)
    }

    /// The inputs of the documents again for one action. Returns the slots that changed.
    pub fn reset_action(&mut self, action_set: &str, action: &str) -> Vec<Slot> {
        self.mapper.reset_action(action_set, action)
    }

    /// The inputs of the documents again for a set. Returns the slots that changed.
    pub fn reset_set(&mut self, action_set: &str) -> Vec<Slot> {
        self.mapper.reset_to_defaults(action_set)
    }

    /// Everything as the documents have it: inputs and modifiers. Returns the slots that changed.
    pub fn reset_all(&mut self) -> Vec<Slot> {
        self.tuning.clear();
        self.mapper.reset_all()
    }

    /// The other actions of the set that share an input with this one now.
    #[must_use]
    pub fn conflicts(&self, action_set: &str, action: &str) -> Vec<Conflict> {
        self.mapper.conflicts(action_set, action)
    }

    /// Listens for an input to put in a slot: one of the slot's device, if the platform allows it,
    /// of the same kind. The reserved inputs cancel it.
    #[must_use]
    pub fn capture(&self, slot: &Slot) -> Capture {
        let device = slot.authored.device;
        let devices: Vec<Device> = self
            .devices
            .iter()
            .copied()
            .filter(|d| *d == device)
            .collect();
        Capture::new(&devices, &slot.authored).cancel_with(&self.reserved)
    }

    /// The modifiers that the player may tune, such as a dead zone or the mouse sensitivity.
    pub fn tunables(&self) -> impl Iterator<Item = &Modifier> {
        self.modifiers.values().filter(|m| m.user_configurable)
    }

    /// What a modifier does now: the player's values, or those of its document.
    #[must_use]
    pub fn modifier(&self, name: &str) -> Option<Modify> {
        let authored = self.modifiers.get(name)?;
        Some(self.tuning.get(name).copied().unwrap_or(authored.modify))
    }

    /// The player's values for a modifier that the documents let them change.
    ///
    /// # Errors
    /// The [`TuneRefusal`] that applies. A refused call changes nothing.
    pub fn tune(&mut self, name: &str, values: Modify) -> Result<(), TuneRefusal> {
        let modifier = self.modifiers.get(name).ok_or(TuneRefusal::NoModifier)?;
        if !modifier.user_configurable {
            return Err(TuneRefusal::NotConfigurable);
        }
        if !values.fits(&modifier.modify) {
            return Err(TuneRefusal::OutOfRange);
        }
        if values == modifier.modify {
            self.tuning.remove(name);
        } else {
            self.tuning.insert(name.to_owned(), values);
        }
        Ok(())
    }

    /// The values of the documents again for a modifier.
    pub fn reset_tuning(&mut self, name: &str) {
        self.tuning.remove(name);
    }

    /// The remaps and tuned modifiers, as a text for the player's settings. Never in the save of a
    /// game: they belong to the player (§14).
    #[must_use]
    pub fn save(&self) -> String {
        let remaps = self.mapper.save_mappings();
        let mut text: serde_json::Value =
            serde_json::from_str(&remaps).expect("the mapper writes JSON");
        if !self.tuning.is_empty() {
            let tuning = serde_json::to_value(&self.tuning).expect("a modifier is always JSON");
            text["tuning"] = tuning;
        }
        serde_json::to_string_pretty(&text).expect("JSON stays JSON")
    }

    /// Takes the settings of [`save`](Self::save) in place of those of now. What doesn't fit the
    /// documents any more is dropped without a word, and so is a remap to an input that
    /// [`rebind`](Self::rebind) would refuse: a reserved one, or one of a device that the player
    /// may not bind. Returns the slots that changed.
    pub fn load(&mut self, text: &str) -> Vec<Slot> {
        let saved: Saved = serde_json::from_str(text).unwrap_or(Saved {
            tuning: BTreeMap::new(),
        });
        self.tuning.clear();
        for (name, values) in saved.tuning {
            let _ = self.tune(&name, values);
        }
        let mut text: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
        if let Some(remaps) = text.get_mut("remaps").and_then(|r| r.as_array_mut()) {
            // A hand-edited file must not bind what the menu refuses, such as Escape.
            remaps.retain(|remap| {
                let input = remap.get("input").cloned().unwrap_or_default();
                match serde_json::from_value::<Option<DeviceInput>>(input) {
                    Ok(Some(input)) => {
                        !self.reserved.contains(&input) && self.devices.contains(&input.device)
                    }
                    Ok(None) | Err(_) => true,
                }
            });
        }
        self.mapper.load_mappings(&text.to_string())
    }
}
