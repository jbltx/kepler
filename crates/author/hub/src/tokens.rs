//! The tokens of agents. Each one belongs to one agent, and says who that is.
//!
//! The owner of a project makes a token with `kepler hub token add`, which shows it once. The hub
//! keeps only its SHA-256, in `.kepler/local/tokens.json`. A token has 256 random bits, so nobody can
//! find it from there, also without a slow hash.
//!
//! **Withdrawn tokens.** The commands only change the file. A hub that runs looks into it before each
//! call and each reply, so a withdrawn token stops at once. It ends the open connections about a
//! second later. If the file can't be read, no new connection gets in. One that is open keeps going
//! for [`GRACE`] with the tokens that the hub read last, so that a short problem of the disk or a lack
//! of file handles doesn't end them all. The hub says why on stderr, and tries again at each look.
//!
//! **A project from a stranger** can bring a file with tokens that the stranger knows. The hub refuses
//! one that other users can read, and git gives a file those rights. An archive can keep the
//! rights of a file, so look at `kepler hub token list` before you let others reach the hub.

use std::{
    collections::BTreeSet,
    fs::{self, File, TryLockError},
    io::{self, ErrorKind, Read},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use kepler_protocol::{
    AgentId, SessionId,
    hub::{Call, Code, FromHub, Refusal, Request},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    CONFIG, Config, Hub,
    private::{is_same, open_lock, private_folder, secret, write_private},
};

const FOLDERS: [&str; 2] = [".kepler", ".kepler/local"];
const TOKENS: &str = ".kepler/local/tokens.json";
const LOCK: &str = ".kepler/local/tokens.lock";
/// How a token begins, so that people and scanners for secrets know one.
const START: &str = "kepler_";
/// The most bytes that a file with tokens can have.
const MAX_FILE: u64 = 1 << 20;
/// How long a command waits for another one that changes the tokens. That takes milliseconds.
const PATIENCE: Duration = Duration::from_secs(5);
const TOO_LARGE: &str = "the file would have more than 1 MiB";
/// How long an open connection outlives a file that can't be read.
pub(crate) const GRACE: Duration = Duration::from_secs(10);
/// Why a connection ends.
pub(crate) const WITHDRAWN: &str = "the token was withdrawn";
pub(crate) const UNREADABLE: &str = "the hub can't read its tokens";

/// What an agent shows to a hub. It has no `Debug` and no `Display`, so that no message can show it by
/// accident.
#[derive(Clone)]
pub struct Token(String);

impl Token {
    fn new() -> io::Result<Self> {
        Ok(Self(format!("{START}{}{}", secret()?, secret()?)))
    }

    /// Takes the token of an agent from the text of a variable, or else from a file. `None` if there
    /// is neither. Never take one from an argument: other users can see those.
    ///
    /// # Errors
    /// If it isn't a token, or if other users can read the file.
    pub fn find(text: Option<String>, file: Option<&Path>) -> Result<Option<Self>, String> {
        let (text, from) = match (text, file) {
            (Some(_), Some(_)) => {
                return Err("there is a token and also a file with one. Give only one".into());
            }
            (Some(text), None) => (text, "the token".into()),
            (None, Some(file)) => {
                let from = format!("the token in {}", file.display());
                let text = read_private(file).map_err(|e| format!("{from}: {e}"))?;
                (text, from)
            }
            (None, None) => return Ok(None),
        };
        let text = text.trim();
        let rest = text.strip_prefix(START).unwrap_or_default();
        if rest.len() != 64 || !rest.bytes().all(|b| b.is_ascii_hexdigit()) {
            // Not the text, which could be another secret.
            return Err(format!("{from} isn't one of `kepler hub token add`"));
        }
        Ok(Some(Self(text.into())))
    }

    /// The secret itself.
    #[must_use]
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

/// Reads a file, unless other users can too.
pub(crate) fn read_private(file: &Path) -> io::Result<String> {
    // Opening a pipe would wait for somebody to write into it.
    if !fs::metadata(file)?.is_file() {
        return Err(io::Error::other("this isn't a file"));
    }
    let open = File::open(file)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if open.metadata()?.permissions().mode() & 0o077 != 0 {
            let why = "other users can read this file. Only you may: chmod 600";
            return Err(io::Error::other(why));
        }
    }
    let mut text = String::new();
    open.take(MAX_FILE + 1).read_to_string(&mut text)?;
    // Half of a file could look like a damaged one.
    if text.len() as u64 > MAX_FILE {
        return Err(io::Error::other(TOO_LARGE));
    }
    Ok(text)
}

/// The SHA-256 of a token.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
struct Hash(String);

impl Hash {
    fn of(token: &str) -> Self {
        let hash = Sha256::digest(token.as_bytes());
        Self(hash.iter().map(|byte| format!("{byte:02x}")).collect())
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    tokens: Vec<Entry>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    agent: AgentId,
    sha256: Hash,
}

/// Proof that somebody showed the token of an agent.
#[derive(Clone)]
pub(crate) struct Badge {
    pub agent: AgentId,
    hash: Hash,
}

/// The tokens of one project.
pub struct Tokens {
    project: PathBuf,
    last: Mutex<Last>,
}

/// What the hub read last.
#[derive(Default)]
struct Last {
    /// The hashes of the last file that could be read.
    good: Vec<Entry>,
    /// Since when the file can't be read.
    broken: Option<Instant>,
}

impl Tokens {
    #[must_use]
    pub fn of(project: &Path) -> Self {
        Self {
            project: project.into(),
            last: Mutex::default(),
        }
    }

    /// Makes the token of an agent. This is the only time that anybody sees it.
    ///
    /// # Errors
    /// If the agent has one already, or isn't in `.kepler/hub.json`, or if the disk fails.
    pub fn add(&self, agent: &AgentId) -> Result<Token, String> {
        let config = Config::read(&self.project)?;
        if !config.members.iter().any(|member| member.agent == *agent) {
            return Err(format!("{CONFIG} has no {agent}. Add it there first"));
        }
        let token = Token::new().map_err(|e| format!("this machine has no randomness: {e}"))?;
        self.change(|tokens| {
            if tokens.iter().any(|entry| entry.agent == *agent) {
                return Err(format!(
                    "{agent} has a token already. Withdraw it first: kepler hub token remove {agent}"
                ));
            }
            tokens.push(Entry {
                agent: agent.clone(),
                sha256: Hash::of(token.reveal()),
            });
            Ok(())
        })?;
        Ok(token)
    }

    /// Withdraws the token of an agent.
    ///
    /// # Errors
    /// If it has none, or if the disk fails. Then the token may still be right.
    pub fn remove(&self, agent: &AgentId) -> Result<(), String> {
        self.change(|tokens| {
            let before = tokens.len();
            tokens.retain(|entry| entry.agent != *agent);
            if tokens.len() == before {
                return Err(format!("{agent} has no token"));
            }
            Ok(())
        })
    }

    /// Who has a token.
    ///
    /// # Errors
    /// If the file can't be used.
    pub fn agents(&self) -> Result<BTreeSet<AgentId>, String> {
        let stored = self.read()?;
        Ok(stored.tokens.into_iter().map(|e| e.agent).collect())
    }

    /// Whose token this is.
    pub(crate) fn check(&self, shown: &str) -> Option<Badge> {
        let hash = Hash::of(shown);
        // A new connection can wait while the file can't be read.
        let (last, read) = self.look();
        read.ok()?;
        find(&last.good, &hash)
    }

    /// Whether nobody withdrew the token since. Gives why not.
    pub(crate) fn is_valid(&self, badge: &Badge) -> Result<(), &'static str> {
        self.is_valid_at(badge, Instant::now())
    }

    fn is_valid_at(&self, badge: &Badge, now: Instant) -> Result<(), &'static str> {
        let (mut last, read) = self.look();
        if let Err(why) = read {
            let since = *last.broken.get_or_insert_with(|| {
                // Once, and not for each connection and each second.
                eprintln!("{why}. Open connections end in {}s", GRACE.as_secs());
                now
            });
            if now.saturating_duration_since(since) >= GRACE {
                return Err(UNREADABLE);
            }
        }
        if find(&last.good, &badge.hash).is_some_and(|found| found.agent == badge.agent) {
            Ok(())
        } else {
            Err(WITHDRAWN)
        }
    }

    /// Reads the file and keeps what it found. It reads while it holds `last`, so that an older read
    /// can't replace a newer one, which could bring back a withdrawn token.
    fn look(&self) -> (MutexGuard<'_, Last>, Result<(), String>) {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let read = self.read().map(|stored| {
            last.broken = None;
            last.good = stored.tokens;
        });
        (last, read)
    }

    fn read(&self) -> Result<Stored, String> {
        self.refuse_links()?;
        let text = match read_private(&self.project.join(TOKENS)) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Stored::default()),
            text => text.map_err(|e| format!("{TOKENS}: {e}"))?,
        };
        serde_json::from_str(&text).map_err(|e| format!("{TOKENS} is damaged: {e}"))
    }

    fn change(
        &self,
        change: impl FnOnce(&mut Vec<Entry>) -> Result<(), String>,
    ) -> Result<(), String> {
        self.refuse_links()?;
        // Two commands at once must not undo each other.
        let _lock = self.lock(PATIENCE).map_err(|e| format!("{LOCK}: {e}"))?;
        let mut stored = self.read()?;
        change(&mut stored.tokens)?;
        let text = serde_json::to_vec(&stored).map_err(|e| e.to_string())?;
        // The hub couldn't read it any more, and then no token would be right.
        if text.len() as u64 > MAX_FILE {
            return Err(format!("{TOKENS}: {TOO_LARGE}"));
        }
        let written = write_private(&self.project.join(TOKENS), &text);
        written.map_err(|e| format!("{TOKENS}: {e}"))
    }

    /// Gives up in the end. Whoever withdraws a token must hear that it still works.
    fn lock(&self, patience: Duration) -> io::Result<File> {
        let local = private_folder(&self.project)?;
        // A hub does the same, but maybe there was none yet.
        write_private(&local.join(".gitignore"), b"*\n")?;
        let lock = open_lock(&self.project.join(LOCK))?;
        let end = Instant::now() + patience;
        loop {
            match lock.try_lock() {
                Ok(()) => return Ok(lock),
                Err(TryLockError::Error(e)) => return Err(e),
                Err(TryLockError::WouldBlock) if Instant::now() >= end => {
                    return Err(io::Error::new(
                        ErrorKind::ResourceBusy,
                        "another program holds this file, so no token changed. End that program, \
                         then try again",
                    ));
                }
                Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(20)),
            }
        }
    }

    /// A project from a stranger must not send us to files somewhere else.
    fn refuse_links(&self) -> Result<(), String> {
        for name in FOLDERS.into_iter().chain([TOKENS, LOCK]) {
            let found = fs::symlink_metadata(self.project.join(name));
            if found.is_ok_and(|found| found.is_symlink()) {
                return Err(format!("{name} is a link. Remove it"));
            }
        }
        Ok(())
    }
}

/// Looks at all of them, so the time doesn't say which one it was.
fn find(entries: &[Entry], hash: &Hash) -> Option<Badge> {
    let mut found = None;
    for entry in entries {
        if is_same(entry.sha256.0.as_bytes(), hash.0.as_bytes()) {
            found = Some(Badge {
                agent: entry.agent.clone(),
                hash: entry.sha256.clone(),
            });
        }
    }
    found
}

impl Hub {
    /// Refuses a call in the name of somebody else than the agent whose token the caller has.
    pub(crate) fn check_name(&self, agent: &AgentId, call: &Call) -> Result<(), Refusal> {
        let is_own = |id: &SessionId| {
            let live = self.sessions.get(id);
            live.is_some_and(|live| live.session.agent == *agent)
        };
        let (code, message) = match (&call.request, &call.session) {
            (Request::Open { agent: named, .. }, _) if named == agent => return Ok(()),
            (Request::Open { .. }, _) => (
                Code::NotAllowed,
                format!("this token belongs to {agent}. Open a session with that name"),
            ),
            (_, Some(id)) if is_own(id) => return Ok(()),
            // The same answer whether there is one or not.
            _ => (
                Code::NoSession,
                "there is no such session, or its lease ran out. Open a new one".into(),
            ),
        };
        Err(Refusal { code, message })
    }
}

/// An answer to a call that the hub didn't handle.
pub(crate) fn refused(call: &Call, refusal: Refusal) -> FromHub {
    FromHub::Reply {
        id: call.id,
        result: Err(refusal),
        inbox: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "kepler_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn why(text: &str) -> String {
        Token::find(Some(text.into()), None).err().unwrap()
    }

    #[test]
    fn a_token_comes_from_a_variable_or_a_private_file() {
        assert!(Token::find(None, None).unwrap().is_none());
        let token = Token::find(Some(format!("{GOOD}\n")), None).unwrap();
        assert_eq!(token.unwrap().reveal(), GOOD);
        // No message repeats what it got.
        for bad in ["", "hunter2", &GOOD[..70], &format!("{GOOD}0")] {
            assert_eq!(why(bad), "the token isn't one of `kepler hub token add`");
        }

        let name = format!("kepler-token-{}", secret().unwrap());
        let file = std::env::temp_dir().join(name);
        write_private(&file, GOOD.as_bytes()).unwrap();
        let found = Token::find(None, Some(&file)).unwrap();
        assert_eq!(found.unwrap().reveal(), GOOD);
        assert!(Token::find(Some(GOOD.into()), Some(&file)).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for mode in [0o640, 0o604] {
                fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
                let why = Token::find(None, Some(&file)).err().unwrap();
                assert!(why.contains("other users can read"), "{why}");
                assert!(!why.contains(GOOD));
            }
        }
        fs::remove_file(&file).unwrap();
        assert!(Token::find(None, Some(&file)).is_err());
    }
    #[test]
    fn a_file_that_cant_be_read_ends_open_connections_only_after_a_while() {
        let project = std::env::temp_dir().join(format!("kepler-tokens-{}", secret().unwrap()));
        let members = r#"{ "members": [
            { "agent": "ada", "roles": ["author"], "writes": ["**"] },
            { "agent": "bob", "roles": ["author"], "writes": ["**"] }
        ] }"#;
        fs::create_dir_all(project.join(".kepler")).unwrap();
        fs::write(project.join(CONFIG), members).unwrap();
        let tokens = Tokens::of(&project);
        let (ada, bob) = (AgentId("ada".into()), AgentId("bob".into()));
        let ada_token = tokens.add(&ada).unwrap();
        let ada_badge = tokens.check(ada_token.reveal()).unwrap();
        let bob_badge = tokens.check(tokens.add(&bob).unwrap().reveal()).unwrap();
        let start = Instant::now();
        assert_eq!(tokens.is_valid_at(&ada_badge, start), Ok(()));
        tokens.remove(&bob).unwrap();
        assert_eq!(tokens.is_valid_at(&bob_badge, start), Err(WITHDRAWN));

        let file = project.join(TOKENS);
        let good = fs::read(&file).unwrap();
        write_private(&file, b"{ not json").unwrap();
        // A new connection can't show a token.
        assert!(tokens.check(ada_token.reveal()).is_none());
        // An open one keeps going for a while, a withdrawn one doesn't.
        let soon = start + GRACE / 2;
        assert_eq!(tokens.is_valid_at(&ada_badge, start), Ok(()));
        assert_eq!(tokens.is_valid_at(&ada_badge, soon), Ok(()));
        assert_eq!(tokens.is_valid_at(&bob_badge, soon), Err(WITHDRAWN));
        assert_eq!(
            tokens.is_valid_at(&ada_badge, start + GRACE),
            Err(UNREADABLE)
        );

        // It reads the file again each time.
        write_private(&file, &good).unwrap();
        let later = start + GRACE * 2;
        assert_eq!(tokens.is_valid_at(&ada_badge, later), Ok(()));
        write_private(&file, b"{ not json").unwrap();
        assert_eq!(tokens.is_valid_at(&ada_badge, later + GRACE / 2), Ok(()));
        fs::remove_dir_all(&project).unwrap();
    }

    /// A project with a token for ada, and her badge.
    fn ada_project() -> (PathBuf, Tokens, Token) {
        let project = std::env::temp_dir().join(format!("kepler-tokens-{}", secret().unwrap()));
        let members =
            r#"{ "members": [{ "agent": "ada", "roles": ["author"], "writes": ["**"] }] }"#;
        fs::create_dir_all(project.join(".kepler")).unwrap();
        fs::write(project.join(CONFIG), members).unwrap();
        let tokens = Tokens::of(&project);
        let token = tokens.add(&AgentId("ada".into())).unwrap();
        (project, tokens, token)
    }

    #[test]
    fn a_new_connection_gets_the_grace_too() {
        let (project, tokens, token) = ada_project();
        let badge = tokens.check(token.reveal()).unwrap();
        write_private(&project.join(TOKENS), b"{ not json").unwrap();
        assert_eq!(tokens.is_valid_at(&badge, Instant::now()), Ok(()));
        fs::remove_dir_all(&project).unwrap();
    }

    #[test]
    fn a_withdrawal_that_a_new_connection_saw_stays() {
        let (project, tokens, token) = ada_project();
        let badge = tokens.check(token.reveal()).unwrap();
        let now = Instant::now();
        assert_eq!(tokens.is_valid_at(&badge, now), Ok(()));
        tokens.remove(&badge.agent).unwrap();
        assert!(tokens.check(token.reveal()).is_none());
        write_private(&project.join(TOKENS), b"{ not json").unwrap();
        assert_eq!(tokens.is_valid_at(&badge, now), Err(WITHDRAWN));
        fs::remove_dir_all(&project).unwrap();
    }

    #[test]
    fn a_command_does_not_wait_forever_for_the_lock() {
        let name = format!("kepler-tokens-{}", secret().unwrap());
        let project = std::env::temp_dir().join(name);
        fs::create_dir(&project).unwrap();
        let tokens = Tokens::of(&project);
        let held = tokens.lock(PATIENCE).unwrap();
        let why = tokens.lock(Duration::ZERO).unwrap_err();
        assert_eq!(why.kind(), ErrorKind::ResourceBusy);
        drop(held);
        assert!(tokens.lock(Duration::ZERO).is_ok());
        fs::remove_dir_all(&project).unwrap();
    }
}
