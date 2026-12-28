//! Which device inputs do which actions, and the keys that a player changed (UGAS §11.8).
//!
//! A [`Mapper`] holds the `InputMapping` documents of a game and the remaps of one local player
//! beside them. The documents never change, and the simulation never sees a remap: it gets the same
//! actions, whatever key does them. So a remap changes no state hash, and a replay plays the same
//! after a player changed keys.
//!
//! A [`Store`] keeps the remaps between two runs, in a file of the user or in the browser.

//!
//! For a controls menu, [`Controls`] lists the action sets, actions and slots with the inputs of
//! now, previews conflicts, rebinds, unbinds and resets, and lets the player tune the modifiers
//! that the documents allow. [`Capture`] listens for "press a key or button", and [`Look`] gives
//! the label and icon of an input for each gamepad and system. While the game runs, [`Router`]
//! turns device inputs into the values of actions, with the action sets that are on.

mod capture;
mod controls;
mod device;
mod documents;
mod mapper;
mod mapping;
mod prompt;
mod router;
mod store;

pub use capture::{Capture, Listen, PRESS, TIMEOUT};
pub use controls::{Controls, Row, SlotView, TuneRefusal};
pub use device::{Device, DeviceInput, XR, XR_INPUTS};
pub use documents::{Action, ActionSet, Documents, Modifier, Modify, ValueType};
pub use mapper::{Conflict, Mapper, Mode, Refusal, Remapped, Slot};
pub use mapping::{Binding, Inputs, Mapping, Side};
pub use prompt::{Look, Pad, Prompt, System};
pub use router::{Event, Router};
pub use store::Store;
