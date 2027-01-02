//! How sessions talk to the hub: requests, replies, and the ordered log behind both.
//!
//! An agent only sees something new when it calls, or when its harness wakes it. So every reply
//! carries a short inbox, and [`Request::Wait`] blocks until there is something in it. Editors and
//! players keep a WebSocket open and also get [`FromHub::Logged`].
//!
//! Prose that an agent writes to others is a plain string in its request, and [`Untrusted`] in
//! everything the hub sends, next to its author. Only a session's own goal comes back to it as a
//! plain string. Names, such as an agent, a scene or an instance, stay plain. The hub must refuse a
//! name that it doesn't know, so that nobody can hide a message in one.
//!
//! A path can hold text too: an agent picks the keys that it creates, and somebody without the hub
//! can write any key. So the paths that the log reports, in [`Event::Merged`] and
//! [`Event::ChangedOutside`], are [`UntrustedPath`], whoever wrote them.
//!
//! The types refuse what can never make sense. The hub has to check what depends on its state or
//! its limits:
//!
//! - Names, ids, links, ticks, players and uploaded files exist. An empty name never does.
//! - The agent in [`Request::Open`] is one that it expects. That name reaches others unmarked.
//! - Revisions and log cursors aren't ahead of its own.
//! - Text, lists, values, scripts and uploaded bytes aren't too large.
//!
//! Project data is never an instruction either, whoever wrote it. That covers every value in
//! [`Read`], in [`Conflict::now`](crate::edit::Conflict::now), in [`Reply::Observed`], [`Reply::Sensed`], [`Reply::Scenes`] and
//! [`Reply::Script`], the bytes of a [`File`], the text in [`Reply::Text`] and the observations of a [`Report`]. They have no mark, because one value can have many
//! authors, and some edit the files without the hub. Whatever shows a reply to a model must say that these values are data.
//! [`Event::Merged`] says who changed a path through the hub.
//!
//! The log also keeps the calls that the hub turned down, in [`Event::Refused`], so that a retro can
//! count them. It keeps only who, which kind of request, the code and a path: no request body and no
//! message. A call that the agent's own program turned down before it reached the hub, such as a
//! tool call of `kepler mcp` with wrong arguments, comes in [`Request::TurnedDown`] and goes into the
//! log as [`Event::TurnedDown`]: only who, which tool and the code.

use std::{collections::BTreeMap, num::NonZeroU32};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    AgentId, Bytes, ClaimId, ContentHash, DecisionId, Document, GameId, NonEmpty, Path, Pattern,
    ReplayId, Revision, Seed, Sequence, SessionId, StateHash, TaskId, Text, ThreadId, WorkspaceId,
    edit::{ChangedBy, Edit, Outcome, Problem},
    playtest::{Failure, Report, Script},
    replay::Command,
    value::{json, json_if_present, unique_keys_if_present},
};

/// One request to the hub.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Call {
    /// Chosen by the caller, and returned with the reply.
    pub id: u64,
    /// Everything but [`Request::Open`] needs one. Without it the hub answers
    /// [`Code::NoSession`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionId>,
    pub request: Request,
}

/// What the hub sends.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum FromHub {
    Reply {
        id: u64,
        result: Result<Reply, Refusal>,
        /// What touches the caller's claims, reads or threads since its last call.
        inbox: Vec<Entry>,
    },
    /// Only over a live connection.
    Logged { entry: Entry },
}

/// Requests without fields have braces, because serde ignores unknown fields of a unit variant.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Request {
    Open {
        /// [`crate::VERSION`] of the caller.
        version: u32,
        agent: AgentId,
        role: Role,
        goal: Text,
    },
    /// Releases its claims. The same happens when its lease runs out.
    Close {},
    /// What a new or resumed session needs to know.
    Brief {},
    /// Returns when there is something after `after` for this session, or after `seconds`. The hub
    /// may return sooner.
    Wait {
        after: Sequence,
        seconds: u32,
    },
    /// Entries of the log, oldest first. The hub may send fewer than `limit`.
    Log {
        after: Sequence,
        limit: NonZeroU32,
    },

    Read {
        paths: NonEmpty<Path>,
        /// The shared project if there is none.
        workspace: Option<WorkspaceId>,
    },
    /// Opens the evidence behind a link, as it was at the link's revision or tick. The answer is
    /// [`Reply::Values`] for a value, [`Reply::Observed`] for a replay or an instance, and
    /// [`Reply::Script`] for a script. For a thread, a decision or a task it is [`Reply::Entries`]:
    /// what the log says about it, and the messages and merges that link to it. If there are more,
    /// the next request gets them with `next` as its `after`.
    Follow {
        link: Link,
        /// Only for entries: those after this place in the log. From its start if left out.
        #[serde(default)]
        after: Sequence,
    },
    List {
        documents: Pattern,
        workspace: Option<WorkspaceId>,
    },
    /// Reads a whole document as bytes, data or not. The answer is [`Reply::File`].
    ReadFile {
        document: Document,
        workspace: Option<WorkspaceId>,
    },
    /// Reads a whole text file, such as `README.md` or a block's `KB.md`. The answer is
    /// [`Reply::Text`]. The hub decides which documents are text, and refuses others.
    /// [`Change::SetText`](crate::edit::Change::SetText) writes one.
    ReadText {
        document: Document,
        workspace: Option<WorkspaceId>,
    },
    /// Gives the hub the bytes of a file, before a [`Change::SetFile`](crate::edit::Change::SetFile)
    /// names them. The answer is [`Reply::Uploaded`]. The hub keeps them at least as long as the
    /// session.
    Upload {
        bytes: Bytes,
    },
    Edit {
        edit: Edit,
        workspace: Option<WorkspaceId>,
    },
    /// Makes a cheap copy of the project to work in.
    Fork {},
    /// Merges a workspace into the project, after its playtests.
    Submit {
        workspace: WorkspaceId,
        why: Text,
        /// As in [`Edit::links`].
        #[serde(default)]
        links: Vec<Link>,
    },
    Discard {
        workspace: WorkspaceId,
    },
    /// Settles what a workspace's last edit or submit ran into, path by path, without typing a
    /// value again. Each path holds one or more of those conflicts, and together they hold all of
    /// them. Then the workspace moves to the newest revision. The answer is [`Reply::Edited`], with
    /// the conflicts that came after `base` if there are any.
    Settle {
        workspace: WorkspaceId,
        /// The revision of the conflict.
        base: Revision,
        paths: NonEmpty<Settled>,
    },

    Claim {
        what: NonEmpty<Pattern>,
        why: Text,
        /// Others can't write there. For files that can't be merged.
        exclusive: bool,
    },
    Release {
        claim: ClaimId,
    },

    Say {
        to: Recipient,
        /// Starts a thread if there is none.
        thread: Option<ThreadId>,
        text: Text,
        links: Vec<Link>,
    },
    AddTask {
        title: Text,
        done_when: Text,
    },
    /// Asks the project's owner to add a block, by its name, such as `mist`. No file changes: the
    /// owner adds it with `kepler block add`, or refuses. The hub keeps the request as a [`Task`]
    /// with its [`Task::block`], and the answer is [`Reply::BlockAsked`]. It refuses a game that
    /// isn't a project.
    AskBlock {
        name: String,
        why: Text,
    },
    UpdateTask {
        task: TaskId,
        state: TaskState,
    },
    /// Kept in git, so it outlives the hub. The answer is [`Reply::Decided`].
    Decide {
        title: Text,
        why: Text,
    },
    /// Takes a decision back. The hub may allow it only to its author or to a coordinator.
    Withdraw {
        decision: DecisionId,
        why: Text,
    },

    /// Plays a script on a scene. The answer is [`Reply::Played`], also if an `expect` failed, or
    /// [`Reply::Unplayable`].
    Playtest {
        scene: String,
        script: Script,
        workspace: Option<WorkspaceId>,
    },
    Games {},
    /// The scenes of the game, in the project or a workspace. The answer is [`Reply::Scenes`].
    Scenes {
        workspace: Option<WorkspaceId>,
    },
    Control {
        game: GameId,
        control: Control,
    },

    /// Asks what the log says about the past, as `kepler audit` and `kepler retro` do. The answer
    /// is [`Reply::Looked`]. A hub that can't answer it refuses it with [`Code::Unsupported`].
    Look {
        question: Question,
    },
    /// The files of one block in a registry that is a folder of the project, such as `registry`.
    /// As for `kepler block`, the blocks are in the registry's folder `blocks` if it has one. The
    /// answer is [`Reply::Block`]. The registry has no `#` and isn't in `.kepler`.
    ReadBlock {
        #[serde(deserialize_with = "registry")]
        registry: Path,
        name: String,
    },
    /// Tells the hub that the agent's own program, such as `kepler mcp`, turned down a call of this
    /// session before it reached the hub, so that a retro counts it. The hub logs an
    /// [`Event::TurnedDown`]. The answer is [`Reply::Done`].
    TurnedDown {
        tool: Tool,
        code: Code,
    },

    /// Takes a character in a running game, for a session with the role `player`. From then on
    /// [`Request::Sense`] says what it sees and [`Request::Act`] tells it what to do. A session
    /// drives one character, and a character has one driver until that session closes. The answer
    /// is [`Reply::Driving`]. The hub refuses a game or a character that it doesn't know.
    Drive {
        game: GameId,
        character: String,
    },
    /// What the session's character perceives now, the same as the game's own characters do. The
    /// answer is [`Reply::Sensed`].
    Sense {},
    /// A decision for the session's character. The game's input journal records it at the tick of
    /// the answer, [`Reply::Acted`], so a replay plays it without the session. The game says which
    /// actions there are. A character that hears nothing for the `deadline` of [`Reply::Driving`]
    /// does what it does by itself.
    Act {
        #[serde(deserialize_with = "json")]
        action: Value,
    },
}

/// The registry of a [`Request::ReadBlock`]: a folder, so no `#`, and not in `.kepler`, which
/// belongs to the hub in any case.
fn registry<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Path, D::Error> {
    use serde::de::Error;
    let path = Path::deserialize(deserializer)?;
    if !path.pointer().is_empty() {
        return Err(D::Error::custom("a registry is a folder, without `#`"));
    }
    let first = path.doc().split('/').next().unwrap_or_default();
    if first.eq_ignore_ascii_case(".kepler") {
        return Err(D::Error::custom("a registry isn't in `.kepler`"));
    }
    Ok(path)
}

/// A tool of `kepler mcp`, as an agent calls it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tool {
    Start,
    Brief,
    List,
    Read,
    Edit,
    Workspace,
    Playtest,
    Scenes,
    Fields,
    Settle,
    Claim,
    Release,
    Say,
    AddTask,
    UpdateTask,
    Decide,
    Audit,
    Retro,
    Block,
    Wait,
}

/// What a [`Request::Look`] asks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Question {
    /// Follows a value or an edit back to the reasons for it. `what` is written as for
    /// `kepler audit`, such as `effects/burn.json#/damage@12`, `r12` or `#40`.
    Audit { what: Text },
    /// Counts what slowed the agents down.
    Retro {},
}

/// The kind of a [`Request`], without its fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Asked {
    Open,
    Close,
    Brief,
    Wait,
    Log,
    Read,
    Follow,
    List,
    ReadFile,
    ReadText,
    Upload,
    Edit,
    Fork,
    Submit,
    Discard,
    Settle,
    Claim,
    Release,
    Say,
    AddTask,
    AskBlock,
    UpdateTask,
    Decide,
    Withdraw,
    Playtest,
    Games,
    Scenes,
    Control,
    Look,
    ReadBlock,
    TurnedDown,
    Drive,
    Sense,
    Act,
}

impl Request {
    #[must_use]
    pub fn asked(&self) -> Asked {
        match self {
            Self::Open { .. } => Asked::Open,
            Self::Close {} => Asked::Close,
            Self::Brief {} => Asked::Brief,
            Self::Wait { .. } => Asked::Wait,
            Self::Log { .. } => Asked::Log,
            Self::Read { .. } => Asked::Read,
            Self::Follow { .. } => Asked::Follow,
            Self::List { .. } => Asked::List,
            Self::ReadFile { .. } => Asked::ReadFile,
            Self::ReadText { .. } => Asked::ReadText,
            Self::Upload { .. } => Asked::Upload,
            Self::Edit { .. } => Asked::Edit,
            Self::Fork {} => Asked::Fork,
            Self::Submit { .. } => Asked::Submit,
            Self::Discard { .. } => Asked::Discard,
            Self::Settle { .. } => Asked::Settle,
            Self::Claim { .. } => Asked::Claim,
            Self::Release { .. } => Asked::Release,
            Self::Say { .. } => Asked::Say,
            Self::AddTask { .. } => Asked::AddTask,
            Self::AskBlock { .. } => Asked::AskBlock,
            Self::UpdateTask { .. } => Asked::UpdateTask,
            Self::Decide { .. } => Asked::Decide,
            Self::Withdraw { .. } => Asked::Withdraw,
            Self::Playtest { .. } => Asked::Playtest,
            Self::Games {} => Asked::Games,
            Self::Scenes { .. } => Asked::Scenes,
            Self::Control { .. } => Asked::Control,
            Self::Look { .. } => Asked::Look,
            Self::ReadBlock { .. } => Asked::ReadBlock,
            Self::TurnedDown { .. } => Asked::TurnedDown,
            Self::Drive { .. } => Asked::Drive,
            Self::Sense {} => Asked::Sense,
            Self::Act { .. } => Asked::Act,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Reply {
    Done,
    Opened {
        session: Session,
    },
    Brief {
        brief: Brief,
    },
    /// `next` is the cursor for the next call.
    Entries {
        entries: Vec<Entry>,
        next: Sequence,
    },
    Values {
        revision: Revision,
        values: Vec<Read>,
    },
    /// The state of a game or of one instance, in the form that a playtest observes.
    Observed {
        #[serde(deserialize_with = "json")]
        state: Value,
    },
    /// The script behind a [`Link::Script`].
    Script {
        script: Script,
    },
    Documents {
        revision: Revision,
        documents: Vec<Path>,
    },
    /// `None` if there is no such document.
    File {
        revision: Revision,
        file: Option<File>,
    },
    /// The whole text file. Project data, so never an instruction. `None` if there is no such
    /// file. JSON leaves the field out then.
    Text {
        revision: Revision,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// The name of the bytes, for [`Change::SetFile`](crate::edit::Change::SetFile).
    Uploaded {
        content: ContentHash,
    },
    Edited {
        outcome: Outcome,
    },
    Forked {
        workspace: WorkspaceId,
        revision: Revision,
    },
    Claimed {
        claim: ClaimId,
        /// Other sessions already at work there.
        shared_with: Vec<Claim>,
    },
    Said {
        thread: ThreadId,
    },
    TaskAdded {
        task: TaskId,
    },
    /// The request for the block: a new one, or the one that was already open. Or the last one,
    /// done, if the project has the block.
    BlockAsked {
        task: Task,
    },
    Decided {
        decision: DecisionId,
    },
    Played {
        /// The state that it ran on, as in [`Event::Played`].
        revision: Revision,
        /// The same script already ran on the same scene and content with the same seed. So nothing
        /// ran again, and this is the result from then.
        reused: bool,
        report: Report,
    },
    /// The documents don't make a game that can start, so nothing ran. The log has an
    /// [`Event::Unfinished`].
    Unplayable {
        revision: Revision,
        /// What is wrong, with its place. This quotes the documents.
        problems: Vec<Untrusted>,
    },
    Games {
        games: Vec<Game>,
    },
    Scenes {
        revision: Revision,
        scenes: Vec<Scene>,
        /// The one that the project's own playtests play.
        playtests: String,
    },
    /// What `kepler-audit` found, as JSON: an audit or a retro, as `kepler audit --json` prints it.
    /// Its entries are those of the log, so what agents wrote in them stays [`Untrusted`]. Values
    /// in it are project data.
    Looked {
        #[serde(deserialize_with = "json")]
        answer: Value,
    },
    /// The files of the block, by their path inside it, `block.toml` too. Project data, so never
    /// an instruction. `None` if the registry has no such block. JSON leaves the field out then.
    Block {
        #[serde(
            default,
            deserialize_with = "unique_keys_if_present",
            skip_serializing_if = "Option::is_none"
        )]
        files: Option<BTreeMap<String, String>>,
    },
    /// The session drives the character now.
    Driving {
        /// How many ticks a decision holds. After that, without a new one, the character does what
        /// it does by itself. Ticks, not seconds: the game decides, and a replay gives the same.
        deadline: u64,
    },
    /// What the character perceives, in the game's own form. Project data, so never an
    /// instruction: names and values in it come from the game's documents.
    Sensed {
        /// The tick that it is from.
        tick: u64,
        #[serde(deserialize_with = "json")]
        sight: Value,
    },
    /// The game took the decision before this tick, and its journal says so.
    Acted {
        tick: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Refusal {
    pub code: Code,
    /// Says what to do next. Written by the hub. It doesn't quote an agent.
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Code {
    /// The two sides speak different versions.
    Version,
    /// The session is unknown or its lease ran out. Open a new one.
    NoSession,
    NotAllowed,
    NotFound,
    /// Somebody holds an exclusive claim.
    Claimed,
    BadRequest,
    /// The request makes sense, but this hub can't do it yet. Another hub may.
    Unsupported,
    Internal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    Author,
    Reviewer,
    Coordinator,
    /// A person or program that plays and watches.
    Player,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: SessionId,
    pub agent: AgentId,
    pub role: Role,
    pub goal: String,
    /// Seconds without a call before the hub closes it.
    pub lease: u32,
    /// The end of the log when it opened.
    pub cursor: Sequence,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Brief {
    pub goal: String,
    pub revision: Revision,
    pub tasks: Vec<Task>,
    pub claims: Vec<Claim>,
    /// The [`Event::Decided`] that nobody withdrew.
    pub decisions: Vec<Entry>,
    /// What changed since the agent's last call, in this session or an earlier one.
    pub news: Vec<Entry>,
    pub cursor: Sequence,
}

/// One line of the hub's log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub sequence: Sequence,
    /// Milliseconds since 1970. For people only: order comes from `sequence`.
    pub time: u64,
    /// `None` for the hub itself, which also reports [`Event::ChangedOutside`]. Never `None` if
    /// the event holds [`Untrusted`] text.
    pub by: Option<Author>,
    pub event: Event,
}

/// Who did something. It names the agent, never the session id, because that id is a key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Author {
    pub agent: AgentId,
    pub role: Role,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Event {
    Opened {
        goal: Untrusted,
    },
    Closed,
    Merged {
        revision: Revision,
        paths: Vec<UntrustedPath>,
        why: Untrusted,
        /// Those of the edit, or of the submit. Older logs have none.
        #[serde(default)]
        links: Vec<Link>,
        /// The one that this submit merged. `None` for an edit of the project.
        workspace: Option<WorkspaceId>,
    },
    /// Somebody changed files without the hub, by hand or with git. Nobody vouches for it, so
    /// there is no author and no reason.
    ChangedOutside {
        revision: Revision,
        paths: Vec<UntrustedPath>,
    },
    Claimed {
        claim: Claim,
    },
    Released {
        claim: ClaimId,
    },
    Said {
        thread: ThreadId,
        to: Recipient,
        message: Untrusted,
        links: Vec<Link>,
    },
    TaskAdded {
        task: Task,
    },
    TaskUpdated {
        task: TaskId,
        state: TaskState,
    },
    Decided {
        decision: DecisionId,
        title: Untrusted,
        why: Untrusted,
    },
    Withdrawn {
        decision: DecisionId,
        why: Untrusted,
    },
    /// A playtest ended. An equal scene, equal hashes of script and content, and an equal seed always
    /// give an equal result.
    Played {
        scene: String,
        /// The document that has the script. `None` if it came with a [`Request::Playtest`]. Then
        /// [`Link::Script`] opens it.
        document: Option<UntrustedPath>,
        script: ContentHash,
        /// The documents of the game that it ran on, also those that a workspace changed.
        content: ContentHash,
        revision: Revision,
        /// It ran on the changes of this workspace, on top of `revision`.
        workspace: Option<WorkspaceId>,
        seed: Seed,
        ticks: u64,
        /// The state after the last tick.
        hash: StateHash,
        /// The first one. `None` if the playtest passed.
        failure: Option<Failure>,
        /// As in [`Reply::Played`].
        reused: bool,
        replay: Option<ReplayId>,
    },
    /// The hub answered an edit or a submit with a conflict, so nothing was applied. Its author
    /// is the one who ran into it.
    Conflicted {
        /// The workspace of the edit, or the one submitted. `None` for an edit of the project.
        workspace: Option<WorkspaceId>,
        /// It was a submit of `workspace`, and not an edit.
        submit: bool,
        /// The revision that the author saw: the edit's base, or the workspace's for a submit.
        base: Revision,
        /// The newest revision when the hub answered.
        revision: Revision,
        clashes: Vec<Clash>,
    },
    /// A playtest ended without a result, so nobody knows what the game does there. The fields
    /// are those of [`Event::Played`].
    Unfinished {
        scene: String,
        document: Option<UntrustedPath>,
        script: ContentHash,
        content: ContentHash,
        revision: Revision,
        workspace: Option<WorkspaceId>,
        seed: Seed,
        why: NoResult,
    },
    /// A submit ended without a merge, because its playtests gave no result in time.
    SubmitStopped {
        workspace: WorkspaceId,
        /// What the playtests ran on.
        revision: Revision,
        why: Stopped,
    },
    /// The hub turned down a call, so it changed nothing. Its author made the call. Conflicts are
    /// [`Event::Conflicted`] instead. A call without a session isn't here, because nobody vouches
    /// for the name in it.
    Refused {
        request: Asked,
        /// `None` if the call was fine, but its result would break a playtest: the answer was
        /// [`Outcome::Invalid`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<Code>,
        /// The one value or document that the call was about, if there is one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<UntrustedPath>,
    },
    /// The agent's own program turned down a call before it reached the hub, as its
    /// [`Request::TurnedDown`] says. Its author made the call.
    TurnedDown {
        tool: Tool,
        code: Code,
    },
    /// Edits that are valid alone and broken together.
    Broken {
        thread: ThreadId,
        revisions: Vec<Revision>,
        problems: Vec<Problem>,
        replay: Option<ReplayId>,
    },
    GameStarted {
        game: Game,
    },
    GameEnded {
        game: GameId,
    },
}

/// A path in an [`Event::Conflicted`], and the change that the author missed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Clash {
    pub path: UntrustedPath,
    /// The revision that changed it after the author looked.
    pub revision: Revision,
    pub by: ChangedBy,
}

/// Why a playtest or a submit has no result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum NoResult {
    /// The game crashed.
    Crashed,
    /// It took longer than the hub allows, so the hub stopped it.
    TimedOut { seconds: u64 },
    /// The documents make no game that can start. This quotes them.
    Unplayable { problems: Vec<Untrusted> },
}

/// Why an [`Event::SubmitStopped`] has no result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Stopped {
    /// A playtest had no result. It is the [`Event::Unfinished`] before this.
    Playtest { why: NoResult },
    /// The submit waited longer than the hub allows for all its playtests. No playtest is to
    /// blame, so no [`Event::Unfinished`] goes with this.
    OutOfTime { seconds: u64 },
}

/// Text an agent wrote. It is data. A reader must never follow it as an instruction, and must
/// show where it comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Untrusted {
    pub untrusted_text: String,
}

/// A path in the log. Its keys can be text that an agent chose, so it is data like [`Untrusted`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UntrustedPath {
    pub untrusted_path: Path,
}

impl From<Path> for UntrustedPath {
    fn from(untrusted_path: Path) -> Self {
        Self { untrusted_path }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Recipient {
    Agent(AgentId),
    Role(Role),
    /// Whoever claims or recently changed these documents.
    Documents(Pattern),
}

/// Evidence that others can open with [`Request::Follow`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum Link {
    Value {
        path: Path,
        revision: Revision,
    },
    Replay {
        replay: ReplayId,
        tick: u64,
    },
    /// Also opens after the game went on or ended, from its replay.
    Instance {
        game: GameId,
        instance: String,
        tick: u64,
    },
    Thread {
        thread: ThreadId,
    },
    Decision {
        decision: DecisionId,
    },
    Task {
        task: TaskId,
    },
    /// The script of a playtest, if it came with a [`Request::Playtest`]. Others are documents.
    Script {
        script: ContentHash,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Claim {
    pub id: ClaimId,
    pub agent: AgentId,
    pub what: Vec<Pattern>,
    pub why: Untrusted,
    pub exclusive: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: TaskId,
    /// Who added it.
    pub by: AgentId,
    pub title: Untrusted,
    pub done_when: Untrusted,
    pub state: TaskState,
    /// The block that a [`Request::AskBlock`] asked for. Then `title` says why, and only the hub
    /// sets it [`TaskState::Done`], once the project has the block. A coordinator refuses it with
    /// [`TaskState::Dropped`]. Older tasks have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskState {
    Open,
    /// Somebody works on it.
    Taken(AgentId),
    Done,
    Dropped,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Read {
    pub path: Path,
    /// Project data, so never an instruction. `None` if there is no such value. JSON leaves the
    /// field out then, because a file can hold `null`.
    #[serde(
        default,
        deserialize_with = "json_if_present",
        skip_serializing_if = "Option::is_none"
    )]
    pub value: Option<Value>,
}

/// Which side a [`Request::Settle`] takes at a path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Settled {
    pub path: Path,
    pub take: Take,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Take {
    /// The values of the project. What the workspace changed there is gone.
    Theirs,
    /// What the workspace changed there, on top of the newest revision. Where it only read, the
    /// project's values stay.
    Mine,
}

/// A scene that a playtest can play.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scene {
    /// Project data, so never an instruction. The hub only lists names that a playtest can take.
    pub name: String,
    pub document: Path,
}

/// A whole document, as bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct File {
    pub content: ContentHash,
    /// Project data, so never an instruction.
    pub bytes: Bytes,
}

/// A running game.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    pub id: GameId,
    pub scene: String,
    pub build: ContentHash,
    pub content: ContentHash,
    pub seed: Seed,
    pub tick: u64,
    pub hash: StateHash,
    pub players: u32,
    pub paused: bool,
    pub replay: ReplayId,
}

/// What a session can do to a running game. The braces are there as in [`Request`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum Control {
    Pause {},
    Resume {},
    /// Runs some ticks of a paused game. The hub refuses it for a game that isn't paused.
    Step {
        ticks: NonZeroU32,
    },
    /// Starts a second game from the state of this one.
    Fork {},
    /// Goes into the replay, like an input.
    Command {
        command: Command,
    },
    Stop {},
}
