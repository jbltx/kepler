//! What a menu or a hint shows for an input, such as "Press A" or "Press Space".

use crate::{Device, DeviceInput};

/// The face of a gamepad. The inputs are named by place (`Gamepad.FaceBottom`), and each maker
/// prints something else there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pad {
    #[default]
    Xbox,
    PlayStation,
    Nintendo,
    /// Shapes and places only, for a pad that nobody knows.
    Generic,
}

/// The names of the keys that each system prints otherwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum System {
    #[default]
    Windows,
    Mac,
    Linux,
}

/// How a player's devices look, for the prompts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub pad: Pad,
    pub system: System,
}

impl Look {
    /// A guess from a UGAS platform, such as `PC` or `Console`, until the game knows the pad.
    #[must_use]
    pub fn for_platform(platform: Option<&str>) -> Self {
        let pad = match platform {
            Some("Console" | "Mobile" | "VR") => Pad::Generic,
            _ => Pad::Xbox,
        };
        Self {
            pad,
            system: System::default(),
        }
    }
}

/// What to show for an input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    /// Words for a text, such as `A`, `Cross`, `Space` or `Left Click`.
    pub label: String,
    /// The name of a picture, such as `gamepad/xbox/face-bottom` or `keyboard/space`. A game draws
    /// its own pictures and finds them by this name. It never depends on the language.
    pub icon: String,
}

impl Look {
    /// The prompt of an input.
    #[must_use]
    pub fn prompt(&self, input: &DeviceInput) -> Prompt {
        let name = input.input.as_str();
        let rest = name.split_once('.').map_or(name, |(_, rest)| rest);
        let (label, icon) = match input.device {
            Device::Keyboard => (self.key(rest), format!("keyboard/{}", kebab(rest))),
            Device::Mouse => (mouse(rest), format!("mouse/{}", kebab(rest))),
            Device::Gamepad => (
                self.button(rest),
                format!("gamepad/{}/{}", pad_name(self.pad), kebab(rest)),
            ),
            Device::Touch => (words(rest), format!("touch/{}", kebab(rest))),
            Device::Gyro => (
                format!("Tilt {}", words(rest)),
                format!("gyro/{}", kebab(rest)),
            ),
            Device::Custom => {
                let device = input.custom_device_name.as_deref().unwrap_or("custom");
                let rest = if device == crate::XR { rest } else { name };
                (words(rest), format!("{}/{}", kebab(device), kebab(rest)))
            }
        };
        Prompt { label, icon }
    }

    fn key(&self, key: &str) -> String {
        let meta = match self.system {
            System::Windows => "Windows",
            System::Mac => "Command",
            System::Linux => "Super",
        };
        let alt = if self.system == System::Mac {
            "Option"
        } else {
            "Alt"
        };
        let side = |rest: &str, name: &str| {
            let side = if rest.starts_with("Left") {
                "Left"
            } else {
                "Right"
            };
            format!("{side} {name}")
        };
        match key {
            "LeftMeta" | "RightMeta" => side(key, meta),
            "LeftAlt" | "RightAlt" => side(key, alt),
            "LeftCtrl" | "RightCtrl" => side(key, "Ctrl"),
            "UpArrow" => "Up".into(),
            "DownArrow" => "Down".into(),
            "LeftArrow" => "Left".into(),
            "RightArrow" => "Right".into(),
            "Minus" => "-".into(),
            "Equals" => "=".into(),
            "LeftBracket" => "[".into(),
            "RightBracket" => "]".into(),
            "Backslash" => "\\".into(),
            "Semicolon" => ";".into(),
            "Quote" => "'".into(),
            "Comma" => ",".into(),
            "Period" => ".".into(),
            "Slash" => "/".into(),
            "Backquote" => "`".into(),
            "Escape" => "Esc".into(),
            key => match key.strip_prefix("Numpad") {
                Some(rest) => format!("Num {}", numpad(rest)),
                None => words(key),
            },
        }
    }

    fn button(&self, button: &str) -> String {
        let face = |xbox: &str, playstation: &str, nintendo: &str, generic: &str| {
            match self.pad {
                Pad::Xbox => xbox,
                Pad::PlayStation => playstation,
                Pad::Nintendo => nintendo,
                Pad::Generic => generic,
            }
            .to_owned()
        };
        match button {
            // Nintendo puts A on the right and B at the bottom.
            "FaceBottom" => face("A", "Cross", "B", "Bottom Button"),
            "FaceRight" => face("B", "Circle", "A", "Right Button"),
            "FaceLeft" => face("X", "Square", "Y", "Left Button"),
            "FaceTop" => face("Y", "Triangle", "X", "Top Button"),
            "LeftShoulder" => face("LB", "L1", "L", "Left Shoulder"),
            "RightShoulder" => face("RB", "R1", "R", "Right Shoulder"),
            "LeftTrigger" => face("LT", "L2", "ZL", "Left Trigger"),
            "RightTrigger" => face("RT", "R2", "ZR", "Right Trigger"),
            "LeftStickPress" => face("LS", "L3", "Left Stick Press", "Left Stick Press"),
            "RightStickPress" => face("RS", "R3", "Right Stick Press", "Right Stick Press"),
            "Start" => face("Menu", "Options", "+", "Start"),
            "Select" => face("View", "Create", "-", "Select"),
            other => words(other),
        }
    }
}

fn mouse(button: &str) -> String {
    match button {
        "LeftButton" => "Left Click".into(),
        "RightButton" => "Right Click".into(),
        "MiddleButton" => "Middle Click".into(),
        "Axis" => "Mouse".into(),
        "Axis.X" => "Mouse Left/Right".into(),
        "Axis.Y" => "Mouse Up/Down".into(),
        "Scroll" => "Wheel".into(),
        other => format!("Mouse {}", words(other)),
    }
}

fn numpad(rest: &str) -> String {
    match rest {
        "Add" => "+".into(),
        "Subtract" => "-".into(),
        "Multiply" => "*".into(),
        "Divide" => "/".into(),
        "Decimal" => ".".into(),
        other => other.into(),
    }
}

fn pad_name(pad: Pad) -> &'static str {
    match pad {
        Pad::Xbox => "xbox",
        Pad::PlayStation => "playstation",
        Pad::Nintendo => "nintendo",
        Pad::Generic => "generic",
    }
}

/// `DPad.Up` as `DPad Up`, `LeftShift` as `Left Shift`: a space before each capital that follows
/// a small letter, and in place of each dot.
fn words(name: &str) -> String {
    let mut words = String::new();
    let mut last: Option<char> = None;
    for c in name.chars() {
        if c == '.' {
            words.push(' ');
            last = None;
            continue;
        }
        if c.is_ascii_uppercase() && last.is_some_and(|l| l.is_ascii_lowercase()) {
            words.push(' ');
        }
        words.push(c);
        last = Some(c);
    }
    words
}

/// `LeftShift` as `left-shift`, `DPad.Up` as `dpad-up`.
fn kebab(name: &str) -> String {
    let mut kebab = String::new();
    let mut last: Option<char> = None;
    for c in name.chars() {
        if c == '.' || c == ' ' {
            kebab.push('-');
            last = None;
            continue;
        }
        if c.is_ascii_uppercase() && last.is_some_and(|l| l.is_ascii_lowercase()) {
            kebab.push('-');
        }
        kebab.push(c.to_ascii_lowercase());
        last = Some(c);
    }
    kebab
}
