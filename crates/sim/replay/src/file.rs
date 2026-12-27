//! The replay file: a header, the inputs, some snapshots and a hash per tick.

use kepler_ecs::codec::{CodecError, Reader, Writer};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::fmt;
use xxhash_rust::xxh3::xxh3_64;

const MAGIC: [u8; 4] = *b"KRPL";

/// The version of the file format. A reader refuses every other one, with both numbers.
pub const FORMAT: u32 = 3;

/// Whether a file that starts with these bytes is a replay, of any [`FORMAT`] and maybe damaged.
#[must_use]
pub fn is_replay(start: &[u8]) -> bool {
    start.starts_with(&MAGIC)
}

/// The [`NAME`](crate::Game::NAME) of the game that a replay is of. It says how to read the inputs.
///
/// # Errors
/// If these aren't the bytes of a replay in this [`FORMAT`], or they are damaged.
pub fn game_of(bytes: &[u8]) -> Result<String, Unreadable> {
    // The first field of a `Replay`.
    let game = Reader::new(checked(bytes)?).value();
    game.map_err(|e| Unreadable::Damaged(e.to_string()))
}

/// The bytes after the head, if they are still those that were written.
fn checked(bytes: &[u8]) -> Result<&[u8], Unreadable> {
    let (head, body) = bytes.split_at_checked(16).ok_or(Unreadable::NotAReplay)?;
    if !is_replay(head) {
        return Err(Unreadable::NotAReplay);
    }
    let format = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
    if format != FORMAT {
        return Err(Unreadable::Format(format));
    }
    if head[8..] != xxh3_64(body).to_le_bytes() {
        return Err(Unreadable::Damaged("its checksum is wrong".into()));
    }
    Ok(body)
}

/// What a run depends on besides its inputs. Another value means the hashes can't match.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    /// The engine that ran it.
    pub build: u64,
    /// The data that designers wrote.
    pub content: u64,
    /// The scripts. 0 if there are none.
    pub scripts: u64,
    pub seed: u64,
}

/// An input, and the tick at which it came.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Timed<I> {
    pub tick: u64,
    pub input: I,
}

/// The whole state at a tick, after the inputs of that tick.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub tick: u64,
    pub bytes: Vec<u8>,
}

/// Where a run left another one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    /// The [`Replay::id`] of the other run.
    pub run: u64,
    /// What the other run depended on. Its content can differ from that of the branch.
    pub header: Header,
    pub tick: u64,
    /// The state at that tick, after the inputs that the other run had there. Those of the branch
    /// come after it.
    pub state: Vec<u8>,
}

/// A recorded run.
///
/// Tick `t` is the moment when the world has run `t` ticks. Its inputs come first, then its hash
/// and snapshot are taken, then the next tick runs. The last tick runs no more.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Replay<I> {
    /// Which game it is of. [`game_of`] reads only this, so it stays the first field.
    pub game: String,
    pub header: Header,
    /// `None` if the run began at tick 0.
    pub origin: Option<Origin>,
    /// In the order they came, so their ticks never go down.
    pub inputs: Vec<Timed<I>>,
    pub snapshots: Vec<Snapshot>,
    /// One per tick, from the first one to the last one.
    pub hashes: Vec<u64>,
}

impl<I> Replay<I> {
    /// 0, or the tick at which it left another run.
    #[must_use]
    pub fn first(&self) -> u64 {
        self.origin.as_ref().map_or(0, |origin| origin.tick)
    }

    #[must_use]
    pub fn last(&self) -> u64 {
        self.first().saturating_add(self.ticks())
    }

    /// How many ticks it ran.
    #[must_use]
    pub fn ticks(&self) -> u64 {
        self.hashes.len().saturating_sub(1) as u64
    }

    /// The state hash of a tick. `None` if the run doesn't have the tick.
    #[must_use]
    pub fn hash_at(&self, tick: u64) -> Option<u64> {
        let index = usize::try_from(tick.checked_sub(self.first())?).ok()?;
        self.hashes.get(index).copied()
    }

    /// The last snapshot at this tick or before it.
    #[must_use]
    pub fn snapshot_before(&self, tick: u64) -> Option<&Snapshot> {
        let after = self.snapshots.partition_point(|s| s.tick <= tick);
        self.snapshots[..after].last()
    }

    /// The inputs of one tick.
    pub fn inputs_at(&self, tick: u64) -> impl Iterator<Item = &I> {
        let start = self.inputs.partition_point(|i| i.tick < tick);
        self.inputs[start..]
            .iter()
            .take_while(move |i| i.tick == tick)
            .map(|i| &i.input)
    }

    /// Whether this run can be played here.
    ///
    /// # Errors
    /// Names the first value of the header that differs from `here`. The seed isn't compared: the
    /// replay brings its own.
    pub fn fits(&self, here: &Header) -> Result<(), Refused> {
        let pairs = [
            (What::Build, self.header.build, here.build),
            (What::Content, self.header.content, here.content),
            (What::Scripts, self.header.scripts, here.scripts),
        ];
        match pairs
            .into_iter()
            .find(|(_, recorded, here)| recorded != here)
        {
            Some((what, recorded, here)) => Err(Refused {
                what,
                recorded,
                here,
            }),
            None => Ok(()),
        }
    }

    fn valid(&self) -> Result<(), String> {
        if self.hashes.is_empty() {
            return Err("it has no hash".into());
        }
        let (first, last) = (self.first(), self.last());
        if last - first != self.ticks() {
            return Err("its ticks are too high".into());
        }
        if self.inputs.windows(2).any(|w| w[0].tick > w[1].tick) {
            return Err("its inputs are out of order".into());
        }
        if self.inputs.first().is_some_and(|i| i.tick < first) {
            return Err("an input comes before the first tick".into());
        }
        if self.inputs.last().is_some_and(|i| i.tick > last) {
            return Err("an input comes after the last tick".into());
        }
        if self.snapshots.windows(2).any(|w| w[0].tick >= w[1].tick) {
            return Err("its snapshots are out of order".into());
        }
        if self.snapshots.first().is_some_and(|s| s.tick < first) {
            return Err("a snapshot comes before the first tick".into());
        }
        if self.snapshots.last().is_some_and(|s| s.tick > last) {
            return Err("a snapshot comes after the last tick".into());
        }
        Ok(())
    }
}

impl<I: Serialize> Replay<I> {
    /// # Errors
    /// If an input holds a value that the [codec](kepler_ecs::codec) refuses, such as a NaN.
    pub fn to_bytes(&self) -> Result<Vec<u8>, CodecError> {
        let body = self.body()?;
        let mut bytes = Vec::with_capacity(body.len() + 16);
        bytes.extend(MAGIC);
        bytes.extend(FORMAT.to_le_bytes());
        bytes.extend(xxh3_64(&body).to_le_bytes());
        bytes.extend(body);
        Ok(bytes)
    }

    /// Names this very run: another one has another id.
    ///
    /// # Errors
    /// As [`to_bytes`](Self::to_bytes).
    pub fn id(&self) -> Result<u64, CodecError> {
        Ok(xxh3_64(&self.body()?))
    }

    fn body(&self) -> Result<Vec<u8>, CodecError> {
        let mut body = Writer::new();
        body.value(self)?;
        Ok(body.into_bytes())
    }
}

impl<I: DeserializeOwned> Replay<I> {
    /// # Errors
    /// If these aren't the bytes of a replay in this [`FORMAT`], or they are damaged.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Unreadable> {
        let mut reader = Reader::new(checked(bytes)?);
        let replay: Self = reader
            .value()
            .map_err(|e| Unreadable::Damaged(e.to_string()))?;
        if !reader.is_empty() {
            return Err(Unreadable::Damaged("bytes follow the end".into()));
        }
        replay.valid().map_err(Unreadable::Damaged)?;
        Ok(replay)
    }
}

/// Why bytes aren't a replay that this build can read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unreadable {
    NotAReplay,
    /// Another version of the format.
    Format(u32),
    Damaged(String),
}

impl fmt::Display for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAReplay => f.write_str("not a replay file"),
            Self::Format(found) => write!(
                f,
                "the replay has format {found}, and this build reads format {FORMAT}"
            ),
            Self::Damaged(why) => write!(f, "the replay is damaged: {why}"),
        }
    }
}

impl std::error::Error for Unreadable {}

/// A value of the [`Header`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Build,
    Content,
    Scripts,
}

/// The replay comes from another build, content or scripts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused {
    pub what: What,
    pub recorded: u64,
    pub here: u64,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (what, fix) = match self.what {
            What::Build => ("build", "play it with the build that recorded it"),
            What::Content => (
                "content",
                "play it with the content that it was recorded with",
            ),
            What::Scripts => (
                "scripts",
                "play it with the scripts that it was recorded with",
            ),
        };
        write!(
            f,
            "the replay was recorded with {what} {:016x}, and this is {what} {:016x}: {fix}",
            self.recorded, self.here
        )
    }
}

impl std::error::Error for Refused {}
