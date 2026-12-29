//! The controls menu of arena, with only the public API of `kepler-input`: an example for any
//! game. Up and Down choose an action, Left and Right one of its slots, Enter listens for the new
//! input, Backspace unbinds, R resets the action and Escape cancels a capture. Each change is
//! kept for the next run, where [`Remaps::kept`](crate::remap::Remaps::kept) reads it.

use kepler_arena::DOCUMENTS;
use kepler_content::{Format, check};
use kepler_input::{Controls, DeviceInput, Documents, Listen, Look, Mode, Row, Slot, Store};

/// The game and platform of the keys, as [`remap`](crate::remap) has them.
const GAME: &str = "arena";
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

/// The input documents of arena.
fn documents() -> Documents {
    let reports = DOCUMENTS.iter().filter_map(|(name, text)| {
        let report = check(name, text, Format::of(name)?);
        Some(report.documents)
    });
    Documents::read(&reports.flatten().collect::<Vec<_>>())
}

impl Menu {
    /// With the keys of the documents, and nothing kept.
    pub fn new() -> Self {
        let controls = Controls::new(documents(), Some(PLATFORM));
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

    /// With the keys of the last run, and a change kept for the next.
    pub fn kept() -> Self {
        Self::kept_in(Store::new(GAME, 0))
    }

    pub fn kept_in(store: Store) -> Self {
        let mut menu = Self::new();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{follow::Follow, remap::Remaps, show::Controls as _};
    use kepler_arena::{Arena, Input, Setup};
    use kepler_replay::Game as _;

    fn folder(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("kepler-menu-{name}-{}", std::process::id()))
    }

    fn press(menu: &mut Menu, key: &str) {
        menu.key(key, true);
        menu.key(key, false);
    }

    #[test]
    fn the_menu_shows_the_actions_with_their_prompts() {
        let menu = Menu::new();
        assert_eq!(
            menu.lines(),
            [
                "On Foot",
                "> Move: [W] S A D",
                "  Look: Mouse Left/Right Mouse Up/Down",
                "  Fire Weapon: Left Click",
                "  Aim Down Sights: Right Click",
                "  Reload: R",
                "  Jump: Space",
                "  Sprint: Left Shift",
                "  Interact: E",
                "  Cycle Weapon: Wheel",
            ]
        );
    }

    #[test]
    fn a_key_changed_in_the_menu_moves_the_action_in_the_game() {
        let folder = folder("rebind");
        let store = || Store::in_folder(&folder, GAME, 0);
        let mut menu = Menu::kept_in(store());
        press(&mut menu, "Key.DownArrow");
        press(&mut menu, "Key.DownArrow");
        menu.key("Key.Enter", true);
        assert_eq!(menu.lines()[3], "> Fire Weapon: [press a key]");
        // The release of the Enter that opened it binds nothing, nor does a key: Fire is on the
        // mouse.
        menu.key("Key.Enter", false);
        menu.key("Key.F", true);
        menu.key("Mouse.MiddleButton", true);
        assert_eq!(menu.lines()[3], "> Fire Weapon: [Middle Click]");
        assert_eq!(menu.lines().last().unwrap(), "Fire Weapon: Middle Click");

        // Move's D goes to L, and the game, in the next run, walks with L.
        press(&mut menu, "Key.UpArrow");
        press(&mut menu, "Key.UpArrow");
        for _ in 0..4 {
            press(&mut menu, "Key.RightArrow");
        }
        press(&mut menu, "Key.Enter");
        press(&mut menu, "Key.L");
        assert_eq!(menu.lines()[1], "> Move: W S A [L]");
        let setup = Setup::from_texts(&DOCUMENTS).unwrap();
        let mut follow = Follow::with_remaps(&setup, Remaps::kept_in(&setup, store()));
        assert_eq!(follow.key("Key.L", true), [Input::Move([1.0, 0.0])]);
        assert_eq!(
            follow.key("Mouse.MiddleButton", true),
            [Input::Press("Fire".into())]
        );
        assert_eq!(follow.key("Mouse.LeftButton", true), []);

        // Kept for the next menu too, and R puts the keys of the game back.
        let mut menu = Menu::kept_in(store());
        assert_eq!(menu.lines()[1], "> Move: [W] S A L");
        press(&mut menu, "Key.R");
        assert_eq!(menu.lines()[1], "> Move: [W] S A D");
        assert_eq!(
            menu.lines().last().unwrap(),
            "Move has the keys of the game again"
        );
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_capture_cancels_times_out_unbinds_and_says_conflicts() {
        let mut menu = Menu::new();
        press(&mut menu, "Key.Enter");
        press(&mut menu, "Key.Escape");
        assert_eq!(menu.lines().last().unwrap(), "nothing changed");
        assert_eq!(menu.lines()[1], "> Move: [W] S A D");

        press(&mut menu, "Key.Enter");
        menu.wait(4.0);
        assert_eq!(menu.lines()[1], "> Move: [press a key] S A D");
        menu.wait(1.0);
        assert_eq!(menu.lines().last().unwrap(), "no key came, nothing changed");

        // Reload on Space: Jump keeps it, and the menu says so.
        for _ in 0..4 {
            press(&mut menu, "Key.DownArrow");
        }
        press(&mut menu, "Key.Enter");
        press(&mut menu, "Key.Space");
        assert_eq!(menu.lines()[5], "> Reload: [Space]");
        assert_eq!(
            menu.lines().last().unwrap(),
            "Reload: Space, and Jump has Space too"
        );

        press(&mut menu, "Key.Backspace");
        assert_eq!(menu.lines()[5], "> Reload: [-]");
        assert_eq!(menu.lines().last().unwrap(), "Reload has no key there now");
        assert_eq!(menu.controls().conflicts("OnFoot", "Jump"), []);
    }

    #[test]
    fn a_rebind_that_cant_be_kept_says_so() {
        let folder = folder("full");
        let mut menu = Menu::kept_in(Store::in_folder(&folder, GAME, 0).limit(1));
        for key in ["Key.DownArrow", "Key.DownArrow", "Key.Enter"] {
            press(&mut menu, key);
        }
        press(&mut menu, "Mouse.MiddleButton");
        assert_eq!(menu.lines()[3], "> Fire Weapon: [Middle Click]");
        let said = menu.lines().last().unwrap().clone();
        assert!(said.contains("over the limit of 1"), "{said}");
    }

    /// The keys of a short fight with the documents' keys, by tick.
    const FIGHT: [(u64, &str, bool); 6] = [
        (3, "Mouse.LeftButton", true),
        (4, "Mouse.LeftButton", false),
        (5, "Key.D", true),
        (60, "Key.W", true),
        (90, "Key.D", false),
        (120, "Key.W", false),
    ];

    /// What the game gets and the state hash of each tick, from these keys with these remaps.
    fn fight(remaps: Remaps, keys: &[(u64, &str, bool)]) -> (Vec<Input>, Vec<u64>) {
        let setup = std::sync::Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        let mut follow = Follow::with_remaps(&setup, remaps);
        let mut arena = Arena::new(&setup, 7);
        let (mut journal, mut hashes) = (vec![], vec![]);
        for tick in 0..180 {
            for (_, key, down) in keys.iter().filter(|(at, ..)| *at == tick) {
                for input in follow.key(key, *down) {
                    arena.input(&input).unwrap();
                    journal.push(input);
                }
            }
            arena.tick().unwrap();
            hashes.push(arena.world().hash().unwrap());
        }
        (journal, hashes)
    }

    #[test]
    fn a_replay_is_the_same_whatever_the_keys_of_the_player() {
        let setup = Setup::from_texts(&DOCUMENTS).unwrap();
        let (journal, hashes) = fight(Remaps::new(&setup), &FIGHT);
        assert!(
            journal.contains(&Input::Press("Fire".into())),
            "{journal:?}"
        );

        // The same fight with other keys, changed in the menu.
        let folder = folder("replay");
        let store = || Store::in_folder(&folder, GAME, 0);
        let mut menu = Menu::kept_in(store());
        let fire = [
            "Key.DownArrow",
            "Key.DownArrow",
            "Key.Enter",
            "Mouse.RightButton",
        ];
        for key in fire {
            press(&mut menu, key);
        }
        for key in ["Key.UpArrow", "Key.UpArrow", "Key.Enter", "Key.Numpad8"] {
            press(&mut menu, key);
        }
        assert_eq!(menu.lines()[3], "  Fire Weapon: Right Click");
        assert_eq!(menu.lines()[1], "> Move: [Num 8] S A D");
        let other: Vec<_> = FIGHT
            .iter()
            .map(|(tick, key, down)| {
                let key = match *key {
                    "Mouse.LeftButton" => "Mouse.RightButton",
                    "Key.W" => "Key.Numpad8",
                    key => key,
                };
                (*tick, key, *down)
            })
            .collect();
        let rebound = fight(Remaps::kept_in(&setup, store()), &other);
        assert_eq!(rebound, (journal, hashes.clone()));

        // The old keys with the new bindings are another fight: the test can tell.
        let (_, old) = fight(Remaps::kept_in(&setup, store()), &FIGHT);
        let same = old.iter().zip(&hashes).filter(|(a, b)| a == b).count();
        assert!(same < hashes.len() / 2, "{same} of {}", hashes.len());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
