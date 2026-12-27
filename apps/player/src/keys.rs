use winit::{event::MouseButton, keyboard::KeyCode};

/// The name that UGAS has for a key, by its place on the keyboard. So W, A, S and D are next to each
/// other on every keyboard, whatever is printed on them.
pub fn key(code: KeyCode) -> String {
    let code = format!("{code:?}");
    let name = match code.as_str() {
        "ShiftLeft" => "LeftShift",
        "ShiftRight" => "RightShift",
        "ControlLeft" => "LeftCtrl",
        "ControlRight" => "RightCtrl",
        "AltLeft" => "LeftAlt",
        "AltRight" => "RightAlt",
        "SuperLeft" => "LeftMeta",
        "SuperRight" => "RightMeta",
        "ArrowUp" => "UpArrow",
        "ArrowDown" => "DownArrow",
        "ArrowLeft" => "LeftArrow",
        "ArrowRight" => "RightArrow",
        "BracketLeft" => "LeftBracket",
        "BracketRight" => "RightBracket",
        "Equal" => "Equals",
        // The others have the same name, but `KeyW` and `Digit1`.
        code => code
            .strip_prefix("Key")
            .or_else(|| code.strip_prefix("Digit"))
            .unwrap_or(code),
    };
    format!("Key.{name}")
}

pub fn button(button: MouseButton) -> Option<&'static str> {
    Some(match button {
        MouseButton::Left => "Mouse.LeftButton",
        MouseButton::Right => "Mouse.RightButton",
        MouseButton::Middle => "Mouse.MiddleButton",
        MouseButton::Back => "Mouse.BackButton",
        MouseButton::Forward => "Mouse.ForwardButton",
        MouseButton::Other(_) => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use KeyCode as K;
    use std::collections::BTreeSet;

    const CODES: [KeyCode; 98] = [
        K::KeyA,
        K::KeyB,
        K::KeyC,
        K::KeyD,
        K::KeyE,
        K::KeyF,
        K::KeyG,
        K::KeyH,
        K::KeyI,
        K::KeyJ,
        K::KeyK,
        K::KeyL,
        K::KeyM,
        K::KeyN,
        K::KeyO,
        K::KeyP,
        K::KeyQ,
        K::KeyR,
        K::KeyS,
        K::KeyT,
        K::KeyU,
        K::KeyV,
        K::KeyW,
        K::KeyX,
        K::KeyY,
        K::KeyZ,
        K::Digit0,
        K::Digit1,
        K::Digit2,
        K::Digit3,
        K::Digit4,
        K::Digit5,
        K::Digit6,
        K::Digit7,
        K::Digit8,
        K::Digit9,
        K::F1,
        K::F2,
        K::F3,
        K::F4,
        K::F5,
        K::F6,
        K::F7,
        K::F8,
        K::F9,
        K::F10,
        K::F11,
        K::F12,
        K::Space,
        K::Enter,
        K::Escape,
        K::Tab,
        K::Backspace,
        K::Delete,
        K::Insert,
        K::Home,
        K::End,
        K::PageUp,
        K::PageDown,
        K::CapsLock,
        K::ShiftLeft,
        K::ShiftRight,
        K::ControlLeft,
        K::ControlRight,
        K::AltLeft,
        K::AltRight,
        K::SuperLeft,
        K::SuperRight,
        K::ArrowUp,
        K::ArrowDown,
        K::ArrowLeft,
        K::ArrowRight,
        K::Minus,
        K::Equal,
        K::BracketLeft,
        K::BracketRight,
        K::Backslash,
        K::Semicolon,
        K::Quote,
        K::Comma,
        K::Period,
        K::Slash,
        K::Backquote,
        K::Numpad0,
        K::Numpad1,
        K::Numpad2,
        K::Numpad3,
        K::Numpad4,
        K::Numpad5,
        K::Numpad6,
        K::Numpad7,
        K::Numpad8,
        K::Numpad9,
        K::NumpadAdd,
        K::NumpadSubtract,
        K::NumpadMultiply,
        K::NumpadDivide,
        K::NumpadDecimal,
    ];

    /// All words in the schema that start like this.
    fn schema(start: &str) -> BTreeSet<String> {
        let text = include_str!("../../../gates/ugas/schemas/input_mapping.json");
        let words = text.split('"').filter(|word| word.starts_with(start));
        words.map(str::to_owned).collect()
    }

    #[test]
    fn every_key_of_ugas_has_its_name() {
        let mut names: BTreeSet<_> = CODES.into_iter().map(key).collect();
        names.insert(key(K::NumpadEnter));
        assert_eq!(names, schema("Key."));
    }

    #[test]
    fn every_button_of_ugas_has_its_name() {
        use MouseButton as M;
        for name in [M::Left, M::Right, M::Middle, M::Back, M::Forward].map(button) {
            assert!(schema("Mouse.").contains(name.unwrap()), "{name:?}");
        }
        assert_eq!(button(M::Other(9)), None);
    }
}
