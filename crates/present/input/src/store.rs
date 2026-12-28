//! Where the remaps of a player stay between two runs: a file in the config folder of the user, or
//! the `localStorage` of the browser. Never in the save of a game (§14).

/// The remaps of one local player of one game.
#[derive(Clone, Debug)]
pub struct Store {
    #[cfg(not(target_arch = "wasm32"))]
    path: Option<std::path::PathBuf>,
    #[cfg(target_arch = "wasm32")]
    key: String,
}

impl Store {
    /// The place of a player of a game, such as `arena` and 0. On a Mac the file is
    /// `~/Library/Application Support/Kepler/arena/keys-0.json`, on Windows under `%APPDATA%`, and
    /// elsewhere under `$XDG_CONFIG_HOME` or `~/.config`. In a browser it is the `localStorage` key
    /// `kepler/arena/keys-0`.
    #[must_use]
    pub fn new(game: &str, player: u8) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        return Self {
            path: config_dir().map(|dir| file(&dir.join("Kepler"), game, player)),
        };
        #[cfg(target_arch = "wasm32")]
        return Self {
            key: format!("kepler/{game}/keys-{player}"),
        };
    }

    /// The same in another folder than the one of the user, such as one of a test.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn in_folder(folder: &std::path::Path, game: &str, player: u8) -> Self {
        Self {
            path: Some(file(folder, game, player)),
        }
    }

    /// Where the file is. `None` if this machine has no config folder for the user.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn path(&self) -> Option<&std::path::Path> {
        self.path.as_deref()
    }

    /// The text that [`write`](Self::write) kept. `None` if there is none yet, or it can't be read:
    /// the player then has the keys of the documents.
    #[must_use]
    pub fn read(&self) -> Option<String> {
        #[cfg(not(target_arch = "wasm32"))]
        return std::fs::read_to_string(self.path.as_ref()?).ok();
        #[cfg(target_arch = "wasm32")]
        return storage()?.get_item(&self.key).ok()?;
    }

    /// Keeps the text for the next run.
    ///
    /// # Errors
    /// If there is no place for it, or it can't be written there.
    pub fn write(&self, text: &str) -> Result<(), String> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let path = self
                .path
                .as_ref()
                .ok_or("this machine has no config folder")?;
            let failed =
                |e: std::io::Error| format!("can't keep the keys in {}: {e}", path.display());
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder).map_err(failed)?;
            }
            // A crash in the middle then leaves the old file, never half of one.
            let new = path.with_extension("json.new");
            std::fs::write(&new, text).map_err(failed)?;
            std::fs::rename(&new, path).map_err(failed)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let storage = storage().ok_or("this browser keeps nothing")?;
            let failed = |e| format!("the browser didn't keep the keys: {e:?}");
            storage.set_item(&self.key, text).map_err(failed)
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn file(folder: &std::path::Path, game: &str, player: u8) -> std::path::PathBuf {
    folder.join(game).join(format!("keys-{player}.json"))
}

/// The folder for the settings of the user, as each system names it.
#[cfg(not(target_arch = "wasm32"))]
fn config_dir() -> Option<std::path::PathBuf> {
    use std::{env::var_os, path::PathBuf};
    let set = |name| var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        return set("APPDATA");
    }
    if cfg!(target_os = "macos") {
        return set("HOME").map(|home| home.join("Library/Application Support"));
    }
    set("XDG_CONFIG_HOME").or_else(|| set("HOME").map(|home| home.join(".config")))
}

#[cfg(target_arch = "wasm32")]
fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn the_text_comes_back_in_the_next_run() {
        let folder = std::env::temp_dir().join(format!("kepler-keys-{}", std::process::id()));
        let store = Store::in_folder(&folder, "arena", 1);
        assert_eq!(store.read(), None, "nothing yet");
        store.write("one").unwrap();
        store.write("two").unwrap();
        let again = Store::in_folder(&folder, "arena", 1);
        assert_eq!(again.read().as_deref(), Some("two"));
        assert_eq!(
            Store::in_folder(&folder, "arena", 0).read(),
            None,
            "each player has its own"
        );
        let path = folder.join("arena").join("keys-1.json");
        assert_eq!(again.path(), Some(path.as_path()));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_file_is_in_the_config_folder_of_the_user() {
        let path = Store::new("arena", 0)
            .path()
            .map(std::path::Path::to_path_buf);
        if let Some(path) = path {
            assert!(
                path.ends_with("Kepler/arena/keys-0.json"),
                "{}",
                path.display()
            );
        }
    }

    #[test]
    fn without_a_place_nothing_is_kept() {
        let store = Store { path: None };
        assert_eq!(store.read(), None);
        assert!(store.write("x").is_err());
    }

    #[test]
    fn a_folder_that_is_a_file_is_an_error() {
        let file = std::env::temp_dir().join(format!("kepler-keys-file-{}", std::process::id()));
        std::fs::write(&file, "").unwrap();
        let why = Store::in_folder(&file, "arena", 0).write("x").unwrap_err();
        assert!(why.contains("can't keep the keys"), "{why}");
        std::fs::remove_file(file).unwrap();
    }
}
