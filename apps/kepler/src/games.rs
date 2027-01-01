//! The games that `kepler play` and `kepler replay` know. This is the one place where the commands
//! and the games meet: [`GAMES`] has a line for each, and [`Start`] is what a game must bring.

use std::{path::Path, sync::Arc};

use kepler_arena::{Arena, DOCUMENTS, Input, Keys, ScriptClock, Setup};
use kepler_protocol::{InputValue, playtest};
use kepler_replay::{Game, Header, Recorder, ugas::Ugas, why::Explain};
use kepler_ugas::TagId;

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

const GAMES: [Connected; 3] = [
    Connected {
        name: Ugas::NAME,
        play: play::play::<Script>,
        replay: replay::run_on::<Script>,
    },
    Connected {
        name: Arena::NAME,
        play: play::play::<Documents>,
        replay: replay::run_on::<Documents>,
    },
    Connected {
        name: Run::NAME,
        play: play::play::<Folder>,
        replay: replay::run_on::<Folder>,
    },
];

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
            return Err(wrong(
                "a scene has no --documents. Do you mean --game arena?",
            ));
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

/// The documents of arena.
pub struct Documents(Arc<Setup>);

/// Of a script that names no seed. The player has the same.
const SEED: u64 = 7;

impl Start for Documents {
    type Game = Arena;

    const OPTION: &'static str = "--documents";

    fn read(path: &Path) -> Result<Self, Failure> {
        let failed = |why: String| wrong(format!("{}: {why}", path.display()));
        let loaded = kepler_content::load_folder(path).map_err(|e| failed(e.to_string()))?;
        let setup = Setup::new(loaded).map_err(|e| failed(e.to_string()))?;
        Ok(Self(Arc::new(setup)))
    }

    fn built_in() -> Option<Self> {
        let setup = Setup::from_texts(&DOCUMENTS).expect("the tests of arena load them");
        Some(Self(Arc::new(setup)))
    }

    fn play(script: &Path, documents: Option<&Path>) -> Result<Played<Input>, Failure> {
        let from = match documents {
            Some(folder) => Self::read(folder)?,
            None => Self::built_in().expect("arena has its own"),
        };
        let script: playtest::Script = read_json(script)?;
        let seed = script.seed().map_or(SEED, |seed| seed.0);
        let mut recorder = Recorder::new(from.start(seed)?, from.header(seed)?, play::EVERY);
        let lines = from.press(&mut recorder, script.steps())?;
        Played::end(recorder, lines)
    }

    fn header(&self, seed: u64) -> Result<Header, Failure> {
        Ok(self.0.header(seed))
    }

    fn start(&self, seed: u64) -> Result<Arena, Failure> {
        Ok(Arena::new(&self.0, seed))
    }

    fn can_follow(&self, before: &Self) -> Result<(), Failure> {
        self.0.can_follow(&before.0).map_err(wrong)
    }

    fn run(&self, recorder: &mut Recorder<Arena>, steps: &Path) -> Result<Vec<Line>, Failure> {
        let steps = playtest::Script::new(None, read_json(steps)?).map_err(wrong)?;
        // A replay has no keys, so nobody knows which were down. Without this, the hero would walk on
        // with a key that no step can let go.
        let stand = Input::Move([0.0; 2]);
        recorder.input(stand).map_err(wrong)?;
        self.press(recorder, steps.steps())
    }
}

impl Documents {
    /// Runs the steps of a playtest. At its start, no key is down.
    fn press(
        &self,
        recorder: &mut Recorder<Arena>,
        steps: &[playtest::Step],
    ) -> Result<Vec<Line>, Failure> {
        let (mut keys, mut clock) = (Keys::new(&self.0), ScriptClock::default());
        let first = recorder.tick();
        let mut lines = vec![];
        for (number, step) in (1..).zip(steps) {
            let fail = |why: String| wrong(format!("step {number}: {why}"));
            match step {
                playtest::Step::Set(set) => {
                    if set.player != 0 {
                        return Err(fail("arena has only player 0".into()));
                    }
                    for (key, value) in &set.set {
                        let key = key.as_str();
                        // A typo would look as if the game ignored the key.
                        if !keys.uses(key) {
                            return Err(fail(format!("`{key}` does nothing in arena")));
                        }
                        let InputValue::One(value) = value else {
                            let why = format!("`{key}` takes one number: 1 is down, and 0 is up");
                            return Err(fail(why));
                        };
                        for input in keys.set(key, *value != 0.0) {
                            recorder.input(input).map_err(|e| fail(e.to_string()))?;
                        }
                    }
                }
                playtest::Step::Advance(step) => {
                    let ticks = clock.advance(step.advance.get());
                    let ticks = ticks.expect("`Seconds` is never negative");
                    let ticks = first + ticks - recorder.tick();
                    recorder.advance(ticks).map_err(|e| fail(e.to_string()))?;
                }
                playtest::Step::Observe(step) => lines.push(Line::Label {
                    tick: recorder.tick(),
                    label: step.observe.as_str().to_owned(),
                }),
                playtest::Step::Expect(expect) => {
                    let tick = recorder.tick();
                    let found = self.unexpected(recorder.game(), expect).map_err(fail)?;
                    lines.extend(found.into_iter().map(|unexpected| Line::Unexpected {
                        tick,
                        step: number,
                        unexpected,
                    }));
                }
                _ => {
                    let why = "arena only takes `set`, `advance`, `observe` and `expect` here yet";
                    return Err(fail(why.into()));
                }
            }
        }
        Ok(lines)
    }

    /// What isn't as the step says, as the hub sees it. An error if the step names something that isn't
    /// there: a typo in `without` would look like a tag that nobody holds.
    fn unexpected(&self, arena: &Arena, expect: &playtest::Expect) -> Result<Vec<String>, String> {
        let name = expect.expect.as_str();
        let view = arena.view(name);
        let view = view.ok_or_else(|| format!("no instance is named `{name}`"))?;
        let mut found = vec![];
        for (attribute, wanted) in &expect.attributes {
            let (attribute, wanted) = (attribute.as_str(), wanted.get());
            let value = arena.value(name, attribute);
            let value = value.ok_or_else(|| format!("`{name}` has no attribute `{attribute}`"))?;
            // Each run gives the same bits, so a script can say the exact value.
            if value != wanted {
                let mut why = format!("{attribute} of {name} is {value}, expected {wanted}");
                if let Some(held) = play::held(&view, attribute, wanted) {
                    why += &format!(": {held}");
                }
                found.push(why);
            }
        }
        let tags = expect.tags.iter().map(|tag| (tag, true));
        for (tag, wanted) in tags.chain(expect.without.iter().map(|tag| (tag, false))) {
            let tag = tag.as_str();
            if !self.0.has_tag(tag) {
                return Err(format!("the game has no tag `{tag}`"));
            }
            // Who holds `State.Dead` holds `State`.
            let holds = view.all_tag_count(TagId::of(tag)) > 0;
            if holds != wanted {
                let say = |holds| if holds { "with" } else { "without" };
                let (is, wanted) = (say(holds), say(wanted));
                found.push(format!(
                    "{name} is {is} the tag {tag}, expected {wanted} it"
                ));
            }
        }
        Ok(found)
    }
}
