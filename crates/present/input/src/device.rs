use serde::{Deserialize, Serialize};

/// A device family (§11.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Device {
    Keyboard,
    Mouse,
    Gamepad,
    Touch,
    Gyro,
    Custom,
}

impl Device {
    /// The family with this name in a document.
    #[must_use]
    pub fn of(name: &str) -> Option<Self> {
        Some(match name {
            "Keyboard" => Self::Keyboard,
            "Mouse" => Self::Mouse,
            "Gamepad" => Self::Gamepad,
            "Touch" => Self::Touch,
            "Gyro" => Self::Gyro,
            "Custom" => Self::Custom,
            _ => return None,
        })
    }

    /// The names that this family may use. Touch and Custom have no list.
    #[must_use]
    pub fn catalog(self) -> &'static [&'static str] {
        match self {
            Self::Keyboard => KEYS,
            Self::Mouse => MOUSE,
            Self::Gamepad => GAMEPAD,
            Self::Gyro => GYRO,
            Self::Touch | Self::Custom => &[],
        }
    }
}

/// One input of one device, such as `Key.W` of the keyboard.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInput {
    pub device: Device,
    pub input: String,
    /// Which hardware, when `device` is `Custom`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_device_name: Option<String>,
}

impl DeviceInput {
    #[must_use]
    pub fn new(device: Device, input: &str) -> Self {
        Self {
            device,
            input: input.to_owned(),
            custom_device_name: None,
        }
    }

    /// The input with this name, such as `Key.W` or `Gamepad.FaceBottom`. The family follows from the
    /// part before the first dot. Custom inputs have no such name.
    #[must_use]
    pub fn named(input: &str) -> Option<Self> {
        let device = match input.split('.').next()? {
            "Key" => Device::Keyboard,
            "Mouse" => Device::Mouse,
            "Gamepad" => Device::Gamepad,
            "Touch" => Device::Touch,
            "Gyro" => Device::Gyro,
            _ => return None,
        };
        Some(Self::new(device, input))
    }

    /// Whether a device has this input: a catalogued name, the touch notation, or any name for a
    /// custom device (§11.4).
    #[must_use]
    pub fn is_valid(&self) -> bool {
        match self.device {
            Device::Touch => is_touch(&self.input),
            Device::Custom => !self.input.is_empty(),
            device => device.catalog().contains(&self.input.as_str()),
        }
    }

    /// How many numbers the input gives: 2 for a stick or the whole mouse axis, 1 for the others. A
    /// remap keeps this count, or an `Axis2D` binding would lose a component.
    #[must_use]
    pub fn components(&self) -> u8 {
        let xr = self.custom_device_name.as_deref() == Some(XR);
        match (self.device, self.input.as_str()) {
            (Device::Mouse, "Mouse.Axis")
            | (Device::Gamepad, "Gamepad.LeftStick" | "Gamepad.RightStick") => 2,
            (Device::Custom, "XR.Left.Thumbstick" | "XR.Right.Thumbstick") if xr => 2,
            _ => 1,
        }
    }
}

impl DeviceInput {
    /// An input of an XR controller, such as `XR.Right.Trigger`: a `Custom` input of the device
    /// [`XR`]. UGAS has no family of its own for them yet. `None` if [`XR_INPUTS`] hasn't it.
    #[must_use]
    pub fn xr(input: &str) -> Option<Self> {
        XR_INPUTS.contains(&input).then(|| Self {
            device: Device::Custom,
            input: input.to_owned(),
            custom_device_name: Some(XR.to_owned()),
        })
    }

    /// Whether it gives a position that moves, such as a stick, the mouse or the gyro, rather than
    /// a button. A capture for a button ignores these, so a nudge of the mouse binds nothing.
    #[must_use]
    pub fn is_axis(&self) -> bool {
        let name = self.input.as_str();
        let stick = |prefix: &str| name.starts_with(prefix);
        match self.device {
            Device::Mouse => stick("Mouse.Axis"),
            Device::Gamepad => {
                stick("Gamepad.LeftStick") && !stick("Gamepad.LeftStickPress")
                    || stick("Gamepad.RightStick") && !stick("Gamepad.RightStickPress")
            }
            Device::Gyro => true,
            Device::Custom => name.contains("Thumbstick.") || name.ends_with(".Thumbstick"),
            Device::Keyboard | Device::Touch => false,
        }
    }

    /// The input that has this one as a component, such as `Gamepad.LeftStick` for
    /// `Gamepad.LeftStick.X`. `None` for one that is no component.
    #[must_use]
    pub fn whole(&self) -> Option<Self> {
        let whole = self
            .input
            .strip_suffix(".X")
            .or_else(|| self.input.strip_suffix(".Y"))?;
        let whole = Self {
            input: whole.to_owned(),
            ..self.clone()
        };
        (whole.is_valid() && whole.components() == 2).then_some(whole)
    }
}

/// The `customDeviceName` of XR controllers.
pub const XR: &str = "XR";

/// The inputs of the common XR controllers, the same on both hands: trigger, grip, the two face
/// buttons (A and B on the right of a Quest, X and Y on its left), the stick and its press, and
/// the menu button.
pub const XR_INPUTS: &[&str] = &[
    "XR.Left.Trigger",
    "XR.Left.Grip",
    "XR.Left.Primary",
    "XR.Left.Secondary",
    "XR.Left.Thumbstick",
    "XR.Left.Thumbstick.X",
    "XR.Left.Thumbstick.Y",
    "XR.Left.ThumbstickPress",
    "XR.Left.Menu",
    "XR.Right.Trigger",
    "XR.Right.Grip",
    "XR.Right.Primary",
    "XR.Right.Secondary",
    "XR.Right.Thumbstick",
    "XR.Right.Thumbstick.X",
    "XR.Right.Thumbstick.Y",
    "XR.Right.ThumbstickPress",
    "XR.Right.Menu",
];

/// `Touch.` and then words that each start with a capital letter, split by dots.
fn is_touch(input: &str) -> bool {
    let Some(rest) = input.strip_prefix("Touch.") else {
        return false;
    };
    rest.split('.').all(|word| {
        let mut chars = word.chars();
        chars.next().is_some_and(|c| c.is_ascii_uppercase())
            && chars.all(|c| c.is_ascii_alphanumeric())
    })
}

const KEYS: &[&str] = &[
    "Key.A",
    "Key.B",
    "Key.C",
    "Key.D",
    "Key.E",
    "Key.F",
    "Key.G",
    "Key.H",
    "Key.I",
    "Key.J",
    "Key.K",
    "Key.L",
    "Key.M",
    "Key.N",
    "Key.O",
    "Key.P",
    "Key.Q",
    "Key.R",
    "Key.S",
    "Key.T",
    "Key.U",
    "Key.V",
    "Key.W",
    "Key.X",
    "Key.Y",
    "Key.Z",
    "Key.0",
    "Key.1",
    "Key.2",
    "Key.3",
    "Key.4",
    "Key.5",
    "Key.6",
    "Key.7",
    "Key.8",
    "Key.9",
    "Key.F1",
    "Key.F2",
    "Key.F3",
    "Key.F4",
    "Key.F5",
    "Key.F6",
    "Key.F7",
    "Key.F8",
    "Key.F9",
    "Key.F10",
    "Key.F11",
    "Key.F12",
    "Key.Space",
    "Key.Enter",
    "Key.Escape",
    "Key.Tab",
    "Key.Backspace",
    "Key.Delete",
    "Key.Insert",
    "Key.Home",
    "Key.End",
    "Key.PageUp",
    "Key.PageDown",
    "Key.CapsLock",
    "Key.LeftShift",
    "Key.RightShift",
    "Key.LeftCtrl",
    "Key.RightCtrl",
    "Key.LeftAlt",
    "Key.RightAlt",
    "Key.LeftMeta",
    "Key.RightMeta",
    "Key.UpArrow",
    "Key.DownArrow",
    "Key.LeftArrow",
    "Key.RightArrow",
    "Key.Minus",
    "Key.Equals",
    "Key.LeftBracket",
    "Key.RightBracket",
    "Key.Backslash",
    "Key.Semicolon",
    "Key.Quote",
    "Key.Comma",
    "Key.Period",
    "Key.Slash",
    "Key.Backquote",
    "Key.Numpad0",
    "Key.Numpad1",
    "Key.Numpad2",
    "Key.Numpad3",
    "Key.Numpad4",
    "Key.Numpad5",
    "Key.Numpad6",
    "Key.Numpad7",
    "Key.Numpad8",
    "Key.Numpad9",
    "Key.NumpadAdd",
    "Key.NumpadSubtract",
    "Key.NumpadMultiply",
    "Key.NumpadDivide",
    "Key.NumpadDecimal",
    "Key.NumpadEnter",
];

const MOUSE: &[&str] = &[
    "Mouse.LeftButton",
    "Mouse.RightButton",
    "Mouse.MiddleButton",
    "Mouse.BackButton",
    "Mouse.ForwardButton",
    "Mouse.Axis",
    "Mouse.Axis.X",
    "Mouse.Axis.Y",
    "Mouse.Scroll",
];

const GAMEPAD: &[&str] = &[
    "Gamepad.FaceBottom",
    "Gamepad.FaceRight",
    "Gamepad.FaceLeft",
    "Gamepad.FaceTop",
    "Gamepad.LeftShoulder",
    "Gamepad.RightShoulder",
    "Gamepad.LeftTrigger",
    "Gamepad.RightTrigger",
    "Gamepad.LeftStick",
    "Gamepad.LeftStick.X",
    "Gamepad.LeftStick.Y",
    "Gamepad.RightStick",
    "Gamepad.RightStick.X",
    "Gamepad.RightStick.Y",
    "Gamepad.LeftStickPress",
    "Gamepad.RightStickPress",
    "Gamepad.DPad.Up",
    "Gamepad.DPad.Down",
    "Gamepad.DPad.Left",
    "Gamepad.DPad.Right",
    "Gamepad.Start",
    "Gamepad.Select",
];

const GYRO: &[&str] = &["Gyro.Pitch", "Gyro.Yaw", "Gyro.Roll"];

#[cfg(test)]
mod tests {
    use super::*;

    /// The names of an enum in the vendored schema.
    fn schema(definition: &str) -> Vec<String> {
        let text = include_str!("../../../../gates/ugas/schemas/input_mapping.json");
        let schema: serde_json::Value = serde_json::from_str(text).unwrap();
        let names = schema["$defs"][definition]["enum"].as_array().unwrap();
        names
            .iter()
            .map(|n| n.as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn the_catalog_is_the_one_of_the_schema() {
        for (device, definition) in [
            (Device::Keyboard, "KeyboardInput"),
            (Device::Mouse, "MouseInput"),
            (Device::Gamepad, "GamepadInput"),
            (Device::Gyro, "GyroInput"),
        ] {
            assert_eq!(device.catalog(), schema(definition), "{device:?}");
        }
    }

    #[test]
    fn an_input_is_valid_for_its_device_only() {
        assert!(DeviceInput::new(Device::Keyboard, "Key.W").is_valid());
        assert!(!DeviceInput::new(Device::Mouse, "Key.W").is_valid());
        assert!(!DeviceInput::new(Device::Keyboard, "Key.Ü").is_valid());
        assert!(DeviceInput::new(Device::Touch, "Touch.Button.Buy").is_valid());
        for wrong in [
            "Touch",
            "Touch.",
            "Touch.tap",
            "Touch.Tap.",
            "Touch.Ta-p",
            "Tap",
        ] {
            assert!(
                !DeviceInput::new(Device::Touch, wrong).is_valid(),
                "{wrong}"
            );
        }
        assert!(DeviceInput::new(Device::Custom, "Throttle").is_valid());
        assert!(!DeviceInput::new(Device::Custom, "").is_valid());
    }

    #[test]
    fn a_name_says_its_device() {
        let key = DeviceInput::named("Key.W").unwrap();
        assert_eq!(key, DeviceInput::new(Device::Keyboard, "Key.W"));
        for (name, device) in [
            ("Mouse.Scroll", Device::Mouse),
            ("Gamepad.Start", Device::Gamepad),
            ("Touch.Tap", Device::Touch),
            ("Gyro.Yaw", Device::Gyro),
        ] {
            assert_eq!(DeviceInput::named(name).unwrap().device, device);
        }
        assert_eq!(DeviceInput::named("Throttle"), None);
        assert_eq!(Device::of("Gyro"), Some(Device::Gyro));
        assert_eq!(Device::of("Pen"), None);
    }

    #[test]
    fn sticks_have_two_components() {
        let count = |name| DeviceInput::named(name).unwrap().components();
        assert_eq!(count("Gamepad.LeftStick"), 2);
        assert_eq!(count("Gamepad.RightStick"), 2);
        assert_eq!(count("Mouse.Axis"), 2);
        assert_eq!(count("Gamepad.LeftStick.X"), 1);
        assert_eq!(count("Mouse.Axis.Y"), 1);
        assert_eq!(count("Key.W"), 1);
        let custom = DeviceInput::new(Device::Custom, "Gamepad.LeftStick");
        assert_eq!(custom.components(), 1);
    }

    #[test]
    fn axes_and_their_wholes() {
        let named = |name| DeviceInput::named(name).unwrap();
        for axis in [
            "Mouse.Axis.X",
            "Gamepad.LeftStick",
            "Gamepad.RightStick.Y",
            "Gyro.Roll",
        ] {
            assert!(named(axis).is_axis(), "{axis}");
        }
        for button in [
            "Mouse.Scroll",
            "Gamepad.LeftStickPress",
            "Key.W",
            "Gamepad.LeftTrigger",
        ] {
            assert!(!named(button).is_axis(), "{button}");
        }
        assert_eq!(
            named("Gamepad.LeftStick.X").whole(),
            Some(named("Gamepad.LeftStick"))
        );
        assert_eq!(named("Mouse.Axis.Y").whole(), Some(named("Mouse.Axis")));
        assert_eq!(named("Key.X").whole(), None);
        let xr = |name| DeviceInput::xr(name).unwrap();
        assert!(xr("XR.Left.Thumbstick.X").is_axis());
        assert!(!xr("XR.Left.ThumbstickPress").is_axis());
        assert_eq!(xr("XR.Left.Thumbstick").components(), 2);
        assert_eq!(
            xr("XR.Left.Thumbstick.Y").whole(),
            Some(xr("XR.Left.Thumbstick"))
        );
        assert!(xr("XR.Right.Menu").is_valid());
        assert_eq!(DeviceInput::xr("XR.Left.Wing"), None);
        let other = DeviceInput {
            custom_device_name: Some("Wheel".into()),
            ..xr("XR.Left.Thumbstick")
        };
        assert_eq!(other.components(), 1);
    }
}
