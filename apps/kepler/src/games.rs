//! The games that `kepler play` and `kepler replay` know. This is the one place where the commands
//! and the games meet: [`GAMES`] has a line for each, and [`Start`] is what a game must bring.

use std::{path::Path, sync::Arc};

use kepler_arena::{Arena, DOCUMENTS, Setup};
use kepler_replay::{Game, Header, Recorder, ugas::Ugas, why::Explain};

use crate::play::{self, Failure, Line, Played, Script, read_json, run_steps, wrong};
use crate::project::{Folder, Run};
use crate::replay;

/// How the commands run on one game.
pub struct Connected {
    /// As its replays say it.
    pub name: &'static str,
    pub play: fn(&play::Options) -> Result<u8, Failure>,
    pub replay: fn(&replay::Command) -> Result<replay::Answer, Failure>,
}

const GAMES: [Connected; 2] = [
    Connected {
        name: Ugas::NAME,
        play: play::play::<Script>,
        replay: replay::run_on::<Script>,
    },
    Connected {
        name: Run::NAME,
        play: play::play::<Folder>,
        replay: replay::run_on::<Folder>,
    },
];

/// What `play <game> --hub` records. `kepler replay` reads it, but `kepler play` can't start it
/// from a script. It goes once #963 runs live through a project.
const RECORDED_LIVE: Connected = Connected {
    name: play::LIVE,
    play: play::play::<Live>,
    replay: replay::run_on::<Live>,
};

/// The game of a replay with this name.
pub fn find_recorded(name: &str) -> Result<&'static Connected, String> {
    if name == RECORDED_LIVE.name {
        return Ok(&RECORDED_LIVE);
    }
    find(name)
}

/// The game with this name.
pub fn find(name: &str) -> Result<&'static Connected, String> {
    let game = GAMES.iter().find(|game| game.name == name);
    game.ok_or_else(|| {
        let names = GAMES.map(|game| format!("`{}`", game.name));
        let (last, first) = names.split_last().expect("there are games");
        let names = format!("{} and {last}", first.join(", "));
        format!("this program doesn't know the game `{name}`, only {names}")
    })
}

/// What a run starts from. It is ready to run, so a game can start from it many times.
pub trait Start: Sized {
    type Game: Explain;

    /// The option that names the files to [`read`](Self::read).
    const OPTION: &'static str;

    fn read(path: &Path) -> Result<Self, Failure>;

    /// What there is without the option. `None` if somebody has to say it.
    fn built_in() -> Option<Self>;

    /// Plays a whole script, with the documents in a folder if somebody named one.
    fn play(script: &Path, documents: Option<&Path>) -> Result<Played<InputOf<Self>>, Failure>;

    fn header(&self, seed: u64) -> Result<Header, Failure>;

    /// The game at tick 0.
    fn start(&self, seed: u64) -> Result<Self::Game, Failure>;

    /// Whether a run that began with `before` can go on with this.
    fn can_follow(&self, before: &Self) -> Result<(), Failure>;

    /// Runs the steps in this file from the tick where the recorder is. Returns what they print.
    fn run(&self, recorder: &mut Recorder<Self::Game>, steps: &Path) -> Result<Vec<Line>, Failure>;
}

pub type InputOf<S> = <<S as Start>::Game as Game>::Input;

impl Start for Script {
    type Game = Ugas;

    const OPTION: &'static str = "--script";

    fn read(path: &Path) -> Result<Self, Failure> {
        read_json(path)
    }

    fn built_in() -> Option<Self> {
        None
    }

    fn play(script: &Path, documents: Option<&Path>) -> Result<Played<InputOf<Self>>, Failure> {
        if documents.is_some() {
            return Err(wrong("a scene has no documents"));
        }
        Self::read(script)?.play()
    }

    fn header(&self, seed: u64) -> Result<Header, Failure> {
        Ok(Header {
            build: kepler_replay::build(),
            content: self.scene.hash().map_err(wrong)?,
            scripts: 0,
            seed,
        })
    }

    fn start(&self, seed: u64) -> Result<Ugas, Failure> {
        Ugas::new(&self.scene, seed).map_err(|e| wrong(format!("the scene can't start: {e}")))
    }

    fn can_follow(&self, before: &Self) -> Result<(), Failure> {
        self.scene.can_follow(&before.scene).map_err(wrong)
    }

    fn run(&self, recorder: &mut Recorder<Ugas>, steps: &Path) -> Result<Vec<Line>, Failure> {
        run_steps(recorder, &read_json::<Vec<_>>(steps)?)
    }
}

/// The content of a live run: what this program was built with. Nobody gives other content.
pub struct Live(Arc<Setup>);

impl Start for Live {
    type Game = Arena;

    const OPTION: &'static str = "no content";

    fn read(_: &Path) -> Result<Self, Failure> {
        Err(wrong(
            "a live run takes no content: it has what this program was built with",
        ))
    }

    fn built_in() -> Option<Self> {
        let setup = Setup::from_texts(&DOCUMENTS).expect("the live tests load them");
        Some(Self(Arc::new(setup)))
    }

    fn play(_: &Path, _: Option<&Path>) -> Result<Played<InputOf<Self>>, Failure> {
        Err(wrong(format!("{} runs only live, with --hub", play::LIVE)))
    }

    fn header(&self, seed: u64) -> Result<Header, Failure> {
        Ok(self.0.header(seed))
    }

    fn start(&self, seed: u64) -> Result<Self::Game, Failure> {
        Ok(Self::Game::new(&self.0, seed))
    }

    fn can_follow(&self, before: &Self) -> Result<(), Failure> {
        self.0.can_follow(&before.0).map_err(wrong)
    }

    fn run(&self, _: &mut Recorder<Self::Game>, _: &Path) -> Result<Vec<Line>, Failure> {
        Err(wrong(
            "a live run goes on only with its own inputs: leave out --steps",
        ))
    }
}
