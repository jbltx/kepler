//! The API of a controls menu, and the action sets while the game runs, with the documents of the
//! vendored shooter genre and small ones of our own.

use kepler_content::{Document, Format, Kind, check_as};
use kepler_input::{
    Capture, Controls, Device, DeviceInput, Documents, Event, Listen, Look, Mode, Modify, Pad,
    Refusal, Router, Side, Slot, Store, System, TuneRefusal,
};

const GENRE: &str = "../../../gates/ugas/genres/shooter/entities";
const SHOOTER: [(Kind, &str); 5] = [
    (
        Kind::InputActionSet,
        include_str!("../../../../gates/ugas/genres/shooter/entities/input_action_set_onfoot.yaml"),
    ),
    (
        Kind::InputAction,
        include_str!("../../../../gates/ugas/genres/shooter/entities/input_actions.yaml"),
    ),
    (
        Kind::InputMapping,
        include_str!("../../../../gates/ugas/genres/shooter/entities/input_mapping_onfoot_pc.yaml"),
    ),
    (
        Kind::InputMapping,
        include_str!(
            "../../../../gates/ugas/genres/shooter/entities/input_mapping_onfoot_gamepad.yaml"
        ),
    ),
    (
        Kind::InputModifier,
        include_str!("../../../../gates/ugas/genres/shooter/entities/input_modifiers.yaml"),
    ),
];

/// A menu over the game, a dialogue that only takes Space, and a chord.
const OURS: [(Kind, &str); 4] = [
    (
        Kind::InputActionSet,
        "
name: Menu
actions: [Confirm, Back]
priority: 10
exclusive: true
---
name: Dialogue
actions: [Skip]
priority: 5
---
name: Editor
actions: [Save, Back]
",
    ),
    (
        Kind::InputAction,
        "
name: Confirm
valueType: Digital
---
name: Back
valueType: Digital
---
name: Skip
valueType: Digital
---
name: Save
valueType: Digital
",
    ),
    (
        Kind::InputMapping,
        "
actionSet: Menu
bindings:
  - action: Confirm
    inputs: [{ device: Keyboard, input: Key.Space }]
  - action: Back
    inputs: [{ device: Keyboard, input: Key.Escape }]
---
actionSet: Dialogue
bindings:
  - action: Skip
    inputs: [{ device: Keyboard, input: Key.Space }]
---
actionSet: Editor
bindings:
  - action: Save
    priority: 1
    inputs:
      - { device: Keyboard, input: Key.LeftCtrl }
      - { device: Keyboard, input: Key.S }
  - action: Back
    inputs: [{ device: Keyboard, input: Key.S }]
",
    ),
    (
        Kind::InputModifier,
        "
name: Unused
type: Custom
params: { calculatorClass: Unused }
",
    ),
];

fn documents(texts: &[(Kind, &str)]) -> Vec<Document> {
    let mut documents = vec![];
    for (kind, text) in texts {
        let report = check_as(*kind, GENRE, text, Format::Yaml);
        assert!(report.is_valid(), "{:?}", report.problems);
        documents.extend(report.documents);
    }
    documents
}

fn controls(platform: &str) -> Controls {
    let mut all = documents(&SHOOTER);
    all.extend(documents(&OURS));
    Controls::new(Documents::read(&all), Some(platform))
}

fn key(name: &str) -> DeviceInput {
    DeviceInput::named(name).unwrap()
}

/// The slot of an action that the documents give this input.
fn slot(controls: &Controls, set: &str, action: &str, authored: &str) -> Slot {
    let rows = controls.rows(set);
    let row = rows.iter().find(|r| r.action.name == action).unwrap();
    let view = row.slots.iter().find(|s| s.slot.authored.input == authored);
    view.unwrap().slot.clone()
}

/// The inputs of an action now, slot by slot, `-` for an unbound one.
fn inputs(controls: &Controls, set: &str, action: &str) -> Vec<String> {
    let rows = controls.rows(set);
    let row = rows.into_iter().find(|r| r.action.name == action).unwrap();
    let name =
        |s: &kepler_input::SlotView| s.input.as_ref().map_or("-".into(), |i| i.input.clone());
    row.slots.iter().map(name).collect()
}

#[test]
fn a_menu_lists_sets_actions_slots_and_devices() {
    let controls = controls("PC");
    let sets: Vec<_> = controls
        .action_sets()
        .iter()
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(sets, ["OnFoot", "Menu", "Dialogue", "Editor"]);
    let rows = controls.rows("OnFoot");
    let names: Vec<_> = rows.iter().map(|r| r.action.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Fire",
            "Aim",
            "Reload",
            "Move",
            "Look",
            "Jump",
            "Sprint",
            "Interact",
            "CycleWeapon"
        ]
    );
    let shown: Vec<_> = rows
        .iter()
        .map(|r| r.action.display_name.as_str())
        .collect();
    assert_eq!(shown[1], "Aim Down Sights");
    // Move is WASD on a PC: four slots, each with its side. The gamepad's stick doesn't apply.
    let walk = &rows[3];
    let sides: Vec<_> = walk.slots.iter().map(|s| s.side).collect();
    let up = Some(Side::Up);
    assert_eq!(
        sides,
        [up, Some(Side::Down), Some(Side::Left), Some(Side::Right)]
    );
    assert_eq!(
        inputs(&controls, "OnFoot", "Move"),
        ["Key.W", "Key.S", "Key.A", "Key.D"]
    );
    assert_eq!(controls.devices(), [Device::Keyboard, Device::Mouse]);
    let console = self::controls("Console");
    assert_eq!(console.devices(), [Device::Keyboard, Device::Gamepad]);
    assert_eq!(
        inputs(&console, "OnFoot", "Move"),
        ["Gamepad.LeftStick.X", "Gamepad.LeftStick.Y"]
    );
    let tunables: Vec<_> = controls.tunables().map(|m| m.name.as_str()).collect();
    assert_eq!(tunables, ["MouseSensitivity", "StickDeadzone"]);
}

#[test]
fn a_preview_says_the_conflicts_and_changes_nothing() {
    let mut controls = controls("PC");
    let reload = slot(&controls, "OnFoot", "Reload", "Key.R");
    let conflicts = controls.preview(&reload, &key("Key.Space")).unwrap();
    let names: Vec<_> = conflicts.iter().map(|c| c.action.as_str()).collect();
    assert_eq!(names, ["Jump"]);
    assert_eq!(inputs(&controls, "OnFoot", "Reload"), ["Key.R"]);
    assert_eq!(controls.mapper().remaps().count(), 0);
    assert_eq!(controls.preview(&reload, &key("Key.T")).unwrap(), []);

    let done = controls
        .rebind(&reload, &key("Key.Space"), Mode::Report)
        .unwrap();
    assert_eq!(done.conflicts, conflicts);
    assert_eq!(controls.conflicts("OnFoot", "Reload"), conflicts);
    assert_eq!(controls.conflicts("OnFoot", "Jump")[0].action, "Reload");
}

#[test]
fn a_rebind_refuses_reserved_inputs_and_devices_the_platform_forbids() {
    let mut controls = controls("PC");
    let jump = slot(&controls, "OnFoot", "Jump", "Key.Space");
    let refused = |controls: &mut Controls, new: &DeviceInput| {
        controls.rebind(&jump, new, Mode::Report).unwrap_err()
    };
    assert_eq!(
        refused(&mut controls, &key("Key.Escape")),
        Refusal::Reserved
    );
    assert_eq!(
        refused(&mut controls, &key("Gamepad.FaceBottom")),
        Refusal::DeviceNotAllowed
    );
    assert_eq!(
        refused(&mut controls, &key("Mouse.Axis")),
        Refusal::ComponentMismatch
    );
    controls.reserve(&[key("Key.F1")]);
    assert_eq!(refused(&mut controls, &key("Key.F1")), Refusal::Reserved);
    controls
        .rebind(&jump, &key("Key.Escape"), Mode::Report)
        .unwrap();
    controls.allow_devices(&[Device::Mouse]);
    let back = slot(&controls, "OnFoot", "Jump", "Key.Space");
    let refused = controls
        .rebind(&back, &key("Key.J"), Mode::Report)
        .unwrap_err();
    assert_eq!(refused, Refusal::DeviceNotAllowed);
    assert_eq!(inputs(&controls, "OnFoot", "Jump"), ["Key.Escape"]);
}

#[test]
fn loaded_settings_refuse_what_a_rebind_refuses() {
    // Settings written where Escape was free and the keyboard allowed, such as by hand.
    let mut free = controls("PC");
    free.reserve(&[]);
    let jump = slot(&free, "OnFoot", "Jump", "Key.Space");
    free.rebind(&jump, &key("Key.Escape"), Mode::Report)
        .unwrap();
    let fire = slot(&free, "OnFoot", "Fire", "Mouse.LeftButton");
    free.rebind(&fire, &key("Mouse.RightButton"), Mode::Report)
        .unwrap();
    let reload = slot(&free, "OnFoot", "Reload", "Key.R");
    free.rebind(&reload, &key("Key.J"), Mode::Report).unwrap();
    let text = free.save();

    let mut controls = controls("PC");
    controls.load(&text);
    assert_eq!(inputs(&controls, "OnFoot", "Jump"), ["Key.Space"]);
    assert_eq!(inputs(&controls, "OnFoot", "Reload"), ["Key.J"]);

    controls.allow_devices(&[Device::Mouse]);
    controls.load(&text);
    assert_eq!(inputs(&controls, "OnFoot", "Reload"), ["Key.R"]);
    assert_eq!(inputs(&controls, "OnFoot", "Fire")[0], "Mouse.RightButton");
}

#[test]
fn unbind_rebind_and_reset_one_action_or_all() {
    let mut controls = controls("PC");
    let w = slot(&controls, "OnFoot", "Move", "Key.W");
    let changed = controls.unbind(&w).unwrap();
    assert_eq!(changed, std::slice::from_ref(&w));
    assert_eq!(
        inputs(&controls, "OnFoot", "Move"),
        ["-", "Key.S", "Key.A", "Key.D"]
    );
    // A composite loses one side and keeps working.
    let walk = controls.mapper().bindings_for_action("OnFoot", "Move");
    assert_eq!(walk[0].inputs.iter().count(), 3);
    assert_eq!(controls.unbind(&w).unwrap(), []);

    // An unbound slot takes an input by itself.
    controls
        .rebind(&w, &key("Key.UpArrow"), Mode::Report)
        .unwrap();
    assert_eq!(
        inputs(&controls, "OnFoot", "Move"),
        ["Key.UpArrow", "Key.S", "Key.A", "Key.D"]
    );

    // An unbound chord or axis stops: half of it would do something else.
    let look = slot(&controls, "OnFoot", "Look", "Mouse.Axis.Y");
    controls.unbind(&look).unwrap();
    assert!(
        controls
            .mapper()
            .bindings_for_action("OnFoot", "Look")
            .is_empty()
    );

    // A swap onto an unbound slot leaves the other action without the input.
    controls
        .unbind(&slot(&controls, "OnFoot", "Jump", "Key.Space"))
        .unwrap();
    let jump = slot(&controls, "OnFoot", "Jump", "Key.Space");
    controls.rebind(&jump, &key("Key.E"), Mode::Swap).unwrap();
    assert_eq!(inputs(&controls, "OnFoot", "Interact"), ["-"]);
    assert_eq!(inputs(&controls, "OnFoot", "Jump"), ["Key.E"]);

    // Kept and read again, unbound slots too.
    let text = controls.save();
    let mut again = self::controls("PC");
    assert_eq!(again.load(&text).len(), 4);
    for action in ["Move", "Look", "Jump", "Interact"] {
        assert_eq!(
            inputs(&again, "OnFoot", action),
            inputs(&controls, "OnFoot", action)
        );
    }

    // One action back to the documents; the others keep theirs.
    let changed = controls.reset_action("OnFoot", "Move");
    assert_eq!(changed, std::slice::from_ref(&w));
    assert_eq!(
        inputs(&controls, "OnFoot", "Move"),
        ["Key.W", "Key.S", "Key.A", "Key.D"]
    );
    assert_eq!(inputs(&controls, "OnFoot", "Jump"), ["Key.E"]);
    assert_eq!(controls.reset_set("Menu"), []);
    assert_eq!(controls.reset_all().len(), 3);
    assert_eq!(controls.mapper().remaps().count(), 0);
    assert_eq!(
        controls.unbind(&Slot {
            action: "Nothing".into(),
            ..w
        }),
        Err(Refusal::NoSlot)
    );
}

#[test]
fn a_capture_takes_the_next_input_that_fits() {
    let controls = controls("PC");
    let fire = slot(&controls, "OnFoot", "Fire", "Mouse.LeftButton");
    let enter = key("Key.Enter");
    let mut capture = controls.capture(&fire);
    // A nudge of the mouse, another device and the key that opened the menu bind nothing.
    capture = capture.held(std::slice::from_ref(&enter));
    assert_eq!(*capture.input(&key("Mouse.Axis.X"), 1.0), Listen::Waiting);
    assert_eq!(*capture.input(&key("Key.F"), 1.0), Listen::Waiting);
    assert_eq!(
        *capture.input(&key("Mouse.RightButton"), 0.0),
        Listen::Waiting
    );
    let got = capture.input(&key("Mouse.MiddleButton"), 1.0).clone();
    assert_eq!(got, Listen::Got(key("Mouse.MiddleButton")));
    // Once it has one, it stays.
    assert_eq!(*capture.input(&key("Mouse.RightButton"), 1.0), got);

    // A key that is down when it starts counts only after it went up.
    let jump = slot(&controls, "OnFoot", "Jump", "Key.Space");
    let mut capture = controls.capture(&jump).held(std::slice::from_ref(&enter));
    assert_eq!(*capture.input(&enter, 1.0), Listen::Waiting);
    assert_eq!(*capture.input(&enter, 0.0), Listen::Waiting);
    assert_eq!(*capture.input(&enter, 1.0), Listen::Got(enter.clone()));

    // Escape cancels, and so does the menu.
    let mut capture = controls.capture(&jump);
    assert_eq!(*capture.input(&key("Key.Escape"), 1.0), Listen::Cancelled);
    let mut capture = controls.capture(&jump);
    assert_eq!(*capture.cancel(), Listen::Cancelled);
    assert_eq!(*capture.input(&key("Key.J"), 1.0), Listen::Cancelled);

    // It waits five seconds, and no longer.
    let mut capture = controls.capture(&jump);
    assert_eq!(*capture.wait(4.9), Listen::Waiting);
    assert_eq!(*capture.wait(0.1), Listen::TimedOut);
    let mut forever = controls.capture(&jump).timeout(0.0);
    assert_eq!(*forever.wait(1.0e6), Listen::Waiting);
}

#[test]
fn a_capture_of_a_stick_takes_the_whole_stick_past_half_way() {
    let console = controls("Console");
    let walk = slot(&console, "OnFoot", "Move", "Gamepad.LeftStick.X");
    // One component of the stick: its own axis.
    let mut capture = console.capture(&walk);
    assert_eq!(
        *capture.input(&key("Gamepad.FaceBottom"), 1.0),
        Listen::Waiting
    );
    assert_eq!(
        *capture.input(&key("Gamepad.RightStick.Y"), -0.49),
        Listen::Waiting
    );
    let got = capture.input(&key("Gamepad.RightStick.Y"), -0.5).clone();
    assert_eq!(got, Listen::Got(key("Gamepad.RightStick.Y")));
    // The start button is the game's own, and cancels.
    let mut capture = console.capture(&walk);
    assert_eq!(
        *capture.input(&key("Gamepad.Start"), 1.0),
        Listen::Cancelled
    );

    // A slot of two components gets the whole stick.
    let stick = key("Gamepad.LeftStick");
    let mut capture = Capture::new(&[Device::Gamepad], &stick);
    let got = capture.input(&key("Gamepad.RightStick.X"), 0.9).clone();
    assert_eq!(got, Listen::Got(key("Gamepad.RightStick")));
    // A reserved stick stays so when only one of its axes moves, and doesn't cancel either.
    let right = [key("Gamepad.RightStick")];
    let mut capture = Capture::new(&[Device::Gamepad], &stick).reserve(&right);
    assert_eq!(
        *capture.input(&key("Gamepad.RightStick.X"), 0.9),
        Listen::Waiting
    );
    let mut capture = Capture::new(&[Device::Gamepad], &stick).cancel_with(&right);
    assert_eq!(
        *capture.input(&key("Gamepad.RightStick.Y"), 0.9),
        Listen::Waiting
    );
    // An XR stick as well.
    let xr = DeviceInput::xr("XR.Left.Thumbstick").unwrap();
    let mut capture = Capture::new(&[Device::Custom], &xr);
    let got = capture
        .input(&DeviceInput::xr("XR.Right.Thumbstick.Y").unwrap(), 1.0)
        .clone();
    assert_eq!(
        got,
        Listen::Got(DeviceInput::xr("XR.Right.Thumbstick").unwrap())
    );
}

fn press(router: &mut Router, name: &str, value: f32) {
    router.input(&key(name), value);
}

#[test]
fn wasd_is_a_2d_axis_and_the_stick_has_a_dead_zone() {
    let controls = controls("PC");
    let mut router = Router::new();
    router.enable("OnFoot");
    press(&mut router, "Key.W", 1.0);
    press(&mut router, "Key.D", 1.0);
    let events = router.update(&controls);
    assert_eq!(events, [Event::Changed("Move".into(), [1.0, 1.0, 0.0])]);
    press(&mut router, "Key.D", 0.0);
    press(&mut router, "Key.A", 1.0);
    router.update(&controls);
    assert_eq!(router.value("Move"), [-1.0, 1.0, 0.0]);
    press(&mut router, "Mouse.LeftButton", 1.0);
    assert_eq!(router.update(&controls), [Event::Started("Fire".into())]);
    router.release_all();
    let events = router.update(&controls);
    assert_eq!(
        events,
        [
            Event::Completed("Fire".into()),
            Event::Changed("Move".into(), [0.0; 3])
        ]
    );

    // The gamepad: a radial dead zone from 0.15 to 0.95.
    let console = self::controls("Console");
    let mut router = Router::new();
    router.enable("OnFoot");
    press(&mut router, "Gamepad.LeftStick.X", 0.1);
    router.update(&console);
    assert_eq!(router.value("Move"), [0.0; 3], "drift");
    press(&mut router, "Gamepad.LeftStick.X", 0.55);
    router.update(&console);
    let [x, y, _] = router.value("Move");
    assert!((x - 0.5).abs() < 1e-6 && y == 0.0, "{x} {y}");
    // A trigger counts at half way, as its TriggerThreshold says.
    press(&mut router, "Gamepad.RightTrigger", 0.4);
    router.update(&console);
    assert!(!router.is_on("Fire"));
    press(&mut router, "Gamepad.RightTrigger", 0.5);
    router.update(&console);
    assert!(router.is_on("Fire"));
}

#[test]
fn a_player_tunes_the_modifiers_that_the_documents_allow() {
    let mut controls = controls("PC");
    let mut router = Router::new();
    router.enable("OnFoot");
    press(&mut router, "Mouse.Axis.X", 0.25);
    press(&mut router, "Mouse.Axis.Y", -0.5);
    router.update(&controls);
    assert_eq!(router.value("Look"), [0.25, -0.5, 0.0]);

    let faster = Modify::Sensitivity {
        multiplier: [2.0, 3.0, 1.0],
    };
    controls.tune("MouseSensitivity", faster).unwrap();
    router.update(&controls);
    assert_eq!(router.value("Look"), [0.5, -1.5, 0.0]);

    let zone = Modify::DeadZone {
        inner: 0.5,
        outer: 0.4,
        radial: true,
    };
    assert_eq!(
        controls.tune("StickDeadzone", zone),
        Err(TuneRefusal::OutOfRange)
    );
    assert_eq!(
        controls.tune("MouseSensitivity", zone),
        Err(TuneRefusal::OutOfRange)
    );
    let threshold = Modify::TriggerThreshold { press: 0.1 };
    assert_eq!(
        controls.tune("TriggerThreshold", threshold),
        Err(TuneRefusal::NotConfigurable)
    );
    assert_eq!(
        controls.tune("Nothing", threshold),
        Err(TuneRefusal::NoModifier)
    );

    // The tuning is kept with the keys, and a reset forgets it.
    let text = controls.save();
    let mut again = self::controls("PC");
    again.load(&text);
    assert_eq!(again.modifier("MouseSensitivity"), Some(faster));
    controls.reset_all();
    router.update(&controls);
    assert_eq!(router.value("Look"), [0.25, -0.5, 0.0]);
}

#[test]
fn a_menu_blocks_gameplay_and_an_overlay_takes_only_its_inputs() {
    let controls = controls("PC");
    let mut router = Router::new();
    router.enable("OnFoot");
    press(&mut router, "Key.Space", 1.0);
    press(&mut router, "Mouse.LeftButton", 1.0);
    router.update(&controls);
    assert!(router.is_on("Jump") && router.is_on("Fire"));

    // The dialogue hides Space from Jump, and leaves Fire alone.
    router.enable("Dialogue");
    let events = router.update(&controls);
    assert_eq!(
        events,
        [
            Event::Completed("Jump".into()),
            Event::Started("Skip".into())
        ]
    );
    assert!(router.is_on("Fire"));

    // The menu is exclusive: all sets below it stop, even for inputs it doesn't use.
    router.enable("Menu");
    let active: Vec<_> = router
        .active(&controls)
        .iter()
        .map(|s| s.name.clone())
        .collect();
    assert_eq!(active, ["Menu"]);
    router.update(&controls);
    assert!(router.is_on("Confirm"));
    assert!(!router.is_on("Fire") && !router.is_on("Skip") && !router.is_on("Jump"));

    router.disable("Menu");
    router.disable("Dialogue");
    router.update(&controls);
    assert!(router.is_on("Jump") && router.is_on("Fire") && !router.is_on("Confirm"));
    assert_eq!(router.enabled(), ["OnFoot"]);
}

#[test]
fn a_chord_with_a_higher_priority_hides_its_key() {
    let controls = controls("PC");
    let mut router = Router::new();
    router.enable("Editor");
    press(&mut router, "Key.S", 1.0);
    router.update(&controls);
    assert!(router.is_on("Back") && !router.is_on("Save"));
    press(&mut router, "Key.LeftCtrl", 1.0);
    let events = router.update(&controls);
    assert_eq!(
        events,
        [
            Event::Completed("Back".into()),
            Event::Started("Save".into())
        ]
    );
    press(&mut router, "Key.S", 0.0);
    router.update(&controls);
    assert!(!router.is_on("Back") && !router.is_on("Save"));
}

#[test]
fn a_rebind_moves_the_action_while_the_game_runs() {
    let mut controls = controls("PC");
    let mut router = Router::new();
    router.enable("OnFoot");
    let fire = slot(&controls, "OnFoot", "Fire", "Mouse.LeftButton");
    controls.rebind(&fire, &key("Key.F"), Mode::Report).unwrap();
    press(&mut router, "Mouse.LeftButton", 1.0);
    router.update(&controls);
    assert!(!router.is_on("Fire"));
    press(&mut router, "Key.F", 1.0);
    router.update(&controls);
    assert!(router.is_on("Fire"));
    controls.unbind(&fire).unwrap();
    router.update(&controls);
    assert!(!router.is_on("Fire"));
}

#[test]
fn prompts_name_each_input_for_its_pad_and_system() {
    let prompt = |look: Look, name: &str| {
        let input = DeviceInput::named(name)
            .or_else(|| DeviceInput::xr(name))
            .unwrap();
        let prompt = look.prompt(&input);
        (prompt.label, prompt.icon)
    };
    let pad = |pad| Look {
        pad,
        system: System::Windows,
    };
    let pc = Look::default();
    let bottom = "Gamepad.FaceBottom";
    for (look, label, icon) in [
        (pad(Pad::Xbox), "A", "gamepad/xbox/face-bottom"),
        (
            pad(Pad::PlayStation),
            "Cross",
            "gamepad/playstation/face-bottom",
        ),
        (pad(Pad::Nintendo), "B", "gamepad/nintendo/face-bottom"),
        (
            pad(Pad::Generic),
            "Bottom Button",
            "gamepad/generic/face-bottom",
        ),
    ] {
        assert_eq!(prompt(look, bottom), (label.into(), icon.into()));
    }
    let mac = Look {
        pad: Pad::Xbox,
        system: System::Mac,
    };
    for (look, name, label, icon) in [
        (pc, "Key.Space", "Space", "keyboard/space"),
        (pc, "Key.W", "W", "keyboard/w"),
        (pc, "Key.LeftShift", "Left Shift", "keyboard/left-shift"),
        (pc, "Key.LeftMeta", "Left Windows", "keyboard/left-meta"),
        (mac, "Key.LeftMeta", "Left Command", "keyboard/left-meta"),
        (mac, "Key.RightAlt", "Right Option", "keyboard/right-alt"),
        (pc, "Key.NumpadAdd", "Num +", "keyboard/numpad-add"),
        (pc, "Key.Escape", "Esc", "keyboard/escape"),
        (pc, "Mouse.LeftButton", "Left Click", "mouse/left-button"),
        (pc, "Mouse.Axis.X", "Mouse Left/Right", "mouse/axis-x"),
        (pc, "Gamepad.DPad.Up", "DPad Up", "gamepad/xbox/dpad-up"),
        (pc, "Gamepad.Start", "Menu", "gamepad/xbox/start"),
        (pc, "Touch.Button.Jump", "Button Jump", "touch/button-jump"),
        (pc, "Gyro.Yaw", "Tilt Yaw", "gyro/yaw"),
        (pc, "XR.Right.Trigger", "Right Trigger", "xr/right-trigger"),
    ] {
        assert_eq!(prompt(look, name), (label.into(), icon.into()), "{name}");
    }
    assert_eq!(Look::for_platform(Some("Console")).pad, Pad::Generic);
    assert_eq!(Look::for_platform(Some("PC")).pad, Pad::Xbox);
}

#[test]
fn each_part_of_the_settings_has_its_file_and_a_limit() {
    let folder = std::env::temp_dir().join(format!("kepler-settings-{}", std::process::id()));
    let keys = Store::in_folder(&folder, "arena", 0);
    let graphics = Store::part_in_folder(&folder, "arena", 0, "graphics");
    keys.write("keys").unwrap();
    graphics.write("high").unwrap();
    assert_eq!(keys.read().as_deref(), Some("keys"));
    assert_eq!(graphics.read().as_deref(), Some("high"));
    let path = graphics.path().unwrap();
    assert!(
        path.ends_with("arena/graphics-0.json"),
        "{}",
        path.display()
    );
    let escaped = Store::part_in_folder(&folder, "arena", 0, "../keys");
    assert!(
        escaped
            .path()
            .unwrap()
            .ends_with("arena/%2E%2E%2Fkeys-0.json")
    );

    // Settings over the platform's limit are refused, and never read.
    let small = graphics.clone().limit(4);
    assert_eq!(small.read().as_deref(), Some("high"));
    let why = small.write("ultra").unwrap_err();
    assert!(
        why.contains("5 bytes of settings are over the limit of 4"),
        "{why}"
    );
    graphics.write("ultra").unwrap();
    assert_eq!(small.read(), None);
    const { assert!(Store::LIMIT >= 64 * 1024) };
    let big = "x".repeat(Store::LIMIT + 1);
    assert!(keys.write(&big).is_err());
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn every_catalogued_input_has_a_label_and_an_icon_of_its_own() {
    use std::collections::BTreeSet;
    for pad in [Pad::Xbox, Pad::PlayStation, Pad::Nintendo, Pad::Generic] {
        for system in [System::Windows, System::Mac, System::Linux] {
            let look = Look { pad, system };
            for device in [
                Device::Keyboard,
                Device::Mouse,
                Device::Gamepad,
                Device::Gyro,
            ] {
                let mut labels = BTreeSet::new();
                let mut icons = BTreeSet::new();
                for name in device.catalog() {
                    let prompt = look.prompt(&DeviceInput::new(device, name));
                    assert!(!prompt.label.is_empty(), "{name}");
                    assert!(
                        labels.insert(prompt.label.clone()),
                        "{name}: {}",
                        prompt.label
                    );
                    assert!(icons.insert(prompt.icon.clone()), "{name}: {}", prompt.icon);
                }
            }
        }
    }
    let pc = Look::default();
    let linux = Look {
        pad: Pad::PlayStation,
        system: System::Linux,
    };
    for (look, name, label) in [
        (linux, "Key.RightMeta", "Right Super"),
        (pc, "Key.LeftCtrl", "Left Ctrl"),
        (pc, "Key.UpArrow", "Up"),
        (pc, "Key.LeftBracket", "["),
        (pc, "Key.Backquote", "`"),
        (pc, "Key.NumpadDecimal", "Num ."),
        (pc, "Key.Numpad7", "Num 7"),
        (pc, "Mouse.Scroll", "Wheel"),
        (pc, "Mouse.BackButton", "Mouse Back Button"),
        (linux, "Gamepad.RightTrigger", "R2"),
        (linux, "Gamepad.Select", "Create"),
        (linux, "Gamepad.LeftStickPress", "L3"),
    ] {
        assert_eq!(look.prompt(&key(name)).label, label, "{name}");
    }
    let wheel = DeviceInput {
        custom_device_name: Some("FlightStick".into()),
        ..DeviceInput::new(Device::Custom, "Throttle")
    };
    let prompt = pc.prompt(&wheel);
    assert_eq!(
        (prompt.label.as_str(), prompt.icon.as_str()),
        ("Throttle", "flight-stick/throttle")
    );
}

#[test]
fn every_kind_of_modifier_reads_from_its_document() {
    let text = "
name: Flip
type: AxisInvert
params: { invertY: true }
---
name: Wide
type: AxisScale
params: { scaleX: 2.0 }
---
name: Unit
type: Normalize
params: {}
---
name: Box
type: Clamp
params: { min: 0.0, max: 0.5 }
---
name: Soft
type: ResponseCurve
params: { curveType: SCurve }
---
name: Straight
type: ResponseCurve
params: { curveType: Linear }
---
name: Drawn
type: ResponseCurve
params: { curveType: Custom }
";
    let mut all = documents(&SHOOTER);
    all.extend(documents(&[(Kind::InputModifier, text)]));
    let controls = Controls::new(Documents::read(&all), Some("PC"));
    let modify = |name| controls.modifier(name).unwrap();
    assert_eq!(
        modify("Flip"),
        Modify::Invert {
            invert: [false, true]
        }
    );
    assert_eq!(
        modify("Wide"),
        Modify::Scale {
            scale: [2.0, 1.0, 1.0]
        }
    );
    assert_eq!(modify("Unit"), Modify::Normalize);
    assert_eq!(modify("Box"), Modify::Clamp { min: 0.0, max: 0.5 });
    assert_eq!(modify("Soft"), Modify::SCurve);
    assert_eq!(modify("Straight"), Modify::Scale { scale: [1.0; 3] });
    assert_eq!(modify("Drawn"), Modify::Unsupported);
    assert_eq!(controls.modifier("Nothing"), None);
    // The ranges of each kind that a player may set.
    for (values, fits) in [
        (
            Modify::Invert {
                invert: [true, true],
            },
            true,
        ),
        (
            Modify::Scale {
                scale: [f32::NAN, 1.0, 1.0],
            },
            false,
        ),
        (Modify::RadialScaling { max_radius: 0.0 }, false),
        (Modify::RadialScaling { max_radius: 0.5 }, true),
        (Modify::Clamp { min: 1.0, max: 0.0 }, false),
        (Modify::Exponential { exponent: -1.0 }, false),
        (Modify::Exponential { exponent: 2.0 }, true),
        (Modify::Swizzle { order: [0, 1, 3] }, false),
        (Modify::Swizzle { order: [2, 1, 0] }, true),
    ] {
        assert_eq!(values.fits(&values), fits, "{values:?}");
    }
}

/// Composites and sticks for each kind of value.
const KINDS: [(Kind, &str); 3] = [
    (
        Kind::InputActionSet,
        "
name: Fly
actions: [Throttle, Thrust, Boost, Steer]
",
    ),
    (
        Kind::InputAction,
        "
name: Throttle
valueType: Axis1D
---
name: Thrust
valueType: Axis3D
---
name: Boost
valueType: Digital
---
name: Steer
valueType: Axis2D
",
    ),
    (
        Kind::InputMapping,
        "
actionSet: Fly
bindings:
  - action: Throttle
    compositeInputs:
      up: { device: Keyboard, input: Key.W }
      down: { device: Keyboard, input: Key.S }
  - action: Thrust
    compositeInputs:
      right: { device: Keyboard, input: Key.D }
      up: { device: Keyboard, input: Key.Space }
      backward: { device: Keyboard, input: Key.C }
  - action: Boost
    compositeInputs:
      left: { device: Keyboard, input: Key.Q }
      right: { device: Keyboard, input: Key.E }
  - action: Steer
    inputs: [{ device: Gamepad, input: Gamepad.LeftStick }]
",
    ),
];

#[test]
fn composites_and_sticks_give_each_kind_of_value() {
    let controls = Controls::new(Documents::read(&documents(&KINDS)), None);
    let mut router = Router::new();
    router.enable("Fly");
    router.enable("Nowhere");
    for (name, value) in [
        ("Key.S", 1.0),
        ("Key.D", 1.0),
        ("Key.C", 1.0),
        ("Key.E", 1.0),
        ("Gamepad.LeftStick.X", 0.25),
        ("Gamepad.LeftStick.Y", -0.75),
    ] {
        press(&mut router, name, value);
    }
    router.update(&controls);
    assert_eq!(router.value("Throttle"), [-1.0, 0.0, 0.0]);
    assert_eq!(router.value("Thrust"), [1.0, 0.0, -1.0]);
    assert_eq!(router.value("Boost"), [1.0, 0.0, 0.0]);
    assert_eq!(router.value("Steer"), [0.25, -0.75, 0.0]);
    assert_eq!(
        router.active(&controls).len(),
        1,
        "a set without a document never works"
    );
    // A value that isn't a number is no value.
    press(&mut router, "Key.E", f32::NAN);
    router.update(&controls);
    assert!(!router.is_on("Boost"));
}

#[test]
fn refusals_say_why_and_the_rest_of_the_menu_api() {
    use std::collections::BTreeSet;
    let refusals = [
        Refusal::InvalidInput,
        Refusal::NoMatch,
        Refusal::ComponentMismatch,
        Refusal::SwapNotRebindable,
        Refusal::DuplicateInput,
        Refusal::Reserved,
        Refusal::DeviceNotAllowed,
        Refusal::NoSlot,
    ];
    let said: BTreeSet<String> = refusals.iter().map(ToString::to_string).collect();
    assert_eq!(said.len(), refusals.len());
    let tunes = [
        TuneRefusal::NoModifier,
        TuneRefusal::NotConfigurable,
        TuneRefusal::OutOfRange,
    ];
    let said: BTreeSet<String> = tunes.iter().map(ToString::to_string).collect();
    assert_eq!(said.len(), tunes.len());

    let mut controls = controls("PC");
    assert_eq!(
        controls.reserved(),
        [key("Key.Escape"), key("Gamepad.Start")]
    );
    assert!(controls.rows("Nothing").is_empty());
    assert_eq!(controls.action("Nothing").display_name, "Nothing");
    let jump = slot(&controls, "OnFoot", "Jump", "Key.Space");
    let wrong = DeviceInput::new(Device::Keyboard, "Key.Nothing");
    assert_eq!(
        controls.rebind(&jump, &wrong, Mode::Report),
        Err(Refusal::InvalidInput)
    );
    controls.unbind(&jump).unwrap();
    let mouse = DeviceInput::new(Device::Mouse, "Mouse.Nothing");
    assert_eq!(
        controls.rebind(&jump, &mouse, Mode::Report),
        Err(Refusal::InvalidInput)
    );
    let other = Slot {
        action: "Nothing".into(),
        ..jump.clone()
    };
    assert_eq!(
        controls.rebind(&other, &key("Key.J"), Mode::Report),
        Err(Refusal::NoSlot)
    );

    // Tuning back to the documents' values, or a reset, forgets it.
    let fast = Modify::Sensitivity {
        multiplier: [2.0; 3],
    };
    let authored = controls.modifier("MouseSensitivity").unwrap();
    controls.tune("MouseSensitivity", fast).unwrap();
    controls.tune("MouseSensitivity", authored).unwrap();
    assert!(!controls.save().contains("tuning"));
    controls.tune("MouseSensitivity", fast).unwrap();
    controls.reset_tuning("MouseSensitivity");
    assert_eq!(controls.modifier("MouseSensitivity"), Some(authored));

    // A capture with inputs of its own to ignore.
    let mut capture =
        Capture::new(&[Device::Keyboard], &key("Key.Space")).reserve(&[key("Key.F12")]);
    assert_eq!(*capture.input(&key("Key.F12"), 1.0), Listen::Waiting);
    assert_eq!(*capture.state(), Listen::Waiting);
    assert_eq!(*capture.wait(1.0), Listen::Waiting);
    capture.input(&key("Key.F11"), 1.0);
    assert_eq!(*capture.wait(10.0), Listen::Got(key("Key.F11")));
}

#[test]
fn a_loaded_remap_written_as_an_array_is_checked_too() {
    // Serde takes a remap as an array of its fields in order, as well as an object.
    let escape = r#"{ "remaps": [["OnFoot", "PC", "Jump",
        { "device": "Keyboard", "input": "Key.Space" },
        { "device": "Keyboard", "input": "Key.Escape" }]] }"#;
    let mut controls = controls("PC");
    controls.load(escape);
    assert_eq!(inputs(&controls, "OnFoot", "Jump"), ["Key.Space"]);

    // The same form with an input the menu allows still loads.
    controls.load(&escape.replace("Key.Escape", "Key.J"));
    assert_eq!(inputs(&controls, "OnFoot", "Jump"), ["Key.J"]);
}
