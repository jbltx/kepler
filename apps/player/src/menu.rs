//! The controls menu of a project's input documents, with only the public API of `kepler-input`:
//! an example for any game. Up and Down choose an action, Left and Right one of its slots, Enter listens for the new
//! input, Backspace unbinds, R resets the action and Escape cancels a capture. Each change is
//! kept for the next run, where [`Remaps::kept`](crate::remap::Remaps::kept) reads it.

use kepler_content::{Format, check};
use kepler_input::{Controls, DeviceInput, Documents, Listen, Look, Mode, Row, Slot, Store};

/// The platform of the keys, as [`remap`](crate::remap) has it.
const PLATFORM: &str = "PC";

/// Where the menu is, and what it said last.
pub struct Menu {
    controls: Controls,
    set: String,
    look: Look,
    row: usize,
    slot: usize,
    capture: Option<(Slot, kepler_input::Capture)>,
    said: String,
    store: Option<Store>,
}

/// The input documents among `texts`, each with its name. A text whose format the name doesn't say
/// is left out.
pub fn documents(texts: &[(&str, &str)]) -> Documents {
    let reports = texts.iter().filter_map(|(name, text)| {
        let report = check(name, text, Format::of(name)?);
        Some(report.documents)
    });
    Documents::read(&reports.flatten().collect::<Vec<_>>())
}

impl Menu {
    /// With the keys of the documents, and nothing kept.
    pub fn new(documents: Documents) -> Self {
        let controls = Controls::new(documents, Some(PLATFORM));
        let set = controls.action_sets().first().map(|s| s.name.clone());
        Self {
            set: set.unwrap_or_default(),
            controls,
            look: Look::for_platform(Some(PLATFORM)),
            row: 0,
            slot: 0,
            capture: None,
            said: String::new(),
            store: None,
        }
    }

    /// With the keys of the last run of the project named `game`, and a change kept for the next.
    pub fn kept(documents: Documents, game: &str) -> Self {
        Self::kept_in(documents, Store::new(game, 0))
    }

    pub fn kept_in(documents: Documents, store: Store) -> Self {
        let mut menu = Self::new(documents);
        menu.controls.load(&store.read().unwrap_or_default());
        menu.store = Some(store);
        menu
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the keys screen of the window (#325) shows it")
    )]
    pub fn controls(&self) -> &Controls {
        &self.controls
    }

    /// The actions that the player may change: those with a slot to change.
    fn rows(&self) -> Vec<Row> {
        let mut rows = self.controls.rows(&self.set);
        for row in &mut rows {
            row.slots.retain(|s| s.is_rebindable);
        }
        rows.retain(|row| !row.slots.is_empty());
        rows
    }

    /// The menu as lines of text: the set, one line per action with `>` at the chosen one and
    /// brackets around the chosen slot, then what it said.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![
            self.controls
                .action_set(&self.set)
                .map_or_else(|| self.set.clone(), |set| set.display_name.clone()),
        ];
        for (r, row) in self.rows().iter().enumerate() {
            let mut line = if r == self.row { "> " } else { "  " }.to_owned();
            line += &row.action.display_name;
            line += ":";
            for (s, view) in row.slots.iter().enumerate() {
                let mut shown = view
                    .input
                    .as_ref()
                    .map_or_else(|| "-".to_owned(), |input| self.look.prompt(input).label);
                if r == self.row && s == self.slot {
                    shown = if self.capture.is_some() {
                        "[press a key]".to_owned()
                    } else {
                        format!("[{shown}]")
                    };
                }
                line += " ";
                line += &shown;
            }
            lines.push(line);
        }
        if !self.said.is_empty() {
            lines.push(self.said.clone());
        }
        lines
    }

    /// A key or button of the player, by its UGAS name, went down or up.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the keys screen of the window (#325) sends them")
    )]
    pub fn key(&mut self, name: &str, down: bool) {
        let Some(input) = DeviceInput::named(name) else {
            return;
        };
        if let Some((slot, capture)) = &mut self.capture {
            let slot = slot.clone();
            let state = capture.input(&input, f32::from(u8::from(down))).clone();
            self.listened(&slot, state);
            return;
        }
        if !down {
            return;
        }
        let rows = self.rows();
        let Some(row) = rows.get(self.row) else {
            return;
        };
        let slots = row.slots.len();
        match name {
            "Key.UpArrow" => self.choose(self.row.saturating_sub(1)),
            "Key.DownArrow" => self.choose((self.row + 1).min(rows.len() - 1)),
            "Key.LeftArrow" => self.slot = self.slot.saturating_sub(1),
            "Key.RightArrow" => self.slot = (self.slot + 1).min(slots - 1),
            "Key.Enter" => {
                let slot = row.slots[self.slot].slot.clone();
                let capture = self.controls.capture(&slot).held(&[input]);
                self.capture = Some((slot, capture));
                self.said.clear();
            }
            "Key.Backspace" => {
                let slot = &row.slots[self.slot].slot;
                self.said = match self.controls.unbind(slot) {
                    Ok(_) => format!("{} has no key there now", row.action.display_name),
                    Err(why) => why.to_string(),
                };
                self.keep();
            }
            "Key.R" => {
                self.controls.reset_action(&self.set, &row.action.name);
                self.said = format!("{} has the keys of the game again", row.action.display_name);
                self.keep();
            }
            _ => {}
        }
    }

    /// Time passed, in seconds, for the timeout of a capture.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the keys screen of the window (#325) calls it")
    )]
    pub fn wait(&mut self, seconds: f32) {
        if let Some((slot, capture)) = &mut self.capture {
            let slot = slot.clone();
            let state = capture.wait(seconds).clone();
            self.listened(&slot, state);
        }
    }

    fn choose(&mut self, row: usize) {
        self.row = row;
        self.slot = 0;
    }

    fn listened(&mut self, slot: &Slot, state: Listen) {
        let action = self.controls.action(&slot.action).display_name;
        let mut rebound = false;
        self.said = match state {
            Listen::Waiting => return,
            Listen::Cancelled => "nothing changed".to_owned(),
            Listen::TimedOut => "no key came, nothing changed".to_owned(),
            Listen::Got(input) => {
                let label = self.look.prompt(&input).label;
                match self.controls.rebind(slot, &input, Mode::Report) {
                    Ok(done) => {
                        let mut said = format!("{action}: {label}");
                        for conflict in &done.conflicts {
                            let other = self.controls.action(&conflict.action).display_name;
                            said += &format!(", and {other} has {label} too");
                        }
                        rebound = true;
                        said
                    }
                    Err(why) => format!("{action} keeps its key: {why}"),
                }
            }
        };
        self.capture = None;
        // After `said`, so that a failed write is what the player reads.
        if rebound {
            self.keep();
        }
    }

    fn keep(&mut self) {
        let Some(store) = &self.store else { return };
        if let Err(why) = store.write(&self.controls.save()) {
            self.said = why;
        }
    }
}

/// Neutral input documents for the tests of the keys: a set of actions on a keyboard and a mouse.
#[cfg(test)]
pub(crate) const TEST_DOCUMENTS: (&str, &str) = (
    "input/keys.yaml",
    "kind: InputAction
name: Move
valueType: Axis2D
---
kind: InputAction
name: Grab
valueType: Digital
metadata:
  displayName: Grab Item
---
kind: InputAction
name: Drop
valueType: Digital
---
kind: InputAction
name: Jump
valueType: Digital
---
kind: InputAction
name: Wave
valueType: Digital
---
kind: InputActionSet
name: Walking
actions: [Move, Grab, Drop, Jump, Wave]
metadata:
  displayName: On Foot
---
kind: InputMapping
actionSet: Walking
platform: PC
bindings:
  - action: Move
    compositeInputs:
      up: {device: Keyboard, input: Key.W}
      down: {device: Keyboard, input: Key.S}
      left: {device: Keyboard, input: Key.A}
      right: {device: Keyboard, input: Key.D}
  - action: Grab
    inputs: [{device: Mouse, input: Mouse.LeftButton}]
  - action: Drop
    inputs: [{device: Keyboard, input: Key.R}]
  - action: Jump
    inputs: [{device: Keyboard, input: Key.Space}]
  - action: Wave
    inputs: [{device: Keyboard, input: Key.E}]
",
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::Drive;
    use crate::drive::tests::sent;
    use crate::project::{Played, ProjectShow, Scripts};
    use crate::show::{Controls as _, Show as _};
    use kepler_project::Project;
    use kepler_replay::Game as _;
    use kepler_runtime::Input;
    use std::collections::BTreeMap;
    use std::path::Path;

    /// The name that the tests keep their keys under.
    const GAME: &str = "neutral";

    fn folder(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("kepler-menu-{name}-{}", std::process::id()))
    }

    fn neutral() -> Documents {
        documents(&[TEST_DOCUMENTS])
    }

    fn press(menu: &mut Menu, key: &str) {
        menu.key(key, true);
        menu.key(key, false);
    }

    /// The runtime's neutral test project, with K bound to its action Push. Its block adds what
    /// player 0 pushes to an offset at each tick, besides one.
    fn project() -> Project {
        let folder =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/sim/runtime/tests/project");
        let mut project =
            kepler_project::load(&folder).unwrap_or_else(|problems| panic!("{problems:#?}"));
        let keys = "kind: InputMapping
actionSet: Moving
platform: PC
bindings:
  - action: Push
    inputs: [{device: Keyboard, input: Key.K}]
";
        let report = check("keys.yaml", keys, Format::Yaml);
        assert!(report.is_valid(), "{:?}", report.problems);
        project.game.documents.extend(report.documents);
        project
    }

    fn of(project: &Project) -> Documents {
        Documents::read(&project.game.documents)
    }

    fn start(project: Project) -> Played {
        let scripts: Scripts = Box::new(|| {
            let script = kepler_script::Script::native(kepler_runtime_test_drift::SCRIPT)
                .map_err(|e| e.to_string())?;
            Ok(BTreeMap::from([("drift".to_owned(), (script, 1))]))
        });
        ProjectShow::new(project, scripts, 3).unwrap().start()
    }

    #[test]
    fn the_menu_shows_the_actions_with_their_prompts() {
        let menu = Menu::new(neutral());
        assert_eq!(
            menu.lines(),
            [
                "On Foot",
                "> Move: [W] S A D",
                "  Grab Item: Left Click",
                "  Drop: R",
                "  Jump: Space",
                "  Wave: E",
            ]
        );
    }

    #[test]
    fn a_key_changed_in_the_menu_moves_the_action_in_the_game() {
        let folder = folder("rebind");
        let store = || Store::in_folder(&folder, GAME, 0);
        let project = project();
        let mut menu = Menu::kept_in(of(&project), store());
        assert_eq!(menu.lines()[1], "> Push: [K]");
        menu.key("Key.Enter", true);
        assert_eq!(menu.lines()[1], "> Push: [press a key]");
        // The release of the Enter that opened it binds nothing.
        menu.key("Key.Enter", false);
        menu.key("Key.L", true);
        assert_eq!(menu.lines()[1], "> Push: [L]");
        assert_eq!(menu.lines().last().unwrap(), "Push: L");

        // The game, in the next run, pushes with L.
        let mut drive = Drive::kept_in(&project, store());
        assert_eq!(drive.key("Key.K", true), []);
        let pushed = drive.key("Key.L", true);
        assert_eq!(sent(&pushed[0]).values["Push"], 1.0);

        // Kept for the next menu too, and R puts the keys of the game back.
        let mut menu = Menu::kept_in(of(&project), store());
        assert_eq!(menu.lines()[1], "> Push: [L]");
        press(&mut menu, "Key.R");
        assert_eq!(menu.lines()[1], "> Push: [K]");
        assert_eq!(
            menu.lines().last().unwrap(),
            "Push has the keys of the game again"
        );
        let mut drive = Drive::kept_in(&project, store());
        assert_eq!(sent(&drive.key("Key.K", true)[0]).values["Push"], 1.0);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_capture_cancels_times_out_unbinds_and_says_conflicts() {
        let mut menu = Menu::new(neutral());
        press(&mut menu, "Key.Enter");
        press(&mut menu, "Key.Escape");
        assert_eq!(menu.lines().last().unwrap(), "nothing changed");
        assert_eq!(menu.lines()[1], "> Move: [W] S A D");

        press(&mut menu, "Key.Enter");
        menu.wait(4.0);
        assert_eq!(menu.lines()[1], "> Move: [press a key] S A D");
        menu.wait(1.0);
        assert_eq!(menu.lines().last().unwrap(), "no key came, nothing changed");

        // Drop on Space: Jump keeps it, and the menu says so.
        for _ in 0..2 {
            press(&mut menu, "Key.DownArrow");
        }
        press(&mut menu, "Key.Enter");
        press(&mut menu, "Key.Space");
        assert_eq!(menu.lines()[3], "> Drop: [Space]");
        assert_eq!(
            menu.lines().last().unwrap(),
            "Drop: Space, and Jump has Space too"
        );

        press(&mut menu, "Key.Backspace");
        assert_eq!(menu.lines()[3], "> Drop: [-]");
        assert_eq!(menu.lines().last().unwrap(), "Drop has no key there now");
        assert_eq!(menu.controls().conflicts("Walking", "Jump"), []);
    }

    #[test]
    fn a_rebind_that_cant_be_kept_says_so() {
        let folder = folder("full");
        let mut menu = Menu::kept_in(neutral(), Store::in_folder(&folder, GAME, 0).limit(1));
        for key in ["Key.DownArrow", "Key.Enter"] {
            press(&mut menu, key);
        }
        press(&mut menu, "Mouse.MiddleButton");
        assert_eq!(menu.lines()[2], "> Grab Item: [Middle Click]");
        let said = menu.lines().last().unwrap().clone();
        assert!(said.contains("over the limit of 1"), "{said}");
    }

    /// K down for a while, up, and down again, by tick.
    const PUSHES: [(u64, &str, bool); 3] = [
        (5, "Key.K", true),
        (60, "Key.K", false),
        (90, "Key.K", true),
    ];

    /// What the game gets and the state hash of each tick, from these keys with these controls.
    fn run(mut drive: Drive, keys: &[(u64, &str, bool)]) -> (Vec<Input>, Vec<u64>) {
        let mut played = start(project());
        let (mut journal, mut hashes) = (vec![], vec![]);
        for tick in 0..120 {
            for (_, key, down) in keys.iter().filter(|(at, ..)| *at == tick) {
                for input in drive.key(key, *down) {
                    played.input(&input).unwrap();
                    journal.push(input);
                }
            }
            played.tick().unwrap();
            hashes.push(played.world().hash().unwrap());
        }
        (journal, hashes)
    }

    #[test]
    fn a_replay_is_the_same_whatever_the_keys_of_the_player() {
        let project = project();
        let (journal, hashes) = run(Drive::new(&project), &PUSHES);
        assert_eq!(journal.len(), 3, "{journal:?}");

        // The same run with another key, changed in the menu.
        let folder = folder("replay");
        let store = || Store::in_folder(&folder, GAME, 0);
        let mut menu = Menu::kept_in(of(&project), store());
        for key in ["Key.Enter", "Key.Numpad8"] {
            press(&mut menu, key);
        }
        assert_eq!(menu.lines()[1], "> Push: [Num 8]");
        let other: Vec<_> = PUSHES
            .iter()
            .map(|(tick, _, down)| (*tick, "Key.Numpad8", *down))
            .collect();
        let rebound = run(Drive::kept_in(&project, store()), &other);
        assert_eq!(rebound, (journal, hashes.clone()));

        // The old key with the new binding is another run: the test can tell.
        let (_, old) = run(Drive::kept_in(&project, store()), &PUSHES);
        let same = old.iter().zip(&hashes).filter(|(a, b)| a == b).count();
        assert!(same < hashes.len() / 2, "{same} of {}", hashes.len());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
