//! Where the settings of a player stay between two runs: a file in the config folder of the user,
//! or the `localStorage` of the browser. Never in the save of a game (§14).
//!
//! Each part of the settings has its own file, such as `keys` for the controls and `graphics` for
//! the quality presets, so one part that can't be read never loses another.

/// One part of the settings of one local player of one game.
#[derive(Clone, Debug)]
pub struct Store {
    #[cfg(not(target_arch = "wasm32"))]
    path: Option<std::path::PathBuf>,
    #[cfg(target_arch = "wasm32")]
    key: String,
    limit: usize,
}

impl Store {
    /// The most bytes that a part keeps, unless [`limit`](Self::limit) says otherwise. A browser
    /// gives a site about 5 MiB for all of its `localStorage`, and a console save slot can be small:
    /// settings stay far below.
    pub const LIMIT: usize = 64 * 1024;

    /// A part of the settings, such as `graphics`, beside the keys of [`new`](Self::new). The part
    /// is one name, escaped as the game is.
    #[must_use]
    pub fn part(game: &str, player: u8, part: &str) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        return Self {
            path: config_dir().map(|dir| file(&dir.join("Kepler"), game, player, part)),
            limit: Self::LIMIT,
        };
        #[cfg(target_arch = "wasm32")]
        return Self {
            key: format!("kepler/{}/{}-{player}", component(game), component(part)),
            limit: Self::LIMIT,
        };
    }

    /// A part in another folder than the one of the user, such as one of a test.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn part_in_folder(folder: &std::path::Path, game: &str, player: u8, part: &str) -> Self {
        Self {
            path: Some(file(folder, game, player, part)),
            limit: Self::LIMIT,
        }
    }

    /// The most bytes that this platform lets a part keep.
    #[must_use]
    pub fn limit(mut self, bytes: usize) -> Self {
        self.limit = bytes;
        self
    }

    /// The place of a player of a game, such as `arena` and 0. On a Mac the file is
    /// `~/Library/Application Support/Kepler/arena/keys-0.json`, on Windows under `%APPDATA%`, and
    /// elsewhere under `$XDG_CONFIG_HOME` or `~/.config`. In a browser it is the `localStorage` key
    /// `kepler/arena/keys-0`.
    ///
    /// The game is one folder name, whatever it holds: each character but an ASCII letter, a digit,
    /// `-` and `_` is written as `%` and its hex bytes, so `../x` or `/x` never leaves the folder.
    #[must_use]
    pub fn new(game: &str, player: u8) -> Self {
        Self::part(game, player, KEYS)
    }

    /// The same in another folder than the one of the user, such as one of a test.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn in_folder(folder: &std::path::Path, game: &str, player: u8) -> Self {
        Self::part_in_folder(folder, game, player, KEYS)
    }

    /// Where the file is. `None` if this machine has no config folder for the user.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn path(&self) -> Option<&std::path::Path> {
        self.path.as_deref()
    }

    /// The text that [`write`](Self::write) kept. `None` if there is none yet, it can't be read, or
    /// it is over the limit: the player then has the settings of the documents.
    #[must_use]
    pub fn read(&self) -> Option<String> {
        #[cfg(not(target_arch = "wasm32"))]
        let text = std::fs::read_to_string(self.path.as_ref()?).ok()?;
        #[cfg(target_arch = "wasm32")]
        let text = storage()?.get_item(&self.key).ok()??;
        (text.len() <= self.limit).then_some(text)
    }

    /// Keeps the text for the next run.
    ///
    /// # Errors
    /// If it is over the limit, there is no place for it, or it can't be written there.
    pub fn write(&self, text: &str) -> Result<(), String> {
        if text.len() > self.limit {
            let (size, limit) = (text.len(), self.limit);
            return Err(format!(
                "{size} bytes of settings are over the limit of {limit}"
            ));
        }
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
            // A crash in the middle then leaves the old file, never half of one. Each write has a
            // file of its own, so two runs that write at once never share one.
            let (new, mut file) = temporary(path).map_err(failed)?;
            let written = std::io::Write::write_all(&mut file, text.as_bytes())
                .and_then(|()| file.sync_all())
                .and_then(|()| std::fs::rename(&new, path));
            if written.is_err() {
                let _ = std::fs::remove_file(&new);
            }
            written.map_err(failed)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let storage = storage().ok_or("this browser keeps nothing")?;
            let failed = |e| format!("the browser didn't keep the keys: {e:?}");
            storage.set_item(&self.key, text).map_err(failed)
        }
    }
}

/// The part of the controls, whose name the keys had before there were other parts.
const KEYS: &str = "keys";

#[cfg(not(target_arch = "wasm32"))]
fn file(folder: &std::path::Path, game: &str, player: u8, part: &str) -> std::path::PathBuf {
    folder
        .join(component(game))
        .join(format!("{}-{player}.json", component(part)))
}

/// The game as one safe path component. Two games never share one: `%` is escaped too.
fn component(game: &str) -> String {
    use std::fmt::Write;
    let mut name = String::new();
    for byte in game.bytes() {
        if byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' {
            name.push(char::from(byte));
        } else {
            let _ = write!(name, "%{byte:02X}");
        }
    }
    if name.is_empty() {
        // An empty game would be the folder itself.
        name.push('%');
    }
    name
}

/// A new file next to `path`, made here and by nobody else.
#[cfg(not(target_arch = "wasm32"))]
fn temporary(path: &std::path::Path) -> std::io::Result<(std::path::PathBuf, std::fs::File)> {
    let id = std::process::id();
    let mut n = 0u32;
    loop {
        let new = path.with_extension(format!("json.{id}-{n}.new"));
        let made = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&new);
        match made {
            Ok(file) => return Ok((new, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
            Err(e) => return Err(e),
        }
    }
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
    xdg_config(set("XDG_CONFIG_HOME"), set("HOME"))
}

/// `$XDG_CONFIG_HOME`, or `$HOME/.config`. The XDG spec says to ignore a relative one: it would
/// depend on the folder the game starts in.
#[cfg(not(target_arch = "wasm32"))]
fn xdg_config(
    xdg: Option<std::path::PathBuf>,
    home: Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    let xdg = xdg.filter(|dir| dir.is_absolute());
    xdg.or_else(|| home.map(|home| home.join(".config")))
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
        let store = Store {
            path: None,
            limit: Store::LIMIT,
        };
        assert_eq!(store.read(), None);
        assert!(store.write("x").is_err());
    }

    #[test]
    fn a_game_never_leaves_the_folder() {
        let folder = std::path::Path::new("/keys");
        let absolute = if cfg!(windows) { "C:\\other" } else { "/other" };
        for game in ["../other", "..", absolute, "a/../../b", "", "."] {
            let path = Store::in_folder(folder, game, 0)
                .path()
                .unwrap()
                .to_path_buf();
            let mut parts = path.strip_prefix(folder).unwrap().components();
            let name = parts.next().unwrap();
            assert!(
                matches!(name, std::path::Component::Normal(_)),
                "{game:?} gives {}",
                path.display()
            );
            assert_eq!(
                parts.as_path(),
                std::path::Path::new("keys-0.json"),
                "{game:?}"
            );
        }
        assert_eq!(component("arena-2_b"), "arena-2_b");
        assert_eq!(component("../x"), "%2E%2E%2Fx");
        // Two games never share a folder, even one that looks escaped already.
        assert_ne!(component("a/b"), component("a%2Fb"));
    }

    #[test]
    fn two_writes_at_once_both_end_whole() {
        let folder = std::env::temp_dir().join(format!("kepler-keys-race-{}", std::process::id()));
        let store = Store::in_folder(&folder, "arena", 0);
        let path = store.path().unwrap().to_path_buf();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Temporary files of other writes are there already: this one never touches them.
        let others = [
            path.with_extension("json.new"),
            path.with_extension(format!("json.{}-0.new", std::process::id())),
        ];
        for other in &others {
            std::fs::write(other, "theirs").unwrap();
        }
        let writers: Vec<_> = ["one", "two"]
            .into_iter()
            .map(|text| {
                let store = store.clone();
                std::thread::spawn(move || store.write(&text.repeat(10_000)))
            })
            .collect();
        for writer in writers {
            writer.join().unwrap().unwrap();
        }
        let text = store.read().unwrap();
        assert!(text == "one".repeat(10_000) || text == "two".repeat(10_000));
        for other in &others {
            assert_eq!(std::fs::read_to_string(other).unwrap(), "theirs");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_relative_xdg_config_home_is_ignored() {
        use std::path::PathBuf;
        let home = || Some(PathBuf::from("/home/me"));
        let config = Some(PathBuf::from("/home/me/.config"));
        assert_eq!(xdg_config(Some("config".into()), home()), config);
        assert_eq!(xdg_config(None, home()), config);
        let absolute = PathBuf::from(if cfg!(windows) { "C:\\xdg" } else { "/xdg" });
        assert_eq!(xdg_config(Some(absolute.clone()), home()), Some(absolute));
        assert_eq!(xdg_config(Some("config".into()), None), None);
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
