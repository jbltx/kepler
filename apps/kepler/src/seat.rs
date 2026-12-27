//! What the commands of one agent share: its session, and what it heard already.
//!
//! Each command is a process of its own, so this is a file. The id of a session is its key. It
//! stays in here, and never shows up in an argument or in what a command prints.

use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

use kepler_hub::write_private;
use kepler_protocol::{AgentId, Sequence, SessionId, hub::Entry};
use serde::{Deserialize, Serialize};

const FOLDER: &str = ".kepler/local/agents";

#[derive(Serialize, Deserialize)]
pub struct Seat {
    agent: AgentId,
    pub session: SessionId,
    /// The next wait asks for what comes after this.
    pub cursor: Sequence,
    /// What other commands printed after the cursor. A wait doesn't wake the agent for it again.
    pub heard: BTreeSet<Sequence>,
}

impl Seat {
    /// `None` if the agent never opened a session here.
    pub fn load(project: &Path, agent: &AgentId) -> io::Result<Option<Self>> {
        let text = match fs::read(file(project, agent)) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            text => text?,
        };
        let seat: Self = serde_json::from_slice(&text)?;
        // Some disks don't tell `Ada` from `ada`.
        Ok(Some(seat).filter(|seat| seat.agent == *agent))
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
        let _lock = lock(project)?;
        // A cursor ahead of the log is from an older log.
        let old = Self::load(project, agent)?.filter(|old| old.cursor <= end);
        let (cursor, heard) = old.map_or((end, BTreeSet::new()), |old| (old.cursor, old.heard));
        let mut seat = Self {
            agent: agent.clone(),
            session,
            cursor,
            heard,
        };
        seat.hear(inbox);
        seat.save(project)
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
        let _lock = lock(project)?;
        // Another command may have opened a new session in the meantime.
        let seat = Self::load(project, agent)?.filter(|seat| seat.session == *session);
        let Some(mut seat) = seat else {
            return Ok(());
        };
        seat.cursor = cursor.map_or(seat.cursor, |cursor| cursor.max(seat.cursor));
        seat.hear(printed);
        seat.save(project)
    }

    fn hear(&mut self, printed: &[Entry]) {
        self.heard
            .extend(printed.iter().map(|entry| entry.sequence));
        self.heard.retain(|sequence| *sequence > self.cursor);
    }

    fn save(&self, project: &Path) -> io::Result<()> {
        write_private(&file(project, &self.agent), &serde_json::to_vec(self)?)
    }
}

/// The name is safe: [`kepler_hub::is_name`] allows no `/`.
fn file(project: &Path, agent: &AgentId) -> PathBuf {
    project.join(FOLDER).join(format!("{agent}.json"))
}

/// A wait and another command of the same agent can write at the same time. Unlocks when it closes.
fn lock(project: &Path) -> io::Result<File> {
    let folder = project.join(FOLDER);
    fs::create_dir_all(&folder)?;
    let mut options = OpenOptions::new();
    let lock = options.create(true).truncate(false).write(true);
    let lock = lock.open(folder.join("lock"))?;
    lock.lock()?;
    Ok(lock)
}
