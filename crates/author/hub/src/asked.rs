//! Requests for blocks. A block of a project has code, which the machine that plays the project
//! builds, so no agent adds one through the hub. An agent asks for it by name, and the project's
//! owner adds it with `kepler block add`, or refuses it. Nothing of the project changes here.
//!
//! A request is a task with its [`Task::block`]. The hub sets it done once the project has
//! `blocks/<name>/block.toml`, which is what `kepler block add` writes.

use kepler_protocol::{
    AgentId, SessionId, TaskId, Text,
    hub::{Author, Code, Event, Refusal, Reply, Role, Task, TaskState, Untrusted},
};

use crate::{
    Disk, Folder, Hub, Kind, TASKS, check_text, data,
    disk::{Blocked, LOCAL, Listed, locate, locate_folder, make_folders, sync_names},
    files::{New, disk},
    is_id, is_name, refuse,
    state::untrusted,
    talk::note,
};

/// The file that makes a folder a project.
const PROJECT: &str = "project.toml";
/// The longest name of a block, as `kepler-blocks` allows.
const MAX_NAME: usize = 40;
/// The owner reads the reason in a list, in a terminal.
const MAX_WHY: usize = 500;
/// The most open requests of one agent, and of all agents together. The owner reads each one.
const MOST_EACH: usize = 8;
const MOST: usize = 64;

/// Whether this can be the name of a block, as `kepler-blocks` allows: small ASCII letters, digits
/// and `-`, starting with a letter. So it is safe in a command line and in a terminal.
#[must_use]
pub fn is_block_name(name: &str) -> bool {
    let letters = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    (1..=MAX_NAME).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.chars().all(letters)
}

fn is_open(task: &Task) -> bool {
    matches!(task.state, TaskState::Open | TaskState::Taken(_))
}

impl Hub {
    /// Answers a [`Request::AskBlock`](kepler_protocol::hub::Request::AskBlock).
    pub(crate) fn ask_block(
        &mut self,
        id: &SessionId,
        by: Author,
        name: &str,
        why: &Text,
    ) -> Result<Reply, Refusal> {
        if !is_block_name(name) {
            return refuse(
                Code::BadRequest,
                format!(
                    "the name of a block has 1 to {MAX_NAME} small ASCII letters, digits and `-`, \
                     and starts with a letter, such as `mist`"
                ),
            );
        }
        check_text(why)?;
        if why.as_str().len() > MAX_WHY {
            return refuse(
                Code::BadRequest,
                format!("`why` has at most {MAX_WHY} bytes: the owner reads it in a list"),
            );
        }
        if !self.is_there(PROJECT)? {
            return refuse(
                Code::BadRequest,
                "this game has no project.toml, so a block comes in as an edit. Read it with \
                 `readBlock` and edit",
            );
        }
        // A file of a task that somebody changed, such as with `kepler block refuse`, counts.
        self.sync_notes()?;
        self.settle_asked()?;
        let asked = self
            .state
            .tasks
            .iter()
            .filter(|t| t.block.as_deref() == Some(name));
        let asked: Vec<_> = asked.collect();
        if let Some(open) = asked.iter().find(|task| is_open(task)) {
            let task = (*open).clone();
            return Ok(Reply::BlockAsked { task });
        }
        if self.has_block(name)? {
            // A request that was refused before the owner added the block after all isn't it.
            let Some(last) = asked.last().filter(|last| last.state == TaskState::Done) else {
                return refuse(
                    Code::BadRequest,
                    format!("the project has the block already, in blocks/{name}/. Read its KB.md"),
                );
            };
            let task = (*last).clone();
            return Ok(Reply::BlockAsked { task });
        }
        let open = self
            .state
            .tasks
            .iter()
            .filter(|t| t.block.is_some() && is_open(t));
        let (all, mine) = open.fold((0, 0), |(all, mine), task| {
            (all + 1, mine + usize::from(task.by == by.agent))
        });
        if mine >= MOST_EACH {
            return refuse(
                Code::NotAllowed,
                format!(
                    "you have {MOST_EACH} open requests for blocks. Wait until the owner adds or \
                     refuses one"
                ),
            );
        }
        if all >= MOST {
            return refuse(
                Code::NotAllowed,
                format!(
                    "the owner has {MOST} open requests for blocks. Wait until there are fewer"
                ),
            );
        }
        let task = Task {
            id: TaskId(self.new_id()?),
            by: by.agent.clone(),
            title: untrusted(why),
            done_when: Untrusted {
                untrusted_text: format!("the project has blocks/{name}/block.toml"),
            },
            state: TaskState::Open,
            block: Some(name.into()),
        };
        self.commit(New {
            files: note(TASKS, &task.id.0, &task)?,
            ..New::by(id, by, Event::TaskAdded { task: task.clone() })
        })?;
        Ok(Reply::BlockAsked { task })
    }

    /// Sets each open request done whose block the project has now.
    pub(crate) fn settle_asked(&mut self) -> Result<(), Refusal> {
        let open = self.state.tasks.iter().filter(|task| is_open(task));
        let asked: Vec<_> = open.filter(|task| task.block.is_some()).cloned().collect();
        for task in asked {
            if !self.has_block(task.block.as_deref().unwrap_or_default())? {
                continue;
            }
            let done = Task {
                state: TaskState::Done,
                ..task.clone()
            };
            let state = TaskState::Done;
            // Nobody vouches for it: the owner added the block without the hub.
            self.commit(New {
                entries: vec![(
                    None,
                    Event::TaskUpdated {
                        task: task.id,
                        state,
                    },
                )],
                files: note(TASKS, &done.id.0, &done)?,
                ..New::default()
            })?;
        }
        Ok(())
    }

    /// Whether `state` may follow for a request for a block. `None` if it may.
    pub(crate) fn asked_update(
        task: &Task,
        by: &Author,
        state: &TaskState,
    ) -> Option<&'static str> {
        task.block.as_ref()?;
        match state {
            // The agent would hear of a refusal of a block that the project has.
            TaskState::Dropped if !is_open(task) => {
                Some("only an open request for a block can be refused")
            }
            TaskState::Dropped if by.role == Role::Coordinator => None,
            TaskState::Dropped => Some("only a coordinator refuses a request for a block"),
            _ => Some(
                "the hub sets a request for a block done once the project has it. A coordinator \
                 refuses one with `dropped`",
            ),
        }
    }

    fn has_block(&self, name: &str) -> Result<bool, Refusal> {
        self.is_there(&format!("blocks/{name}/block.toml"))
    }

    /// Whether the project has this file.
    fn is_there(&self, file: &str) -> Result<bool, Refusal> {
        match locate(&*self.disk, &mut Listed::default(), file) {
            Ok((_, there)) => Ok(there),
            // A folder, or a file on the way: no such file.
            Err(Blocked::File(_)) => Ok(false),
            Err(Blocked::Disk(e)) => disk(Err(e)),
        }
    }
}

/// Whether the asker of a request for a block hears of this change.
pub(crate) fn hears(tasks: &[Task], task: &TaskId, agent: &AgentId) -> bool {
    tasks
        .iter()
        .any(|known| known.id == *task && known.block.is_some() && known.by == *agent)
}

/// The open requests for blocks of the project in `project`, from the hub's files, for its owner,
/// by block. Those whose block the project has now are left out, as the hub sets them done. The
/// hub need not run. As the hub, this follows no link.
///
/// # Errors
/// If a file of a task can't be read or isn't what the hub writes, or a link is on the way. The
/// error names it.
pub fn asked_blocks(project: &std::path::Path) -> Result<Vec<Task>, String> {
    let folder = Folder::unlocked(project).map_err(|e| e.to_string())?;
    asked_in(&folder)
}

fn asked_in(folder: &Folder) -> Result<Vec<Task>, String> {
    let (tasks, there) = match locate_folder(folder, TASKS) {
        Ok(found) => found,
        Err(blocked) => return Err(blocked_at(TASKS, blocked)),
    };
    if !there {
        return Ok(vec![]);
    }
    let broken =
        |file: &str| format!("{file} isn't what the hub writes there. Repair or remove it by hand");
    let mut asked = vec![];
    for (name, kind) in folder
        .entries(&tasks)
        .map_err(|e| format!("{TASKS}: {e}"))?
    {
        let Some(id) = name.strip_suffix(".json") else {
            continue;
        };
        let file = format!("{TASKS}/{name}");
        if kind != Kind::File {
            return Err(format!(
                "{file} isn't a file, such as a link, which the hub doesn't follow. Remove it"
            ));
        }
        let text = folder.read(&format!("{tasks}/{name}"), data::MAX_BYTES);
        let text = text
            .map_err(|e| format!("{file}: {e}"))?
            .unwrap_or_default();
        let task: Task = serde_json::from_slice(&text).map_err(|_| broken(&file))?;
        let Some(block) = &task.block else { continue };
        if task.id.0 != id || !is_id(id) || !is_name(&task.by) || !is_block_name(block) {
            return Err(broken(&file));
        }
        let manifest = format!("blocks/{block}/block.toml");
        let there = matches!(
            locate(folder, &mut Listed::default(), &manifest),
            Ok((_, true))
        );
        if is_open(&task) && !there {
            asked.push(task);
        }
    }
    asked.sort_by(|a, b| (&a.block, &a.id.0).cmp(&(&b.block, &b.id.0)));
    Ok(asked)
}

fn blocked_at(file: &str, blocked: Blocked) -> String {
    match blocked {
        Blocked::Disk(e) => format!("{file}: {e}"),
        Blocked::File(why) => format!("{file}: {why}. Repair it by hand"),
    }
}

/// Refuses the open requests for a block in the hub's files of the project in `project`, for its
/// owner, and returns them. A running hub takes a changed file of a task over at its next `brief`,
/// request for a block or change of a task, and one that starts does so at once. Then the agent
/// that asked hears of it.
///
/// It writes as the hub does: a new file in `.kepler/local`, then renamed into place, and no link
/// on the way is followed.
///
/// # Errors
/// If the name isn't one of a block, no request for it is open, a link is on the way, or a file
/// can't be read or written.
pub fn refuse_block(project: &std::path::Path, name: &str) -> Result<Vec<Task>, String> {
    if !is_block_name(name) {
        return Err(format!(
            "{name:?} is no name of a block. `kepler block asked` lists the open requests"
        ));
    }
    let mut folder = Folder::unlocked(project).map_err(|e| e.to_string())?;
    let refused: Vec<_> = asked_in(&folder)?
        .into_iter()
        .filter(|task| task.block.as_deref() == Some(name))
        .map(|task| Task {
            state: TaskState::Dropped,
            ..task
        })
        .collect();
    if refused.is_empty() {
        return Err(format!(
            "no agent asks for the block {name}. `kepler block asked` lists the open requests"
        ));
    }
    for task in &refused {
        // Not the hub's own `new`, which a running hub may write now, and one for each task, so that
        // two commands at once don't mix theirs.
        let new = format!("{LOCAL}/refused-{}", task.id);
        let file = format!("{TASKS}/{}.json", task.id);
        let (at, _) = locate(&folder, &mut Listed::default(), &file)
            .map_err(|blocked| blocked_at(&file, blocked))?;
        let failed = |e: std::io::Error| format!("{file}: {e}");
        let text = serde_json::to_string_pretty(task).map_err(|e| format!("{file}: {e}"))? + "\n";
        make_folders(&mut folder, &new).map_err(failed)?;
        // `put` removes a link at `new` first, and never follows one.
        folder.put(&new, text.as_bytes()).map_err(failed)?;
        folder.sync_file(&new).map_err(failed)?;
        folder.rename(&new, &at).map_err(failed)?;
        sync_names(&mut folder, &at).map_err(failed)?;
    }
    Ok(refused)
}
