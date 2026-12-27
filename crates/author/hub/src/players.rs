//! Processes that play for the hub, and who gets one when.
//!
//! A game runs in a process of its own, because nothing else can stop it: a script that never ends,
//! or a crash in native code, takes that process and not the hub. The next playtest gets a new one.
//! A process stays between playtests, because it keeps the worlds that it loaded.

use std::{
    collections::VecDeque,
    io::{self, BufRead, BufReader, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

use kepler_protocol::{
    ContentHash, Pattern,
    hub::{Code, FromHub, Refusal},
};

use crate::{
    Hub,
    game::{HELLO, Order, Played},
    owner,
    playtest::{Begun, Run},
};

/// How the hub plays a game.
pub struct Playtests {
    /// The documents that the game is made of. An edit elsewhere doesn't make a loaded world old.
    pub documents: Pattern,
    /// A program that calls [`serve_playtests`](crate::serve_playtests).
    pub program: Program,
    /// How long one playtest may take.
    pub longest: Duration,
}

/// Makes the command that starts the program.
pub type Program = Arc<dyn Fn() -> io::Result<Command> + Send + Sync>;

/// How many play at once. Each has its worlds, so more of them also load more often.
const AT_ONCE: usize = 2;
/// How many wait for their turn, of all agents and of one.
const MAX_QUEUE: usize = 32;
const MAX_MINE: usize = 4;
/// Nobody gets a turn after this. A client is gone after two minutes.
const PATIENCE: Duration = Duration::from_secs(60);
/// How long a new process may take until it is ready.
const START: Duration = Duration::from_secs(20);

struct Player {
    child: Child,
    to: ChildStdin,
    lines: Receiver<String>,
}

impl Drop for Player {
    fn drop(&mut self) {
        // It holds nothing that somebody could lose.
        let _ = self.child.kill();
        let _ = self.child.wait();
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
    fn start(program: &Program) -> io::Result<Self> {
        let mut command = program()?;
        // What a game prints can hold anything that is in the project. It isn't for this terminal.
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command.spawn()?;
        let gone = || io::Error::other("it has no input or output");
        let to = child.stdin.take().ok_or_else(gone)?;
        let from = child.stdout.take().ok_or_else(gone)?;
        let (line, lines) = channel();
        // From here on, it is stopped if something fails.
        let player = Self { child, to, lines };
        thread::Builder::new().spawn(move || {
            let mut from = BufReader::new(from).lines().map_while(Result::ok);
            // Ends when the process does.
            if from.any(|line| line == HELLO) && line.send(HELLO.into()).is_ok() {
                from.map_while(|answer| line.send(answer).ok())
                    .for_each(drop);
            }
        })?;
        match player.lines.recv_timeout(START) {
            Ok(_) => Ok(player),
            Err(_) => Err(io::Error::other(
                "it isn't a player, or it isn't ready in time",
            )),
        }
    }

    fn play(&mut self, order: &Order, longest: Duration) -> Result<Played, Lost> {
        let mut line = serde_json::to_vec(order).map_err(|_| Lost::Broken)?;
        line.push(b'\n');
        // It reads on a thread of its own, so this doesn't wait for a game.
        self.to.write_all(&line).map_err(|_| Lost::Broken)?;
        let answer = self.lines.recv_timeout(longest).map_err(|e| match e {
            RecvTimeoutError::Timeout => Lost::Late,
            RecvTimeoutError::Disconnected => Lost::Broken,
        })?;
        serde_json::from_str(&answer).map_err(|_| Lost::Broken)
    }
}

/// A playtest and who wants its answer.
struct Turn {
    run: Run,
    reply: Sender<FromHub>,
}

/// A playtest that ended, on its way to the owner of the hub.
pub(crate) struct Ended {
    lane: usize,
    turn: Turn,
    played: Result<Played, Refusal>,
}

/// A thread with a process, for one playtest after the other.
struct Lane {
    turns: Sender<Turn>,
    is_free: bool,
    /// What it played last, so it has that world.
    last: Option<ContentHash>,
}

pub(crate) struct Players {
    documents: Pattern,
    lanes: Vec<Lane>,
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
        let Playtests {
            documents,
            program,
            longest,
        } = playtests;
        let lanes = (0..AT_ONCE).map(|lane| {
            let (turns, received) = channel::<Turn>();
            let (program, orders) = (Arc::clone(&program), orders.clone());
            let work = move || {
                let mut player = None;
                for turn in received {
                    let played = play(&mut player, &program, &turn.run.order, longest);
                    let ended = Ended { lane, turn, played };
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
        Ok(Self {
            documents,
            lanes: lanes.collect::<io::Result<_>>()?,
            queue: VecDeque::new(),
        })
    }

    /// Takes a [`Request::Playtest`](kepler_protocol::hub::Request::Playtest).
    pub fn take(&mut self, hub: &mut Hub, job: owner::Job) {
        let owner::Job { call, reply } = job;
        let run = match hub.begin_playtest(call, &self.documents) {
            Begun::Answered(answer) => {
                // An error means that the client is gone, here and below.
                let _ = reply.send(answer);
                return;
            }
            Begun::Run(run) => run,
        };
        let is_mine = |(turn, _): &&(Turn, Instant)| turn.run.by.agent == run.by.agent;
        let mine = self.queue.iter().filter(is_mine).count();
        if self.queue.len() >= MAX_QUEUE || mine >= MAX_MINE {
            let why = "too many playtests wait already. Nothing ran. Try again when one is done";
            let _ = reply.send(hub.end_playtest(run, Err(refusal(Code::NotAllowed, why))));
            return;
        }
        self.queue.push_back((Turn { run, reply }, Instant::now()));
        self.go_on(hub);
    }

    pub fn ended(&mut self, hub: &mut Hub, ended: Ended) {
        let Ended {
            lane,
            turn: Turn { run, reply },
            played,
        } = ended;
        self.lanes[lane].is_free = true;
        let _ = reply.send(hub.end_playtest(run, played));
        self.go_on(hub);
    }

    /// Starts who waits, as long as there is room.
    fn go_on(&mut self, hub: &mut Hub) {
        while self.lanes.iter().any(|lane| lane.is_free)
            && let Some((Turn { run, reply }, since)) = self.queue.pop_front()
        {
            // Maybe an equal one ended since.
            if let Some(report) = hub.known_result(&run) {
                let _ = reply.send(hub.end_reused(run, report));
                continue;
            }
            if since.elapsed() > PATIENCE {
                let why = "other playtests took too long, so this one didn't run. Try again";
                let _ = reply.send(hub.end_playtest(run, Err(refusal(Code::Internal, why))));
                continue;
            }
            // Best the one that has this world, then one that has a process.
            let content = run.order.content;
            let mut free: Vec<_> = self.lanes.iter_mut().filter(|lane| lane.is_free).collect();
            free.sort_by_key(|lane| (lane.last != Some(content), lane.last.is_none()));
            if let Some(lane) = free.into_iter().next() {
                (lane.is_free, lane.last) = (false, Some(content));
                // Its thread only ends with the hub.
                let _ = lane.turns.send(Turn { run, reply });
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
) -> Result<Played, Refusal> {
    let mut ready = match player.take() {
        Some(ready) => ready,
        None => Player::start(program).map_err(|e| explain(&Lost::NoStart(e), longest))?,
    };
    // One that got lost isn't used again.
    let played = ready.play(order, longest);
    let played = played.map_err(|lost| explain(&lost, longest))?;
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
