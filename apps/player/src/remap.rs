//! The keys that the player changed, kept for the next run (UGAS §11.8). They stay here: the
//! simulation gets the same actions, from other keys, so no state hash changes.

use kepler_arena::Setup;
use kepler_input::{DeviceInput, Mapper, Mapping, Mode, Remapped, Store};

/// The game whose keys these are, for the place where they are kept.
pub const GAME: &str = "arena";

/// The platform of the player's mapping.
const PLATFORM: &str = "PC";

/// The input mapper of player 0, and where its remaps stay.
pub struct Remaps {
    mapper: Mapper,
    store: Option<Store>,
    action_set: String,
}

impl Remaps {
    /// The keys of the documents, and nothing kept: so a playtest presses the keys it names.
    pub fn new(setup: &Setup) -> Self {
        let mapping = Mapping::from_value(setup.input_mapping()).expect("arena checked it");
        Self {
            action_set: mapping.action_set.clone(),
            mapper: Mapper::new(vec![mapping], Some(PLATFORM)),
            store: None,
        }
    }

    /// The keys of the last run.
    pub fn kept(setup: &Setup) -> Self {
        Self::kept_in(setup, Store::new(GAME, 0))
    }

    pub fn kept_in(setup: &Setup, store: Store) -> Self {
        let mut remaps = Self::new(setup);
        remaps
            .mapper
            .load_mappings(&store.read().unwrap_or_default());
        remaps.store = Some(store);
        remaps
    }

    /// The key of now for an action and a key of the document.
    pub fn key(&self, action: &str, authored: &str) -> String {
        let Some(authored) = DeviceInput::named(authored) else {
            return authored.to_owned();
        };
        let slot = kepler_input::Slot {
            action_set: self.action_set.clone(),
            platform: Some(PLATFORM.into()),
            action: action.to_owned(),
            authored,
        };
        // An unbound key is a name that no key has, so nothing does the action.
        let current = self.mapper.current(&slot);
        current.map_or_else(String::new, |input| input.input.clone())
    }

    /// The bindings of an action with the keys of now, for a menu of keys. It leaves out those
    /// that aren't `is_rebindable`.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the key menu of the game UI (#325) reads it")
    )]
    pub fn bindings(&self, action: &str) -> Vec<kepler_input::Binding> {
        let mut bindings = self.mapper.bindings_for_action(&self.action_set, action);
        bindings.retain(|binding| binding.is_rebindable);
        bindings
    }

    /// Puts the key `new` in place of `old` for an action, such as `Fire`, `Mouse.LeftButton` and
    /// `Key.F`, and keeps it for the next run.
    ///
    /// # Errors
    /// If UGAS refuses it, or it can't be kept.
    pub fn remap(
        &mut self,
        action: &str,
        old: &str,
        new: &str,
        mode: Mode,
    ) -> crate::Result<Remapped> {
        let input = |name: &str| DeviceInput::named(name).ok_or(format!("`{name}` is no key"));
        let (old, new) = (input(old)?, input(new)?);
        let mut mapper = self.mapper.clone();
        let done = mapper.remap_binding(&self.action_set, action, &old, &new, mode);
        let done = done.map_err(|why| format!("{action} keeps {}: {why}", old.input))?;
        self.keep(mapper)?;
        Ok(done)
    }

    /// Back to the keys of the documents, also in the next run.
    ///
    /// # Errors
    /// If that can't be kept.
    pub fn reset(&mut self) -> crate::Result {
        let mut mapper = self.mapper.clone();
        mapper.reset_to_defaults(&self.action_set);
        self.keep(mapper)
    }

    /// Writes the remaps of `mapper`, and takes them only once they are written: so the keys of
    /// the game never differ from those of the next run.
    fn keep(&mut self, mapper: Mapper) -> crate::Result {
        if let Some(store) = &self.store {
            store.write(&mapper.save_mappings())?;
        }
        self.mapper = mapper;
        Ok(())
    }
}

/// Changes a key as `Fire:Mouse.LeftButton:Key.F` says, with `:swap` at the end if the action that
/// has the new key gets the old one. Says what changed.
///
/// # Errors
/// If the text isn't like that, or [`Remaps::remap`] fails.
pub fn change(remaps: &mut Remaps, text: &str) -> crate::Result<String> {
    let parts: Vec<&str> = text.split(':').collect();
    let (action, old, new, mode) = match parts[..] {
        [action, old, new] => (action, old, new, Mode::Report),
        [action, old, new, "swap"] => (action, old, new, Mode::Swap),
        _ => return Err(format!("`{text}` isn't like `Fire:Mouse.LeftButton:Key.F`").into()),
    };
    let done = remaps.remap(action, old, new, mode)?;
    let mut said = format!("{action}: {new} in place of {old}");
    for conflict in &done.conflicts {
        said += &format!("\n{} has {new} too", conflict.action);
    }
    if mode == Mode::Swap && done.changed.iter().any(|slot| slot.action != action) {
        said += &format!("\nthe action that had {new} has {old} now");
    }
    Ok(said)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::{follow::Follow, show::Controls};
    use kepler_arena::{DOCUMENTS, Input};

    fn setup() -> Setup {
        Setup::from_texts(&DOCUMENTS).unwrap()
    }

    fn folder(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("kepler-player-{name}-{}", std::process::id()))
    }

    #[test]
    fn a_changed_key_is_still_changed_after_a_restart() {
        let folder = folder("keys");
        let store = || Store::in_folder(&folder, GAME, 0);
        let setup = setup();
        let mut remaps = Remaps::kept_in(&setup, store());
        let said = change(&mut remaps, "Fire:Mouse.LeftButton:Key.F").unwrap();
        assert_eq!(said, "Fire: Key.F in place of Mouse.LeftButton");
        drop(remaps);

        // The next run.
        let mut follow = Follow::with_remaps(&setup, Remaps::kept_in(&setup, store()));
        assert_eq!(follow.key("Mouse.LeftButton", true), []);
        assert_eq!(follow.key("Key.F", true), [Input::Press("Fire".into())]);
        assert_eq!(follow.key("Key.D", true), [Input::Move([1.0, 0.0])]);

        let mut remaps = Remaps::kept_in(&setup, store());
        remaps.reset().unwrap();
        let mut follow = Follow::with_remaps(&setup, Remaps::kept_in(&setup, store()));
        assert_eq!(follow.key("Key.F", true), []);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_change_in_a_game_lets_go_of_the_old_key() {
        let setup = setup();
        let mut follow = Follow::new(&setup);
        assert_eq!(follow.key("Key.D", true), [Input::Move([1.0, 0.0])]);
        let done = follow
            .remap("Move", "Key.D", "Key.L", Mode::Report)
            .unwrap();
        assert_eq!(done, [Input::Move([0.0, 0.0])]);
        assert_eq!(follow.key("Key.L", true), [Input::Move([1.0, 0.0])]);
        let walk = follow.remaps().bindings("Move");
        let keys: Vec<_> = walk[0].inputs.iter().map(|i| i.input.as_str()).collect();
        assert_eq!(keys, ["Key.W", "Key.S", "Key.A", "Key.L"]);
    }

    #[test]
    fn report_and_swap_say_what_happened_to_the_other_action() {
        let setup = setup();
        let mut remaps = Remaps::new(&setup);
        let said = change(&mut remaps, "Reload:Key.R:Key.Space").unwrap();
        assert_eq!(
            said,
            "Reload: Key.Space in place of Key.R\nJump has Key.Space too"
        );
        let said = change(&mut remaps, "Fire:Mouse.LeftButton:Key.E:swap").unwrap();
        assert!(
            said.ends_with("the action that had Key.E has Mouse.LeftButton now"),
            "{said}"
        );
        assert_eq!(remaps.key("Interact", "Key.E"), "Mouse.LeftButton");
        assert_eq!(remaps.key("Fire", "Mouse.LeftButton"), "Key.E");
        assert_eq!(remaps.key("Fire", "Pen.Tip"), "Pen.Tip");
    }

    #[test]
    fn a_wrong_change_says_why() {
        let mut remaps = Remaps::new(&setup());
        for (text, why) in [
            ("Fire:Key.F", "isn't like"),
            ("Fire:Mouse.LeftButton:Key.F:twice", "isn't like"),
            ("Fire:Mouse.LeftButton:Pen.Tip", "is no key"),
            ("Fire:Key.Q:Key.F", "Fire keeps Key.Q: no binding"),
            (
                "Fire:Mouse.LeftButton:Key.Nothing",
                "no device has this input",
            ),
        ] {
            let error = change(&mut remaps, text).unwrap_err().to_string();
            assert!(error.contains(why), "{text}: {error}");
        }
    }

    #[test]
    fn a_change_that_cant_be_kept_is_an_error() {
        let file = folder("not-a-folder");
        std::fs::write(&file, "").unwrap();
        let setup = setup();
        let mut remaps = Remaps::kept_in(&setup, Store::in_folder(&file, GAME, 0));
        assert!(change(&mut remaps, "Fire:Mouse.LeftButton:Key.F").is_err());
        assert_eq!(remaps.key("Fire", "Mouse.LeftButton"), "Mouse.LeftButton");

        // A reset that can't be kept keeps the keys of now too.
        let kept = remaps.store.take();
        change(&mut remaps, "Fire:Mouse.LeftButton:Key.F").unwrap();
        remaps.store = kept;
        assert!(remaps.reset().is_err());
        assert_eq!(remaps.key("Fire", "Mouse.LeftButton"), "Key.F");
        std::fs::remove_file(file).unwrap();
    }
}
