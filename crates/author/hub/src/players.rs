//! Processes that play for the hub, and who gets one when.
//!
//! A game runs in a process of its own, because nothing else can stop it: a script that never ends,
//! or a crash in native code, takes that process and not the hub. The next playtest gets a new one.
//! A process stays between playtests, because it keeps the worlds that it loaded.

use std::{
    collections::VecDeque,
    io::{self, BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel},
    },
    thread,
    time::{Duration, Instant},
};

use kepler_protocol::{
    ContentHash, Path, Pattern,
    edit::Edit,
    hub::{Code, FromHub, NoResult, Refusal, Untrusted},
};

use crate::{
    Hub,
    game::{HELLO, Order, Played},
    owner,
    playtest::{Begun, Run},
    submit::Submits,
};

/// How the hub plays a game.
pub struct Playtests {
    /// The documents that the game is made of. An edit elsewhere doesn't make a loaded world old.
    pub documents: Pattern,
    /// The playtests of the project. Each is a document with a script.
    pub scripts: Pattern,
    /// The scene that they play.
    pub scene: String,
    /// A program that calls [`serve_playtests`](crate::serve_playtests).
    pub program: Program,
    /// Which scenes a document of the game holds.
    pub scenes: Scenes,
    /// How long one playtest may take, with the start of its process.
    pub longest: Duration,
}

impl Playtests {
    /// Whether a change there can change what a playtest of the project gives.
    pub(crate) fn has(&self, path: &Path) -> bool {
        self.documents.matches(path) || self.scripts.matches(path)
    }
}

/// Makes the command that starts the program.
pub type Program = Arc<dyn Fn() -> io::Result<Command> + Send + Sync>;

/// The names of the scenes in a document, from its name and its text. Only the game knows how a
/// document says that it is a scene. It is project data, so the hub lists only names that a playtest
/// can take.
pub type Scenes = Arc<dyn Fn(&str, &str) -> Vec<String> + Send + Sync>;

/// How many play at once. Each has its worlds, so more of them also load more often.
pub(crate) const AT_ONCE: usize = 2;
/// How many wait for their turn, of all agents and of one.
const MAX_QUEUE: usize = 32;
const MAX_MINE: usize = 4;
/// Nobody gets a turn after this. A client is gone after two minutes.
const PATIENCE: Duration = Duration::from_secs(60);

struct Player {
    /// Only `None` when it is dropped.
    child: Option<Child>,
    /// Lines for a thread that writes them. A process that doesn't read blocks only that thread.
    orders: Sender<Vec<u8>>,
    /// `None` if it ended, or if it doesn't listen anymore.
    said: Receiver<Option<String>>,
}

impl Drop for Player {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            // It holds nothing that somebody could lose. This also ends its two threads.
            let _ = child.kill();
            // Nobody waits for its end, because the system may take its time.
            let _ = thread::Builder::new().spawn(move || child.wait());
        }
    }
}

enum Lost {
    /// It took too long.
    Late,
    /// It ended, or said something that isn't an answer.
    Broken,
    /// There is none.
    NoStart(io::Error),
}

impl Player {
    fn start(program: &Program, until: Instant) -> io::Result<Self> {
        let mut command = program()?;
        // What a game prints can hold anything that is in the project. It isn't for this terminal.
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command.spawn()?;
        let (to, from) = (child.stdin.take(), child.stdout.take());
        let (orders, lines) = channel::<Vec<u8>>();
        let (say, said) = channel();
        // From here on, it is stopped if something fails.
        let player = Self {
            child: Some(child),
            orders,
            said,
        };
        let gone = || io::Error::other("it has no input or output");
        let (mut to, from) = (to.ok_or_else(gone)?, from.ok_or_else(gone)?);
        let deaf = say.clone();
        thread::Builder::new().spawn(move || {
            if lines.iter().any(|line| to.write_all(&line).is_err()) {
                let _ = deaf.send(None);
            }
        })?;
        thread::Builder::new().spawn(move || {
            let mut from = BufReader::new(from).lines().map_while(Result::ok);
            // Ends when the process does.
            if from.any(|line| line == HELLO) && say.send(Some(HELLO.into())).is_ok() {
                from.map_while(|answer| say.send(Some(answer)).ok())
                    .for_each(drop);
            }
            let _ = say.send(None);
        })?;
        match player.hear(until) {
            Ok(_) => Ok(player),
            Err(_) => Err(io::Error::other(
                "it isn't a player, or it isn't ready in time",
            )),
        }
    }

    /// The next line that it says.
    fn hear(&self, until: Instant) -> Result<String, Lost> {
        let left = until.saturating_duration_since(Instant::now());
        match self.said.recv_timeout(left) {
            Ok(Some(line)) => Ok(line),
            Ok(None) | Err(RecvTimeoutError::Disconnected) => Err(Lost::Broken),
            Err(RecvTimeoutError::Timeout) => Err(Lost::Late),
        }
    }

    /// Whether it still runs and said nothing since its last answer.
    fn is_ready(&self) -> bool {
        matches!(self.said.try_recv(), Err(TryRecvError::Empty))
    }

    fn play(&self, order: &Order, until: Instant) -> Result<Played, Lost> {
        let mut line = serde_json::to_vec(order).map_err(|_| Lost::Broken)?;
        line.push(b'\n');
        self.orders.send(line).map_err(|_| Lost::Broken)?;
        serde_json::from_str(&self.hear(until)?).map_err(|_| Lost::Broken)
    }
}

/// A playtest and who wants its answer.
struct Turn {
    run: Run,
    to: To,
}

enum To {
    Client(Sender<FromHub>),
    /// The number of a [submit](crate::submit).
    Submit(u64),
}

/// A playtest that ended, on its way to the owner of the hub.
pub(crate) struct Ended {
    lane: usize,
    turn: Turn,
    played: Result<Played, Refusal>,
    /// Why the game gave no result, if it crashed or took too long.
    lost: Option<NoResult>,
}

/// A thread with a process, for one playtest after the other.
struct Lane {
    turns: Sender<Turn>,
    is_free: bool,
    /// What it played last, so it has that world.
    last: Option<ContentHash>,
}

pub(crate) struct Players {
    game: Playtests,
    submits: Submits,
    lanes: Vec<Lane>,
    /// Each with the end of its patience. The first one is the next to end.
    queue: VecDeque<(Turn, Instant)>,
}

fn refusal(code: Code, message: impl Into<String>) -> Refusal {
    Refusal {
        code,
        message: message.into(),
    }
}

impl Players {
    /// The processes start with the first playtests, so a hub that nobody plays on has none.
    pub fn new(playtests: Playtests, orders: &Sender<owner::Order>) -> io::Result<Self> {
        let longest = playtests.longest;
        let lanes = (0..AT_ONCE).map(|lane| {
            let (turns, received) = channel::<Turn>();
            let (program, orders) = (Arc::clone(&playtests.program), orders.clone());
            let work = move || {
                let mut player = None;
                for turn in received {
                    let (played, lost) = match play(&mut player, &program, &turn.run.order, longest)
                    {
                        Ok(played) => (Ok(played), None),
                        Err((refusal, lost)) => (Err(refusal), lost),
                    };
                    let ended = Ended {
                        lane,
                        turn,
                        played,
                        lost,
                    };
                    if orders.send(owner::Order::Played(Box::new(ended))).is_err() {
                        return;
                    }
                }
            };
            thread::Builder::new().spawn(work)?;
            Ok(Lane {
                turns,
                is_free: true,
                last: None,
            })
        });
        let lanes = lanes.collect::<io::Result<_>>()?;
        Ok(Self {
            game: playtests,
            submits: Submits::default(),
            lanes,
            queue: VecDeque::new(),
        })
    }

    /// Takes a [`Request::Playtest`](kepler_protocol::hub::Request::Playtest).
    pub fn take(&mut self, hub: &mut Hub, job: owner::Job) {
        let owner::Job { call, reply } = job;
        let run = match hub.begin_playtest(call, &self.game.documents) {
            Begun::Answered(answer) => {
                // An error means that the client is gone, here and below.
                let _ = reply.send(answer);
                return;
            }
            Begun::Run(run) => run,
        };
        let is_mine = |(turn, _): &&(Turn, Instant)| {
            matches!(turn.to, To::Client(_)) && turn.run.by.agent == run.by.agent
        };
        let mine = self.queue.iter().filter(is_mine).count();
        if self.queue.len() >= MAX_QUEUE || mine >= MAX_MINE {
            let why = "too many playtests wait already. Nothing ran. Try again when one is done";
            let _ = reply.send(hub.end_playtest(run, Err(refusal(Code::NotAllowed, why))));
            return;
        }
        let now = Instant::now();
        let to = To::Client(reply);
        self.queue.push_back((Turn { run, to }, now + PATIENCE));
        self.go_on(hub, now);
    }

    /// Takes a [`Request::Submit`](kepler_protocol::hub::Request::Submit).
    pub fn submit(&mut self, hub: &mut Hub, job: owner::Job) {
        if let Some(id) = self.submits.take(hub, job) {
            let now = Instant::now();
            self.go_on_with(hub, id, now);
            self.go_on(hub, now);
        }
    }

    /// Takes a [`Request::Scenes`](kepler_protocol::hub::Request::Scenes).
    pub fn scenes(&self, hub: &mut Hub, job: owner::Job) {
        let _ = job.reply.send(hub.scenes(job.call, &self.game));
    }

    /// Refuses an edit that has to go through a workspace, so that the playtests run.
    pub fn check_direct(&self, hub: &Hub, edit: &Edit) -> Result<(), Refusal> {
        hub.check_direct(edit, &self.game)
    }

    /// A submit has at most [`AT_ONCE`] playtests in the queue, so they don't keep others out.
    fn go_on_with(&mut self, hub: &mut Hub, id: u64, now: Instant) {
        let Some(runs) = self.submits.go_on(hub, id, &self.game) else {
            // Nobody needs the others of a submit that ended.
            let is_its = |to: &To| matches!(to, To::Submit(of) if *of == id);
            self.queue.retain(|(turn, _)| !is_its(&turn.to));
            return;
        };
        for run in runs {
            let to = To::Submit(id);
            self.queue.push_back((Turn { run, to }, now + PATIENCE));
        }
    }

    /// Tells what became of a playtest. One without a result goes into the log first.
    fn tell(
        &mut self,
        hub: &mut Hub,
        turn: Turn,
        played: Result<Played, Refusal>,
        lost: Option<NoResult>,
        now: Instant,
    ) {
        let Turn { run, to } = turn;
        let lost = match &played {
            Ok(Played::Unplayable(problems)) => Some(NoResult::Unplayable {
                problems: problems
                    .iter()
                    .map(|problem| Untrusted {
                        untrusted_text: problem.clone(),
                    })
                    .collect(),
            }),
            _ => lost,
        };
        // A log that can't be written fails the next call that writes too.
        let played = match lost
            .as_ref()
            .map(|lost| hub.log_unfinished(&run, lost.clone()))
        {
            Some(Err(refusal)) => Err(refusal),
            _ => played,
        };
        match to {
            To::Client(reply) => {
                let _ = reply.send(hub.end_playtest(run, played));
            }
            To::Submit(id) => {
                let noted = played
                    .as_ref()
                    .map_or(Ok(()), |played| hub.note_playtest(&run, played));
                self.submits
                    .ended(hub, id, &run, &noted.and(played), lost.as_ref());
                self.go_on_with(hub, id, now);
            }
        }
    }

    pub fn ended(&mut self, hub: &mut Hub, ended: Ended) {
        let Ended {
            lane,
            turn,
            played,
            lost,
        } = ended;
        self.lanes[lane].is_free = true;
        let now = Instant::now();
        self.tell(hub, turn, played, lost, now);
        self.go_on(hub, now);
    }

    /// When somebody in the queue has waited long enough. [`Self::go_on`] is due then.
    pub fn until(&self) -> Option<Instant> {
        self.queue.front().map(|(_, until)| *until)
    }

    /// Starts who waits, as long as there is room, and refuses who waited too long.
    pub fn go_on(&mut self, hub: &mut Hub, now: Instant) {
        let is_free = |lanes: &[Lane]| lanes.iter().any(|lane| lane.is_free);
        while let Some((turn, until)) = self
            .queue
            .pop_front_if(|(_, until)| *until <= now || is_free(&self.lanes))
        {
            // Maybe an equal one ended since.
            if let Some(seen) = hub.known_result(&turn.run) {
                let Turn { run, to } = turn;
                match to {
                    To::Client(reply) => {
                        let _ = reply.send(hub.end_reused(run, seen.report));
                    }
                    To::Submit(id) => {
                        // It finds the result by itself.
                        self.submits.not_needed(id, &run);
                        self.go_on_with(hub, id, now);
                    }
                }
                continue;
            }
            if until <= now {
                let why = "other playtests took too long, so this one didn't run. Try again";
                self.tell(hub, turn, Err(refusal(Code::Internal, why)), None, now);
                continue;
            }
            // Best the one that has this world, then one that has a process.
            let content = turn.run.order.content;
            let mut free: Vec<_> = self.lanes.iter_mut().filter(|lane| lane.is_free).collect();
            free.sort_by_key(|lane| (lane.last != Some(content), lane.last.is_none()));
            if let Some(lane) = free.into_iter().next() {
                (lane.is_free, lane.last) = (false, Some(content));
                // Its thread only ends with the hub.
                let _ = lane.turns.send(turn);
            }
        }
    }
}

/// Plays with this lane's process, or with a new one if there is none.
fn play(
    player: &mut Option<Player>,
    program: &Program,
    order: &Order,
    longest: Duration,
) -> Result<Played, (Refusal, Option<NoResult>)> {
    // For all of it. Whatever fails until then, the process is stopped and the lane goes on.
    let until = Instant::now() + longest;
    let ready = match player.take().filter(Player::is_ready) {
        Some(ready) => ready,
        None => Player::start(program, until)
            .map_err(|e| (explain(&Lost::NoStart(e), longest), None))?,
    };
    // One that got lost isn't used again.
    let played = ready.play(order, until);
    let played = played.map_err(|lost| {
        let no_result = match lost {
            Lost::Late => Some(NoResult::TimedOut {
                seconds: longest.as_secs(),
            }),
            Lost::Broken => Some(NoResult::Crashed),
            Lost::NoStart(_) => None,
        };
        (explain(&lost, longest), no_result)
    })?;
    *player = Some(ready);
    Ok(played)
}

fn explain(lost: &Lost, longest: Duration) -> Refusal {
    match lost {
        Lost::Late => refusal(
            Code::BadRequest,
            format!(
                "the playtest took longer than {} seconds, so the hub stopped it. Use a shorter \
                 script, or look for something in the game that never ends",
                longest.as_secs()
            ),
        ),
        Lost::Broken => refusal(
            Code::Internal,
            "the game crashed in this playtest. The hub goes on, and the next playtest starts it \
             again. Look at what you changed last",
        ),
        Lost::NoStart(e) => refusal(
            Code::Internal,
            format!("the hub can't start the program that plays the game: {e}"),
        ),
    }
}
