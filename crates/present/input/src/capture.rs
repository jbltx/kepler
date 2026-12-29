//! "Press a key or button": a settings menu listens for the next input of the player.

use crate::{Device, DeviceInput};
use std::collections::BTreeSet;

/// How far an analog input must go to count, such as a stick pushed half way.
pub const PRESS: f32 = 0.5;

/// How long a capture waits, in seconds, unless [`Capture::timeout`] says otherwise.
pub const TIMEOUT: f32 = 5.0;

/// Where a capture is.
#[derive(Clone, Debug, PartialEq)]
pub enum Listen {
    Waiting,
    /// The input that the player pressed. The capture is over.
    Got(DeviceInput),
    /// The player pressed an input that cancels, or the menu called [`Capture::cancel`].
    Cancelled,
    /// Nothing came in time.
    TimedOut,
}

/// Listens for the next input of the chosen devices that may take a slot.
///
/// It ignores the inputs of other devices, those the game reserves, releases, analog inputs that
/// didn't go [`PRESS`] far, and inputs that were already down when it began until they go up. It
/// takes a button for a slot of a button and a stick or the mouse for a slot of an axis, with the
/// same number of components: so a nudge of the mouse binds nothing to Fire, and a stick moved
/// along X gives the whole stick to a slot of a stick.
///
/// Time comes from the caller, so a test needs no clock.
#[derive(Clone, Debug)]
pub struct Capture {
    devices: Vec<Device>,
    axis: bool,
    components: u8,
    reserved: Vec<DeviceInput>,
    cancel: Vec<DeviceInput>,
    timeout: f32,
    waited: f32,
    held: BTreeSet<DeviceInput>,
    state: Listen,
}

impl Capture {
    /// A capture of an input like `like` from one of `devices`.
    #[must_use]
    pub fn new(devices: &[Device], like: &DeviceInput) -> Self {
        Self {
            devices: devices.to_vec(),
            axis: like.is_axis(),
            components: like.components(),
            reserved: vec![],
            cancel: vec![],
            timeout: TIMEOUT,
            waited: 0.0,
            held: BTreeSet::new(),
            state: Listen::Waiting,
        }
    }

    /// Inputs that never bind, such as Escape for the menu of the game.
    #[must_use]
    pub fn reserve(mut self, inputs: &[DeviceInput]) -> Self {
        self.reserved.extend_from_slice(inputs);
        self
    }

    /// Inputs that end the capture without a binding. They are reserved too.
    #[must_use]
    pub fn cancel_with(mut self, inputs: &[DeviceInput]) -> Self {
        self.cancel.extend_from_slice(inputs);
        self
    }

    /// Seconds until it gives up. Zero or less waits forever.
    #[must_use]
    pub fn timeout(mut self, seconds: f32) -> Self {
        self.timeout = seconds;
        self
    }

    /// Inputs that are down now, such as the Enter that opened the capture: they count again only
    /// after they went up.
    #[must_use]
    pub fn held(mut self, inputs: &[DeviceInput]) -> Self {
        self.held.extend(inputs.iter().cloned());
        self
    }

    /// Where it is.
    #[must_use]
    pub fn state(&self) -> &Listen {
        &self.state
    }

    /// An input of the player: 1 or 0 for a button, from -1 to 1 for an axis. Returns where the
    /// capture is now. After it ended, it changes nothing.
    pub fn input(&mut self, input: &DeviceInput, value: f32) -> &Listen {
        if self.state != Listen::Waiting {
            return &self.state;
        }
        let down = value.abs() >= PRESS;
        if self.held.contains(input) {
            if value == 0.0 {
                self.held.remove(input);
            }
            return &self.state;
        }
        if !down {
            return &self.state;
        }
        if self.cancel.contains(input) {
            self.state = Listen::Cancelled;
            return &self.state;
        }
        if self.reserved.contains(input) || !self.devices.contains(&input.device) {
            return &self.state;
        }
        let input = if self.components == 2 {
            input.whole()
        } else {
            Some(input.clone())
        };
        let fits = |i: &DeviceInput| {
            i.is_valid() && i.is_axis() == self.axis && i.components() == self.components
        };
        // A whole stick is reserved even if only one of its axes moved.
        let free = |i: &DeviceInput| !self.reserved.contains(i) && !self.cancel.contains(i);
        if let Some(input) = input.filter(fits).filter(free) {
            self.state = Listen::Got(input);
        }
        &self.state
    }

    /// Time passed, in seconds.
    pub fn wait(&mut self, seconds: f32) -> &Listen {
        if self.state == Listen::Waiting {
            self.waited += seconds.max(0.0);
            if self.timeout > 0.0 && self.waited >= self.timeout {
                self.state = Listen::TimedOut;
            }
        }
        &self.state
    }

    /// The menu closed the capture.
    pub fn cancel(&mut self) -> &Listen {
        if self.state == Listen::Waiting {
            self.state = Listen::Cancelled;
        }
        &self.state
    }
}
