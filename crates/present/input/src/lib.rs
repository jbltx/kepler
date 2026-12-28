//! Which device inputs do which actions, and the keys that a player changed (UGAS §11.8).
//!
//! A [`Mapper`] holds the `InputMapping` documents of a game and the remaps of one local player
//! beside them. The documents never change, and the simulation never sees a remap: it gets the same
//! actions, whatever key does them. So a remap changes no state hash, and a replay plays the same
//! after a player changed keys.
//!
//! A [`Store`] keeps the remaps between two runs, in a file of the user or in the browser.

mod device;
mod mapper;
mod mapping;
mod store;

pub use device::{Device, DeviceInput};
pub use mapper::{Conflict, Mapper, Mode, Refusal, Remapped, Slot};
pub use mapping::{Binding, Inputs, Mapping, Side};
pub use store::Store;
