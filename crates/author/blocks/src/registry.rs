//! Where blocks come from: a folder, or a git repository.
//!
//! A repository is cloned with the `git` program into a new folder that goes away afterwards. The
//! address comes from a person, but also from `origin.json`, which came with the game. So it is
//! checked as if a stranger wrote it: `git` can run commands for some addresses, and takes a text
//! with a `-` in front for an option.

use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio, id},
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};

use crate::folder::{self, Kind};
use crate::manifest::is_name;
use crate::{Block, Origin, Refused};

/// The most entries of a registry.
const MOST: usize = 1_000;
const MAX_ADDRESS: usize = 1_000;

/// Blocks in a folder, each in a folder with its name. If there is a folder `blocks`, they are in
/// there, so that the repository of a game or an engine can also be a registry.
pub struct Registry {
    origin: Origin,
    folder: PathBuf,
    /// Removes the clone at the end.
    _clone: Option<Temporary>,
}

impl Registry {
    /// Opens a folder, or clones a repository from an `https://`, `ssh://` or `file://` address, or
    /// one like `git@github.com:jbltx/kepler`. It takes the newest commit of the main branch.
    ///
    /// # Errors
    /// If the address isn't allowed, or there is nothing.
    pub fn open(from: &str) -> Result<Self, Refused> {
        let mut origin = Origin {
            from: from.into(),
            commit: None,
        };
        let (root, clone) = if is_address(from).map_err(Refused::one)? {
            let clone = Temporary::new().map_err(|e| Refused::one(e.to_string()))?;
            let root = clone.0.join("clone");
            git(clone_command(from, &root))?;
            let mut head = Command::new("git");
            head.arg("-C").arg(&root).args(["rev-parse", "HEAD"]);
            origin.commit = Some(git(head)?.trim().into());
            (root, Some(clone))
        } else {
            (PathBuf::from(from), None)
        };
        let blocks = root.join("blocks");
        let folder = match folder::kind(&blocks).map_err(Refused::one)? {
            Some(Kind::Folder) => blocks,
            Some(_) => return Err(Refused::one("its `blocks` isn't a folder")),
            None if root.is_dir() => root,
            None => return Err(Refused::one(format!("there is no folder {from:?}"))),
        };
        Ok(Self {
            origin,
            folder,
            _clone: clone,
        })
    }

    #[must_use]
    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    /// The names of the folders that have a `block.toml`, sorted.
    ///
    /// # Errors
    /// If the folder can't be read or has too much in it.
    pub fn names(&self) -> Result<Vec<String>, Refused> {
        let fail = |e: io::Error| Refused::one(e.to_string());
        let mut names = vec![];
        for (count, entry) in fs::read_dir(&self.folder).map_err(fail)?.enumerate() {
            if count == MOST {
                return Err(Refused::one(format!("it has more than {MOST} entries")));
            }
            let entry = entry.map_err(fail)?;
            // Something else than a block can have any name.
            let name = entry.file_name().into_string().ok().filter(|n| is_name(n));
            let is_folder = entry.file_type().map_err(fail)?.is_dir();
            if let Some(name) = name.filter(|_| is_folder)
                && folder::kind(&entry.path().join(crate::block::MANIFEST)) == Ok(Some(Kind::File))
            {
                names.push(name);
            }
        }
        names.sort_unstable();
        Ok(names)
    }

    /// # Errors
    /// If there is no such block, or it can't be used.
    pub fn read(&self, name: &str) -> Result<Block, Refused> {
        // Before it becomes a part of a path.
        if !is_name(name) {
            return Err(Refused::one(format!(
                "{name:?} can't be the name of a block"
            )));
        }
        let folder = self.folder.join(name);
        if folder::kind(&folder).map_err(Refused::one)?.is_none() {
            return Err(Refused::one(format!("there is no block `{name}`")));
        }
        let block = Block::read(&folder)?;
        if block.manifest.name != name {
            let other = &block.manifest.name;
            let why = format!("the block in the folder `{name}` says that it is `{other}`");
            return Err(Refused::one(why));
        }
        Ok(block)
    }
}

/// Whether this is an address for `git`, and not a folder.
fn is_address(from: &str) -> Result<bool, String> {
    let is_host = |text: &str| text.starts_with(|c: char| c.is_ascii_alphanumeric());
    let (scheme, rest) = match from.split_once("://") {
        Some((scheme, rest)) => (scheme, rest),
        // As in `ext::sh -c ...`, which runs a command.
        None if from.contains("::") => return Err("`::` isn't allowed in an address".into()),
        None => match from.split_once('@') {
            // `git@github.com:jbltx/kepler`
            Some((user, rest)) if rest.contains(':') && !user.contains(['/', '\\']) => {
                ("ssh", from)
            }
            _ if from.is_empty() || from.starts_with('-') => {
                return Err(format!("{from:?} is neither an address nor a folder"));
            }
            _ => return Ok(false),
        },
    };
    if from.len() > MAX_ADDRESS || !from.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("an address has only letters of ASCII, without spaces".into());
    }
    let (user, host) = match rest.split('/').next().unwrap_or_default().rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, rest),
    };
    match scheme {
        "file" if rest.starts_with('/') => return Ok(true),
        "https" | "ssh" => {}
        _ => return Err("an address starts with https://, ssh:// or file:///".into()),
    }
    // `origin.json` keeps the address, and that file is in git.
    if user.is_some_and(|user| scheme == "https" || user.contains(':')) {
        return Err("an address can't have a password or token. Let git ask its helper".into());
    }
    if !is_host(host) || !user.is_none_or(is_host) {
        return Err("the address has no host".into());
    }
    Ok(true)
}

fn clone_command(from: &str, to: &Path) -> Command {
    let mut command = Command::new("git");
    command
        // Nothing of the repository or of a template runs.
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
        ])
        // The texts as they are in the repository, on each platform.
        .args(["-c", "core.autocrlf=false"])
        .args([
            "clone",
            "--quiet",
            "--depth=1",
            "--single-branch",
            "--no-tags",
        ])
        .args(["--no-recurse-submodules", "--template=", "--"])
        .arg(from)
        .arg(to);
    command
}

/// Runs `git`, and returns what it prints.
fn git(mut command: Command) -> Result<String, Refused> {
    command
        .stdin(Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0")
        // Also for an address that the git settings of the user put in place of ours.
        .env("GIT_ALLOW_PROTOCOL", "https:ssh:file")
        .env("GIT_LFS_SKIP_SMUDGE", "1");
    // Git sets these for its hooks, and `kepler` can run in one. They name another repository.
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
    ] {
        command.env_remove(name);
    }
    let output = command
        .output()
        .map_err(|e| Refused::one(format!("can't run git: {e}")))?;
    if !output.status.success() {
        let why = String::from_utf8_lossy(&output.stderr);
        return Err(Refused::one(format!("git: {}", why.trim())));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// A new folder that goes away at the end.
struct Temporary(PathBuf);

impl Temporary {
    fn new() -> io::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        loop {
            let name = format!("kepler-registry-{}-{}", id(), NEXT.fetch_add(1, Relaxed));
            let path = env::temp_dir().join(name);
            // Not one that is there: somebody else could have made it, or a link.
            match private_folder(&path) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                made => return made.map(|()| Self(path)),
            }
        }
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn private_folder(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_harmless_addresses_reach_git() {
        for good in [
            "https://github.com/jbltx/kepler",
            "https://example.com:8443/blocks.git",
            "ssh://git@example.com/blocks",
            "git@github.com:jbltx/kepler.git",
            "file:///srv/blocks",
        ] {
            assert_eq!(is_address(good), Ok(true), "{good}");
        }
        for folder in [
            "../blocks",
            "/srv/blocks",
            "blocks",
            "a@b/blocks",
            "C:\\blocks",
        ] {
            assert_eq!(is_address(folder), Ok(false), "{folder}");
        }
        for bad in [
            "",
            "--upload-pack=touch /tmp/x",
            "ext::sh -c touch% /tmp/x",
            "ext::sh://x",
            "fd::7",
            "http://example.com/blocks",
            "git://example.com/blocks",
            "https://user:secret@example.com/blocks",
            "https://token@example.com/blocks",
            "ssh://git:secret@example.com/blocks",
            "ssh://-oProxyCommand=x/blocks",
            "ssh://git@-oProxyCommand=x/blocks",
            "-oProxyCommand=x@example.com:blocks",
            "git@-oProxyCommand=x:blocks",
            "https:///blocks",
            "https://exa mple.com/blocks",
            "https://example.com/\u{1b}[2J",
            "https://ex\u{e4}mple.com/blocks",
            "file://host/blocks",
        ] {
            assert!(is_address(bad).is_err(), "{bad}");
        }
        assert!(is_address(&format!("https://a/{}", "b".repeat(MAX_ADDRESS))).is_err());
    }
}
