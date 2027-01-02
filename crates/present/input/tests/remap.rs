//! Remapping (UGAS §11.8) with the mappings of the vendored genres, and small ones of our own.

use kepler_content::{Format, Kind, check_as};
use kepler_input::{Conflict, Device, DeviceInput, Mapper, Mapping, Mode, Refusal, Slot};

/// A file of the vendored UGAS genre pack whose controls these tests read. Its folder is named
/// by the standard.
macro_rules! pack {
    ($file:literal) => {
        include_str!(concat!(
            "../../../../gates/ugas/genres/shooter/entities/",
            $file
        ))
    };
}

const ONFOOT_PC: &str = pack!("input_mapping_onfoot_pc.yaml");
const ONFOOT_PAD: &str = pack!("input_mapping_onfoot_gamepad.yaml");
const STRATEGY_PC: &str =
    include_str!("../../../../gates/ugas/genres/strategy/entities/input_mapping_command_pc.yaml");

/// For every platform: Jump on Space here too, and a chord.
const ONFOOT_ALL: &str = "
actionSet: OnFoot
bindings:
  - action: Jump
    inputs:
      - { device: Keyboard, input: Key.Space }
  - action: Crouch
    inputs:
      - { device: Keyboard, input: Key.LeftCtrl }
      - { device: Keyboard, input: Key.C }
";

fn mappings(texts: &[&str]) -> Vec<Mapping> {
    let read = |text: &&str| {
        let report = check_as(Kind::InputMapping, "mapping.yaml", text, Format::Yaml);
        assert!(report.is_valid(), "{:?}", report.problems);
        Mapping::from_value(&report.documents[0].value).unwrap()
    };
    texts.iter().map(read).collect()
}

fn onfoot() -> Mapper {
    Mapper::new(mappings(&[ONFOOT_PC, ONFOOT_PAD, ONFOOT_ALL]), Some("PC"))
}

fn strategy() -> Mapper {
    Mapper::new(mappings(&[STRATEGY_PC]), Some("PC"))
}

fn key(name: &str) -> DeviceInput {
    DeviceInput::named(name).unwrap()
}

/// The inputs of an action now, binding by binding.
fn inputs(mapper: &Mapper, set: &str, action: &str) -> Vec<Vec<String>> {
    let bindings = mapper.bindings_for_action(set, action).into_iter();
    let names = |b: kepler_input::Binding| b.inputs.iter().map(|i| i.input.clone()).collect();
    bindings.map(names).collect()
}

#[test]
fn a_remap_changes_every_binding_of_the_action_that_applies() {
    let mut mapper = onfoot();
    let done = mapper.remap_binding(
        "OnFoot",
        "Jump",
        &key("Key.Space"),
        &key("Key.F"),
        Mode::Report,
    );
    let done = done.unwrap();
    assert_eq!(inputs(&mapper, "OnFoot", "Jump"), [["Key.F"], ["Key.F"]]);
    let platforms: Vec<_> = done.changed.iter().map(|s| s.platform.as_deref()).collect();
    assert_eq!(platforms, [None, Some("PC")]);
    assert!(done.conflicts.is_empty());

    // The gamepad mapping doesn't apply on a PC, and doesn't change.
    let pad = &mapper.mappings()[1];
    assert_eq!(pad.bindings, mappings(&[ONFOOT_PAD])[0].bindings);
}

#[test]
fn the_mapping_of_another_platform_never_matches() {
    let mut mapper = Mapper::new(mappings(&[ONFOOT_PC, ONFOOT_PAD]), Some("Console"));
    let done = mapper.remap_binding(
        "OnFoot",
        "Jump",
        &key("Key.Space"),
        &key("Key.F"),
        Mode::Report,
    );
    assert_eq!(done, Err(Refusal::NoMatch));
    let done = mapper.remap_binding(
        "OnFoot",
        "Jump",
        &key("Gamepad.FaceBottom"),
        &key("Gamepad.FaceRight"),
        Mode::Report,
    );
    assert_eq!(done.unwrap().changed.len(), 1);
}

#[test]
fn a_binding_that_may_not_change_is_never_a_match() {
    let mut mapper = strategy();
    let new = key("Mouse.MiddleButton");
    let done = mapper.remap_binding(
        "Command",
        "Select",
        &key("Mouse.LeftButton"),
        &new,
        Mode::Swap,
    );
    assert_eq!(done, Err(Refusal::NoMatch));
    let select = mapper.bindings_for_action("Command", "Select");
    assert!(!select[0].is_rebindable, "a settings screen needs to know");
}

#[test]
fn a_side_of_a_composite_is_a_slot() {
    let mut mapper = strategy();
    let done = mapper.remap_binding(
        "Command",
        "CameraPan",
        &key("Key.W"),
        &key("Key.UpArrow"),
        Mode::Report,
    );
    assert!(done.is_ok());
    assert_eq!(
        inputs(&mapper, "Command", "CameraPan"),
        [["Key.UpArrow", "Key.S", "Key.A", "Key.D"]]
    );
}

#[test]
fn a_slot_of_a_chord_changes_alone() {
    let mut mapper = onfoot();
    let done = mapper.remap_binding(
        "OnFoot",
        "Crouch",
        &key("Key.C"),
        &key("Key.X"),
        Mode::Report,
    );
    assert!(done.is_ok());
    assert_eq!(
        inputs(&mapper, "OnFoot", "Crouch"),
        [["Key.LeftCtrl", "Key.X"]]
    );
}

#[test]
fn the_first_refusal_wins_and_a_refused_call_changes_nothing() {
    let cases: [(Mapper, &str, &str, &str, &str, Mode, Refusal); 7] = [
        // A wrong new input, and an old one that nothing has.
        (
            onfoot(),
            "OnFoot",
            "Jump",
            "Key.Q",
            "Key.Nothing",
            Mode::Report,
            Refusal::InvalidInput,
        ),
        // Nothing has the old input, and the new one has two components.
        (
            onfoot(),
            "OnFoot",
            "Jump",
            "Key.Q",
            "Gamepad.LeftStick",
            Mode::Report,
            Refusal::NoMatch,
        ),
        (
            onfoot(),
            "OnFoot",
            "Dance",
            "Key.Space",
            "Key.F",
            Mode::Report,
            Refusal::NoMatch,
        ),
        (
            onfoot(),
            "Driving",
            "Jump",
            "Key.Space",
            "Key.F",
            Mode::Report,
            Refusal::NoMatch,
        ),
        (
            onfoot(),
            "OnFoot",
            "Look",
            "Mouse.Axis.X",
            "Mouse.Axis",
            Mode::Report,
            Refusal::ComponentMismatch,
        ),
        // Select may not give up the left button, and Build would have it twice in no binding.
        (
            strategy(),
            "Command",
            "Build",
            "Key.B",
            "Mouse.LeftButton",
            Mode::Swap,
            Refusal::SwapNotRebindable,
        ),
        // W would be up and down at once.
        (
            strategy(),
            "Command",
            "CameraPan",
            "Key.S",
            "Key.W",
            Mode::Report,
            Refusal::DuplicateInput,
        ),
    ];
    for (mut mapper, set, action, old, new, mode, refusal) in cases {
        let before = mapper.mappings();
        let new = DeviceInput::named(new).filter(DeviceInput::is_valid);
        let new = new.unwrap_or_else(|| DeviceInput::new(Device::Keyboard, "Key.Nothing"));
        let done = mapper.remap_binding(set, action, &key(old), &new, mode);
        assert_eq!(done, Err(refusal), "{action} {old}");
        assert_eq!(mapper.mappings(), before, "{action} {old}");
        assert_eq!(mapper.remaps().count(), 0);
    }
}

#[test]
fn a_swap_is_refused_before_a_duplicate() {
    // Walk may not give up LeftCtrl, and Crouch would have it twice.
    let walk = "  - action: Walk\n    isRebindable: false\n    inputs:\n      - { device: Keyboard, input: Key.LeftCtrl }\n";
    let locked = format!("{ONFOOT_ALL}{walk}");
    let mut mapper = Mapper::new(mappings(&[ONFOOT_PC, &locked]), Some("PC"));
    let (old, new) = (key("Key.C"), key("Key.LeftCtrl"));
    let done = mapper.remap_binding("OnFoot", "Crouch", &old, &new, Mode::Swap);
    assert_eq!(done, Err(Refusal::SwapNotRebindable));
    let done = mapper.remap_binding("OnFoot", "Crouch", &old, &new, Mode::Report);
    assert_eq!(done, Err(Refusal::DuplicateInput));
}

#[test]
fn report_lists_the_others_and_leaves_them() {
    let mut mapper = onfoot();
    let done = mapper.remap_binding(
        "OnFoot",
        "Jump",
        &key("Key.Space"),
        &key("Key.R"),
        Mode::Report,
    );
    let conflicts = done.unwrap().conflicts;
    let reload = Conflict {
        action: "Reload".into(),
        is_rebindable: true,
    };
    assert_eq!(conflicts, [reload]);
    assert_eq!(inputs(&mapper, "OnFoot", "Reload"), [["Key.R"]]);
    assert_eq!(inputs(&mapper, "OnFoot", "Jump"), [["Key.R"], ["Key.R"]]);
}

#[test]
fn report_lists_a_binding_that_may_not_change_too() {
    let mut mapper = strategy();
    let done = mapper.remap_binding(
        "Command",
        "Build",
        &key("Key.B"),
        &key("Mouse.LeftButton"),
        Mode::Report,
    );
    let conflicts = done.unwrap().conflicts;
    assert_eq!(conflicts[0].action, "Select");
    assert!(!conflicts[0].is_rebindable);
}

#[test]
fn swap_gives_the_others_the_old_input() {
    let mut mapper = onfoot();
    let done = mapper.remap_binding(
        "OnFoot",
        "Jump",
        &key("Key.Space"),
        &key("Key.R"),
        Mode::Swap,
    );
    let done = done.unwrap();
    assert!(done.conflicts.is_empty());
    assert_eq!(done.changed.len(), 3, "{:?}", done.changed);
    assert_eq!(inputs(&mapper, "OnFoot", "Reload"), [["Key.Space"]]);
    assert_eq!(inputs(&mapper, "OnFoot", "Jump"), [["Key.R"], ["Key.R"]]);
}

#[test]
fn a_remap_of_a_remap_keeps_the_authored_slot() {
    let mut mapper = onfoot();
    let mut remap = |old, new| {
        let done = mapper.remap_binding("OnFoot", "Reload", &key(old), &key(new), Mode::Report);
        done.unwrap().changed
    };
    remap("Key.R", "Key.T");
    remap("Key.T", "Key.G");
    let remaps: Vec<_> = mapper
        .remaps()
        .map(|(s, i)| (s.authored.input.clone(), i.unwrap().input.clone()))
        .collect();
    assert_eq!(remaps, [("Key.R".to_owned(), "Key.G".to_owned())]);

    let changed = mapper.remap_binding(
        "OnFoot",
        "Reload",
        &key("Key.G"),
        &key("Key.R"),
        Mode::Report,
    );
    assert_eq!(changed.unwrap().changed.len(), 1);
    assert_eq!(mapper.remaps().count(), 0, "back as authored is no remap");
}

#[test]
fn the_same_input_again_changes_nothing() {
    let mut mapper = onfoot();
    let done = mapper.remap_binding(
        "OnFoot",
        "Jump",
        &key("Key.Space"),
        &key("Key.Space"),
        Mode::Report,
    );
    assert_eq!(done, Ok(Default::default()));
}

#[test]
fn a_reset_forgets_the_remaps_of_one_set() {
    let mut mapper = Mapper::new(mappings(&[ONFOOT_PC, STRATEGY_PC]), Some("PC"));
    let jump = mapper.remap_binding(
        "OnFoot",
        "Jump",
        &key("Key.Space"),
        &key("Key.F"),
        Mode::Report,
    );
    assert!(jump.is_ok());
    let build = mapper.remap_binding(
        "Command",
        "Build",
        &key("Key.B"),
        &key("Key.N"),
        Mode::Report,
    );
    assert!(build.is_ok());
    let changed = mapper.reset_to_defaults("OnFoot");
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].action, "Jump");
    assert_eq!(inputs(&mapper, "OnFoot", "Jump"), [["Key.Space"]]);
    assert_eq!(inputs(&mapper, "Command", "Build"), [["Key.N"]]);
}

#[test]
fn saved_remaps_come_back_and_name_the_slot_by_what_it_holds() {
    let mut mapper = onfoot();
    let swap = mapper.remap_binding(
        "OnFoot",
        "Jump",
        &key("Key.Space"),
        &key("Key.R"),
        Mode::Swap,
    );
    assert!(swap.is_ok());
    let text = mapper.save_mappings();
    assert!(text.contains("\"authored\""), "{text}");

    // Another order of bindings, and one more above, as a newer version of the game could have.
    let mut moved = mappings(&[ONFOOT_PC, ONFOOT_PAD, ONFOOT_ALL]);
    moved[0].bindings.reverse();
    moved[2].bindings.swap(0, 1);
    let mut again = Mapper::new(moved, Some("PC"));
    let changed = again.load_mappings(&text);
    assert_eq!(changed.len(), 3);
    assert_eq!(inputs(&again, "OnFoot", "Reload"), [["Key.Space"]]);
    assert_eq!(inputs(&again, "OnFoot", "Jump"), [["Key.R"], ["Key.R"]]);
    assert_eq!(again.save_mappings(), text);
}

#[test]
fn saved_remaps_of_a_chord_come_back_in_any_order() {
    // LeftCtrl+C becomes X+LeftCtrl. The saved C→LeftCtrl comes first, while LeftCtrl is still
    // in the chord: only together do the remaps fit.
    let mut mapper = onfoot();
    let first = mapper.remap_binding(
        "OnFoot",
        "Crouch",
        &key("Key.LeftCtrl"),
        &key("Key.X"),
        Mode::Report,
    );
    assert!(first.is_ok());
    let second = mapper.remap_binding(
        "OnFoot",
        "Crouch",
        &key("Key.C"),
        &key("Key.LeftCtrl"),
        Mode::Report,
    );
    assert!(second.is_ok());
    assert_eq!(
        inputs(&mapper, "OnFoot", "Crouch"),
        [["Key.X", "Key.LeftCtrl"]]
    );
    let text = mapper.save_mappings();

    let mut again = onfoot();
    assert_eq!(again.load_mappings(&text).len(), 2);
    assert_eq!(
        inputs(&again, "OnFoot", "Crouch"),
        [["Key.X", "Key.LeftCtrl"]]
    );
    assert_eq!(again.save_mappings(), text);
}

#[test]
fn loading_drops_what_no_longer_fits() {
    let saved = |action: &str, authored: &str, input: &str| {
        let (authored, input) = (
            key(authored),
            DeviceInput {
                input: input.into(),
                ..key(authored)
            },
        );
        let slot = Slot {
            action_set: "Command".into(),
            platform: Some("PC".into()),
            action: action.into(),
            authored,
        };
        serde_json::json!({
            "actionSet": slot.action_set,
            "platform": slot.platform,
            "action": slot.action,
            "authored": slot.authored,
            "input": input,
        })
    };
    let remaps = [
        saved("Build", "Key.B", "Key.N"),
        // An action that is gone, an authored input that is gone, a binding that may not change.
        saved("Dance", "Key.B", "Key.N"),
        saved("Train", "Key.Y", "Key.N"),
        saved("Select", "Mouse.LeftButton", "Mouse.MiddleButton"),
        // No such input, two components, the authored one, and A twice in the composite.
        saved("Train", "Key.T", "Key.Nothing"),
        saved("Train", "Key.T", "Mouse.Axis"),
        saved("CastAbility", "Key.Q", "Key.Q"),
        saved("CameraPan", "Key.W", "Key.A"),
        // A second remap of a slot that has one already.
        saved("Build", "Key.B", "Key.M"),
    ];
    let text = serde_json::json!({ "remaps": remaps }).to_string();
    let mut mapper = strategy();
    let changed = mapper.load_mappings(&text);
    assert_eq!(changed.len(), 1);
    assert_eq!(inputs(&mapper, "Command", "Build"), [["Key.N"]]);
    assert_eq!(mapper.remaps().count(), 1);

    for wrong in ["", "{", "[]", "{\"remaps\": 3}"] {
        assert_eq!(
            mapper.load_mappings(wrong).len(),
            1,
            "{wrong:?} forgets Build"
        );
        assert_eq!(mapper.remaps().count(), 0);
        mapper.load_mappings(&text);
    }
}

#[test]
fn a_document_that_is_no_mapping_is_none() {
    let text = "name: Command\nactions: [Build]\n";
    let report = check_as(Kind::InputActionSet, "set.yaml", text, Format::Yaml);
    assert!(report.is_valid(), "{:?}", report.problems);
    assert_eq!(Mapping::from_value(&report.documents[0].value), None);
}

#[test]
fn report_says_an_action_is_locked_if_any_of_its_bindings_is() {
    // Fire has F twice: first in a binding the player may change, then in one they may not.
    let text = "
actionSet: OnFoot
bindings:
  - action: Jump
    inputs:
      - { device: Keyboard, input: Key.Space }
  - action: Fire
    inputs:
      - { device: Keyboard, input: Key.F }
  - action: Fire
    isRebindable: false
    inputs:
      - { device: Keyboard, input: Key.F }
";
    let locked = [Conflict {
        action: "Fire".into(),
        is_rebindable: false,
    }];
    let mut mapper = Mapper::new(mappings(&[text]), Some("PC"));
    let (space, f) = (key("Key.Space"), key("Key.F"));
    let swap = mapper.remap_binding("OnFoot", "Jump", &space, &f, Mode::Swap);
    assert_eq!(swap, Err(Refusal::SwapNotRebindable));
    let done = mapper.remap_binding("OnFoot", "Jump", &space, &f, Mode::Report);
    assert_eq!(done.unwrap().conflicts, locked);
    assert_eq!(mapper.conflicts("OnFoot", "Jump"), locked);
}
