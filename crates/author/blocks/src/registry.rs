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
        Self::open_in(from, Path::new(""))
    }

    /// The same, with a folder that isn't absolute taken from `folder`. The origin is still `from`.
    ///
    /// # Errors
    /// The same.
    pub fn open_in(from: &str, folder: &Path) -> Result<Self, Refused> {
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
            (folder.join(from), None)
        };
        // It isn't quoted: it can be an address with a password and a typing error.
        if !root.is_dir() {
            return Err(Refused::one("there is no such folder"));
        }
        let blocks = root.join("blocks");
        let folder = match folder::kind(&blocks).map_err(Refused::one)? {
            Some(Kind::Folder) => blocks,
            Some(_) => return Err(Refused::one("its `blocks` isn't a folder")),
            None => root,
        };
        Ok(Self {
            origin,
            folder,
            _clone: clone,
        })
    }

    /// Whether [`Registry::open`] takes this for a git repository, and not for a folder. Also if
    /// it refuses the address.
    #[must_use]
    pub fn is_address(from: &str) -> bool {
        is_address(from) != Ok(false)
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

const SECRET: &str = "an address can't have a password or token. Let git ask its helper";

/// Whether this is an address for `git`, and not a folder.
///
/// `origin.json` keeps the address, and that file is in git. Others also see it in the list of
/// processes. So a place where a secret can be is refused, and no error quotes the text.
fn is_address(from: &str) -> Result<bool, String> {
    let (scheme, rest) = match from.split_once("://") {
        Some((scheme, rest)) => (Some(scheme), rest),
        // As in `ext::sh -c ...`, which runs a command.
        None if from.contains("::") => return Err("`::` isn't allowed in an address".into()),
        None => match from.split_once('@') {
            // `git@github.com:jbltx/kepler`
            Some((user, rest)) if rest.contains(':') && !user.contains(['/', '\\']) => (None, from),
            _ if from.is_empty() || from.starts_with('-') => {
                return Err("this is neither an address nor a folder".into());
            }
            _ => return Ok(false),
        },
    };
    if from.len() > MAX_ADDRESS || !from.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("an address has only letters of ASCII, without spaces".into());
    }
    if from.contains(['?', '#']) {
        return Err(format!("an address can't have a `?` or `#`: {SECRET}"));
    }
    let (server, path) = match scheme {
        Some("file") if rest.starts_with('/') => return Ok(true),
        Some("https" | "ssh") => rest.split_once('/').unwrap_or((rest, "")),
        None => rest.split_once(':').unwrap_or((rest, "")),
        Some(_) => return Err("an address starts with https://, ssh:// or file:///".into()),
    };
    let (user, host) = match server.rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, server),
    };
    // A password with a `/` or `:` in it can reach into the path.
    if path.contains('@')
        || user.is_some_and(|user| scheme == Some("https") || user.contains([':', '%']))
    {
        return Err(SECRET.into());
    }
    let (host, port) = host.split_once(':').unwrap_or((host, "0"));
    let has_only = |text: &str, others: &str| {
        let mut letters = text.chars();
        letters.all(|c| c.is_ascii_alphanumeric() || others.contains(c))
    };
    // With a `-` in front, `ssh` takes it for an option.
    let is_name = |text: &str| {
        text.starts_with(|c: char| c.is_ascii_alphanumeric()) && has_only(text, "-._+")
    };
    if !is_name(host) || !user.is_none_or(is_name) {
        return Err("the address has no host".into());
    }
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return Err("the port of an address is a number".into());
    }
    if !has_only(path, "/-._~+%") {
        return Err("the path of an address has only letters, digits and `/-._~+%`".into());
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

/// Runs `git`, and returns what it prints. What it complains about stays out of our errors: the
/// settings of the user can put a token into the address, and a server can redirect to one.
fn git(mut command: Command) -> Result<String, Refused> {
    command
        .stdin(Stdio::null())
        .stderr(Stdio::null())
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
        return Err(Refused::one(format!(
            "git can't read the registry ({}). Its message isn't shown, because it can have a \
             password in it. To see it, run `git ls-remote` with the address",
            output.status
        )));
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
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix has a mode to set"))]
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
            "ssh://git@example.com:22/~me/blocks",
            "https://example.com/My%20Games/_git/blocks",
            "file:///srv/me@home/blocks",
        ] {
            assert_eq!(is_address(good), Ok(true), "{good}");
        }
        for folder in [
            "../shelf",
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
            "scp://example.com:blocks",
            "https://example.com:port/blocks",
            "https://example.com:/blocks",
            "git@host/x:blocks",
        ] {
            assert!(is_address(bad).is_err(), "{bad}");
        }
        assert!(is_address(&format!("https://a/{}", "b".repeat(MAX_ADDRESS))).is_err());
    }

    #[test]
    fn an_address_with_a_secret_is_refused_and_not_quoted() {
        let long = format!("https:/me:secret@example.com/{}", "b".repeat(5_000));
        for bad in [
            "https://me:secret@example.com/blocks",
            "https://secret@example.com/blocks",
            "https://me:se/secret@example.com/blocks",
            "https://example.com/blocks.git?access_token=secret",
            "https://example.com?access_token=secret",
            "https://example.com/blocks.git#secret",
            "https://example.com/blocks;token=secret",
            "https://example.com:secret/blocks",
            "ssh://git:secret@example.com/blocks",
            "ssh://git%3Asecret@example.com/blocks",
            "ssh://git@example.com/blocks?token=secret",
            "git:secret@example.com:blocks",
            "git@example.com:blocks?token=secret",
            "git@example.com:blocks#secret",
            "file:///srv/blocks?token=secret",
            "http://me:secret@example.com/blocks",
            // With a typing error, they look like folders.
            "https:/me:secret@example.com/blocks",
            "example.com/blocks?token=secret",
            "-me:secret@example.com/blocks",
            &long,
        ] {
            let why = Registry::open(bad).err().unwrap().to_string();
            assert!(
                !why.contains("secret") && !why.contains("git can't"),
                "{why}"
            );
        }
    }
}
