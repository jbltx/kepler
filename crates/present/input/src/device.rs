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
        match (self.device, self.input.as_str()) {
            (Device::Mouse, "Mouse.Axis")
            | (Device::Gamepad, "Gamepad.LeftStick" | "Gamepad.RightStick") => 2,
            _ => 1,
        }
    }
}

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
}
