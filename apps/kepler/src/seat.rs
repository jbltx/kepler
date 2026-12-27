//! What the commands of one agent share: its session, and what it heard already.
//!
//! Each command is a process of its own, so this is a file. The id of a session is its key. It
//! stays in here, and never shows up in an argument or in what a command prints.

use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

use kepler_hub::write_private;
use kepler_protocol::{AgentId, Sequence, SessionId, WorkspaceId, hub::Entry};
use serde::{Deserialize, Serialize};

const FOLDER: &str = ".kepler/local/agents";
/// A wait and another command of the same agent can write at the same time.
const LOCK: &str = "lock";

#[derive(Serialize, Deserialize)]
pub struct Seat {
    pub session: SessionId,
    /// The next wait asks for what comes after this.
    pub cursor: Sequence,
    /// What other commands printed after the cursor. A wait doesn't wake the agent for it again.
    pub heard: BTreeSet<Sequence>,
    /// Where the agent works, also in its next session. The project itself if there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceId>,
}

impl Seat {
    /// `None` if the agent never opened a session here.
    pub fn load(project: &Path, agent: &AgentId) -> io::Result<Option<Self>> {
        let text = match fs::read(file(project, agent)) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            text => text?,
        };
        Ok(Some(serde_json::from_slice(&text)?))
    }

    /// Only one command at a time opens a session for an agent. The others wait here until this
    /// closes, also in a crash.
    ///
    /// Not the lock of the files, because this one is held while the hub answers.
    pub fn lock_open(project: &Path, agent: &AgentId) -> io::Result<File> {
        lock(project, &format!("{}.lock", file_name(agent)))
    }

    /// One `kepler mcp` at a time works for an agent. `None` if another one does. Unlocks when this
    /// closes, also in a crash.
    pub fn lock_server(project: &Path, agent: &AgentId) -> io::Result<Option<File>> {
        // No agent's file has a `~`.
        let file = open_lock(project, &format!("{}~mcp.lock", file_name(agent)))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e),
        }
    }

    /// Takes a new session. The agent goes on where it stopped, also if it was in another session
    /// or with another hub.
    pub fn take(
        project: &Path,
        agent: &AgentId,
        session: SessionId,
        end: Sequence,
        inbox: &[Entry],
    ) -> io::Result<()> {
        let _lock = lock(project, LOCK)?;
        // A cursor ahead of the log is from an older log.
        let old = Self::load(project, agent)?.filter(|old| old.cursor <= end);
        let mut seat = Self {
            session: session.clone(),
            cursor: end,
            heard: BTreeSet::new(),
            workspace: None,
        };
        if let Some(old) = old {
            seat = Self { session, ..old };
        }
        seat.hear(inbox);
        seat.save(project, agent)
    }

    /// Remembers what a command printed, and how far a wait got.
    pub fn remember(
        project: &Path,
        agent: &AgentId,
        session: &SessionId,
        printed: &[Entry],
        cursor: Option<Sequence>,
    ) -> io::Result<()> {
        if printed.is_empty() && cursor.is_none() {
            return Ok(());
        }
        let _lock = lock(project, LOCK)?;
        // Another command may have opened a new session in the meantime.
        let seat = Self::load(project, agent)?.filter(|seat| seat.session == *session);
        let Some(mut seat) = seat else {
            return Ok(());
        };
        seat.cursor = cursor.map_or(seat.cursor, |cursor| cursor.max(seat.cursor));
        seat.hear(printed);
        seat.save(project, agent)
    }

    /// Moves the agent into a workspace, or back to the project itself.
    pub fn enter(
        project: &Path,
        agent: &AgentId,
        workspace: Option<&WorkspaceId>,
    ) -> io::Result<()> {
        let _lock = lock(project, LOCK)?;
        let Some(mut seat) = Self::load(project, agent)? else {
            return Ok(());
        };
        seat.workspace = workspace.cloned();
        seat.save(project, agent)
    }

    fn hear(&mut self, printed: &[Entry]) {
        self.heard
            .extend(printed.iter().map(|entry| entry.sequence));
        self.heard.retain(|sequence| *sequence > self.cursor);
    }

    fn save(&self, project: &Path, agent: &AgentId) -> io::Result<()> {
        write_private(&file(project, agent), &serde_json::to_vec(self)?)
    }
}

fn file(project: &Path, agent: &AgentId) -> PathBuf {
    let name = format!("{}.json", file_name(agent));
    project.join(FOLDER).join(name)
}

/// `Ada` becomes `+ada`, because some disks don't tell `Ada` from `ada`.
///
/// The name is safe: [`kepler_hub::is_name`] allows no `/`, and no `+` either.
fn file_name(agent: &AgentId) -> String {
    let mut name = String::new();
    for c in agent.0.chars() {
        if c.is_ascii_uppercase() {
            name.push('+');
        }
        name.push(c.to_ascii_lowercase());
    }
    name
}

/// Unlocks when it closes.
fn lock(project: &Path, name: &str) -> io::Result<File> {
    let lock = open_lock(project, name)?;
    lock.lock()?;
    Ok(lock)
}

fn open_lock(project: &Path, name: &str) -> io::Result<File> {
    let folder = project.join(FOLDER);
    fs::create_dir_all(&folder)?;
    let mut options = OpenOptions::new();
    let lock = options.create(true).truncate(false).write(true);
    lock.open(folder.join(name))
}
