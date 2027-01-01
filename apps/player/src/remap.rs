//! The keys that the player changed, kept for the next run (UGAS §11.8). They stay here: the
//! simulation gets the same actions, from other keys, so no state hash changes.

use kepler_input::{DeviceInput, Mapper, Mapping, Mode, Remapped, Store};

/// The platform of the player's mapping.
const PLATFORM: &str = "PC";

/// The input mapper of player 0, and where its remaps stay.
pub struct Remaps {
    mapper: Mapper,
    store: Option<Store>,
    action_set: String,
    /// The platform of the project's mapping: a remap is kept under it, `None` included.
    platform: Option<String>,
}

impl Remaps {
    /// The keys of the project's `mapping`, and nothing kept: so a playtest presses the keys it
    /// names.
    pub fn new(mapping: Mapping) -> Self {
        Self {
            action_set: mapping.action_set.clone(),
            platform: mapping.platform.clone(),
            mapper: Mapper::new(vec![mapping], Some(PLATFORM)),
            store: None,
        }
    }

    /// The keys of the last run of the project named `game`.
    pub fn kept(mapping: Mapping, game: &str) -> Self {
        Self::kept_in(mapping, Store::new(game, 0))
    }

    pub fn kept_in(mapping: Mapping, store: Store) -> Self {
        let mut remaps = Self::new(mapping);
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
            platform: self.platform.clone(),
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
    use crate::menu::{TEST_DOCUMENTS, documents};

    /// The name that the tests keep their keys under.
    const GAME: &str = "neutral";

    fn mapping() -> Mapping {
        documents(&[TEST_DOCUMENTS]).mappings.remove(0)
    }

    fn folder(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("kepler-player-{name}-{}", std::process::id()))
    }

    #[test]
    fn a_changed_key_is_still_changed_after_a_restart() {
        let folder = folder("keys");
        let store = || Store::in_folder(&folder, GAME, 0);
        let mut remaps = Remaps::kept_in(mapping(), store());
        let said = change(&mut remaps, "Grab:Mouse.LeftButton:Key.F").unwrap();
        assert_eq!(said, "Grab: Key.F in place of Mouse.LeftButton");
        drop(remaps);

        // The next run.
        let remaps = Remaps::kept_in(mapping(), store());
        assert_eq!(remaps.key("Grab", "Mouse.LeftButton"), "Key.F");
        assert_eq!(remaps.key("Move", "Key.D"), "Key.D");

        let mut remaps = Remaps::kept_in(mapping(), store());
        remaps.reset().unwrap();
        let remaps = Remaps::kept_in(mapping(), store());
        assert_eq!(remaps.key("Grab", "Mouse.LeftButton"), "Mouse.LeftButton");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_bindings_have_the_keys_of_now() {
        let mut remaps = Remaps::new(mapping());
        remaps
            .remap("Move", "Key.D", "Key.L", Mode::Report)
            .unwrap();
        let walk = remaps.bindings("Move");
        let keys: Vec<_> = walk[0].inputs.iter().map(|i| i.input.as_str()).collect();
        assert_eq!(keys, ["Key.W", "Key.S", "Key.A", "Key.L"]);
        assert_eq!(remaps.key("Move", "Key.D"), "Key.L");
    }

    #[test]
    fn report_and_swap_say_what_happened_to_the_other_action() {
        let mut remaps = Remaps::new(mapping());
        let said = change(&mut remaps, "Drop:Key.R:Key.Space").unwrap();
        assert_eq!(
            said,
            "Drop: Key.Space in place of Key.R\nJump has Key.Space too"
        );
        let said = change(&mut remaps, "Grab:Mouse.LeftButton:Key.E:swap").unwrap();
        assert!(
            said.ends_with("the action that had Key.E has Mouse.LeftButton now"),
            "{said}"
        );
        assert_eq!(remaps.key("Wave", "Key.E"), "Mouse.LeftButton");
        assert_eq!(remaps.key("Grab", "Mouse.LeftButton"), "Key.E");
        assert_eq!(remaps.key("Grab", "Pen.Tip"), "Pen.Tip");
    }

    #[test]
    fn a_mapping_of_every_platform_gives_its_changed_keys() {
        let mut every = mapping();
        every.platform = None;
        let mut remaps = Remaps::new(every);
        change(&mut remaps, "Grab:Mouse.LeftButton:Key.F").unwrap();
        assert_eq!(remaps.key("Grab", "Mouse.LeftButton"), "Key.F");
    }

    #[test]
    fn a_wrong_change_says_why() {
        let mut remaps = Remaps::new(mapping());
        for (text, why) in [
            ("Grab:Key.F", "isn't like"),
            ("Grab:Mouse.LeftButton:Key.F:twice", "isn't like"),
            ("Grab:Mouse.LeftButton:Pen.Tip", "is no key"),
            ("Grab:Key.Q:Key.F", "Grab keeps Key.Q: no binding"),
            (
                "Grab:Mouse.LeftButton:Key.Nothing",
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
        let mut remaps = Remaps::kept_in(mapping(), Store::in_folder(&file, GAME, 0));
        assert!(change(&mut remaps, "Grab:Mouse.LeftButton:Key.F").is_err());
        assert_eq!(remaps.key("Grab", "Mouse.LeftButton"), "Mouse.LeftButton");

        // A reset that can't be kept keeps the keys of now too.
        let kept = remaps.store.take();
        change(&mut remaps, "Grab:Mouse.LeftButton:Key.F").unwrap();
        remaps.store = kept;
        assert!(remaps.reset().is_err());
        assert_eq!(remaps.key("Grab", "Mouse.LeftButton"), "Key.F");
        std::fs::remove_file(file).unwrap();
    }
}
