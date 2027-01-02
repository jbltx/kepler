//! The other side of a playtest: the program that has a game, and plays scripts for the hub.
//!
//! The hub knows no game. A program that has one implements [`Load`], [`World`] and [`Game`], and
//! calls [`serve_playtests`] in a process that the hub starts. That process keeps the worlds that it
//! loaded, so only the first playtest after an edit of the game's documents loads them again.

use std::{
    collections::BTreeMap,
    io::{self, BufRead, BufReader, Write},
    process, thread,
};

use kepler_protocol::{
    ContentHash, InputValue, Seed, StateHash,
    hub::Untrusted,
    playtest::{Expect, Failure, Report, Script, Step},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::data;

/// The first line of a player. Whatever its program prints before that isn't for the hub.
pub(crate) const HELLO: &str = "kepler player 1";
/// The most worlds that one process keeps, and the most bytes in all of their documents.
const MAX_WORLDS: usize = 8;
const MAX_KEPT: usize = 32 << 20;
/// The most failures, or problems of the documents, in one answer.
const MAX_FAILURES: usize = 20;
/// The most bytes of each. They hold names from the project, and those have no limit.
const MAX_WHY: usize = 1 << 10;

fn short(mut why: String) -> String {
    if why.len() > MAX_WHY {
        why.truncate(why.floor_char_boundary(MAX_WHY));
        why += " ...";
    }
    why
}

/// Makes worlds from the documents of a project.
pub trait Load {
    type World: World;

    /// `documents` has the text of each document by its path.
    ///
    /// # Errors
    /// Says all that is wrong, each with its place. That may quote the documents.
    fn load(
        &self,
        scene: &str,
        documents: &BTreeMap<String, String>,
    ) -> Result<Self::World, Vec<String>>;
}

/// A scene that is loaded and checked. No game changes it, so many can start from it.
pub trait World {
    type Game: Game;

    /// A game at tick 0. This should be fast: each playtest does it.
    fn start(&self, seed: Seed) -> Self::Game;
}

/// A running game. The same calls must always give the same results.
pub trait Game: Instances {
    /// Sets an input until the next call for it.
    ///
    /// # Errors
    /// If there is no such player or input, or it can't have this value.
    fn set(&mut self, player: u32, input: &str, value: &InputValue) -> Result<(), String>;

    /// # Errors
    /// If the game can't go on.
    fn tick(&mut self) -> Result<(), String>;

    /// # Errors
    /// If the state has no hash.
    fn hash(&self) -> Result<StateHash, String>;

    /// The state as people and agents read it. A report shows what changed from one to the next, so
    /// use objects with names rather than lists.
    fn observe(&self) -> Value;
}

/// What an `expect` step reads of a game. Apart from [`Game`], so that a program that plays a
/// playtest its own way, such as one that records it, checks it with [`unmet`] as the hub does.
pub trait Instances {
    fn has(&self, instance: &str) -> bool;

    /// `None` if the instance has no such attribute.
    fn attribute(&self, instance: &str, name: &str) -> Option<f64>;

    /// Whether the instance holds a tag. `None` if the game has no such tag.
    fn tag(&self, instance: &str, tag: &str) -> Option<bool>;
}

/// What the hub sends, one per line.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Order {
    pub scene: String,
    /// Of `documents`.
    pub content: ContentHash,
    pub documents: BTreeMap<String, String>,
    pub seed: Seed,
    pub script: Script,
}

/// A result with what only the hub needs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Seen {
    pub report: Report,
    /// The same as the failures of the report, for a script that is a document.
    pub misses: Vec<Miss>,
}

/// Something that a script expects and that isn't so.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Miss {
    /// Where the script says it, as a JSON pointer.
    pub at: String,
    /// Has no name from the project, so the hub can show it as its own words.
    pub message: String,
}

/// What it gets for an order.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum Played {
    Report(Seen),
    /// The documents make no game.
    Unplayable(Vec<String>),
    /// The script asks for something that isn't there, or the game can't go on.
    Refused(String),
}

/// Plays what the hub sends on the standard input, until that closes. Then the process ends, also in
/// the middle of a game, so none outlives its hub.
///
/// # Errors
/// If the machine has no thread for it, or nobody reads the answers.
pub fn serve_playtests(load: &impl Load) -> io::Result<()> {
    let (orders, received) = std::sync::mpsc::channel();
    thread::Builder::new().spawn(move || {
        for line in BufReader::new(io::stdin()).lines().map_while(Result::ok) {
            if orders.send(line).is_err() {
                break;
            }
        }
        process::exit(0);
    })?;
    serve(load, received.iter(), io::stdout())
}

fn serve(
    load: &impl Load,
    orders: impl Iterator<Item = String>,
    mut answers: impl Write,
) -> io::Result<()> {
    writeln!(answers, "\n{HELLO}")?;
    answers.flush()?;
    let mut worlds = Worlds::new(load);
    for line in orders {
        let answer = worlds.play(&serde_json::from_str(&line)?);
        // One line, so that the hub gets all of it or knows that something is missing.
        writeln!(answers, "{}", serde_json::to_string(&answer)?)?;
        answers.flush()?;
    }
    Ok(())
}

struct Kept<W> {
    scene: String,
    content: ContentHash,
    size: usize,
    world: W,
}

struct Worlds<'a, L: Load> {
    load: &'a L,
    /// The one that somebody used last is at the end.
    kept: Vec<Kept<L::World>>,
}

impl<'a, L: Load> Worlds<'a, L> {
    fn new(load: &'a L) -> Self {
        Self { load, kept: vec![] }
    }

    fn play(&mut self, order: &Order) -> Played {
        let is_it = |kept: &Kept<_>| kept.content == order.content && kept.scene == order.scene;
        let kept = match self.kept.iter().position(is_it) {
            Some(i) => self.kept.remove(i),
            None => match self.load.load(&order.scene, &order.documents) {
                Ok(world) => Kept {
                    scene: order.scene.clone(),
                    content: order.content,
                    size: order.documents.values().map(String::len).sum(),
                    world,
                },
                Err(problems) => {
                    let problems = problems.into_iter().take(MAX_FAILURES);
                    return Played::Unplayable(problems.map(short).collect());
                }
            },
        };
        let played = play(kept.world.start(order.seed), order);
        self.kept.push(kept);
        while self.kept.len() > MAX_WORLDS
            || self.kept.len() > 1 && self.kept.iter().map(|k| k.size).sum::<usize>() > MAX_KEPT
        {
            self.kept.remove(0);
        }
        played.map_or_else(Played::Refused, Played::Report)
    }
}

/// How far the `advance` steps of a script have come. Each step adds its exact length, and the run
/// has the ticks nearest to the sum: two steps of 0.01 s are one tick, not two. Everything that plays
/// a script counts with this, so that it ends with the same state everywhere.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clock(u64);

impl Clock {
    /// In a second. A tick and a hundredth of a second are both a whole number of them.
    const SECOND: f64 = 6e9;
    const TICK: u64 = 100_000_000;

    /// The ticks since the start after this step. Half a tick counts as one. `None` once the clock
    /// is at its end.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "`Seconds` is never negative, and too many end the clock below"
    )]
    pub fn advance(&mut self, length: kepler_protocol::Seconds) -> Option<u64> {
        let length = (length.get() * Self::SECOND).round() as u64;
        self.0 = self.0.saturating_add(length);
        let end = self.0.checked_add(2 * Self::TICK)?;
        Some((end - 2 * Self::TICK + Self::TICK / 2) / Self::TICK)
    }
}

fn play(mut game: impl Game, order: &Order) -> Result<Seen, String> {
    let mut report = Report {
        seed: order.seed,
        ticks: 0,
        hash: StateHash(0),
        observations: BTreeMap::new(),
        failures: vec![],
        replay: None,
    };
    let mut misses = Vec::new();
    let mut clock = Clock::default();
    let mut room = data::MAX_BYTES;
    for (i, step) in (0..).zip(order.script.steps()) {
        let at = |why: String| format!("steps[{i}]: {why}");
        match step {
            Step::Set(set) => {
                for (input, value) in &set.set {
                    game.set(set.player, input.as_str(), value).map_err(at)?;
                }
            }
            Step::Advance(advance) => {
                let end = clock.advance(advance.advance);
                let end = end.ok_or_else(|| at("the run would outlast the clock".into()))?;
                while report.ticks < end {
                    let tick = report.ticks;
                    game.tick()
                        .map_err(|why| at(format!("the game stopped after tick {tick}: {why}")))?;
                    report.ticks += 1;
                }
            }
            Step::Observe(observe) => {
                let seen = json!({ "tick": report.ticks, "state": game.observe() });
                if !data::fits(&seen, &mut room) {
                    let most = data::MAX_BYTES >> 20;
                    return Err(at(format!("a report has at most {most} MiB. Observe less")));
                }
                let label = observe.observe.as_str().to_owned();
                report.observations.insert(label, seen);
            }
            Step::Expect(expect) => {
                for (why, miss) in check(&game, expect).map_err(at)? {
                    if report.failures.len() < MAX_FAILURES {
                        misses.push(Miss {
                            at: format!("/steps/{i}/{}", miss.at),
                            message: format!("at tick {}, {}", report.ticks, miss.message),
                        });
                        report.failures.push(Failure {
                            step: i,
                            tick: report.ticks,
                            message: Untrusted {
                                untrusted_text: short(why),
                            },
                        });
                    }
                }
            }
            Step::Save(_) | Step::Load(_) | Step::Destroy(_) | Step::Unload(_) => {
                return Err(at(NOT_YET.into()));
            }
        }
    }
    report.hash = game.hash()?;
    Ok(Seen { report, misses })
}

const NOT_YET: &str = "a playtest can only `set`, `advance`, `observe` and `expect` yet";

/// What isn't as expected, in the words of a playtest's report, such as `Health of crate is 50,
/// expected 100`.
///
/// # Errors
/// If the step names an instance, an attribute or a tag that the game doesn't have: a misspelt tag
/// in `without` would pass otherwise.
pub fn unmet(game: &impl Instances, expect: &Expect) -> Result<Vec<String>, String> {
    let wrong = check(game, expect)?;
    Ok(wrong.into_iter().map(|(why, _)| why).collect())
}

/// What isn't as expected. An error if the script asks for something that isn't there: a misspelt tag
/// in `without` would pass otherwise.
fn check(game: &impl Instances, expect: &Expect) -> Result<Vec<(String, Miss)>, String> {
    let name = expect.expect.as_str();
    if !game.has(name) {
        return Err(format!("no instance is named `{name}`"));
    }
    let mut wrong = Vec::new();
    for (attribute, wanted) in &expect.attributes {
        let (attribute, wanted) = (attribute.as_str(), wanted.get());
        let value = game
            .attribute(name, attribute)
            .ok_or_else(|| format!("`{name}` has no attribute `{attribute}`"))?;
        // The engine is deterministic, so the exact value is a fair thing to expect.
        if value != wanted {
            let key = attribute.replace('~', "~0").replace('/', "~1");
            let miss = Miss {
                at: format!("attributes/{key}"),
                message: format!("this is {value}, and the playtest expects {wanted}"),
            };
            let why = format!("{attribute} of {name} is {value}, expected {wanted}");
            wrong.push((why, miss));
        }
    }
    let lists = [
        ("tags", &expect.tags, true),
        ("without", &expect.without, false),
    ];
    for (list, tags, wanted) in lists {
        for (i, tag) in tags.iter().enumerate() {
            let tag = tag.as_str();
            let holds = game
                .tag(name, tag)
                .ok_or_else(|| format!("the game has no tag `{tag}`"))?;
            if holds != wanted {
                let not = if holds { "has" } else { "doesn't have" };
                let miss = Miss {
                    at: format!("{list}/{i}"),
                    message: format!("the instance {not} this tag"),
                };
                wrong.push((format!("{name} {not} the tag {tag}"), miss));
            }
        }
    }
    Ok(wrong)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// The steps add up before they round, half a tick counts as one, and the end is an error.
    #[test]
    fn the_steps_of_a_script_add_up_to_ticks() {
        let length = |s: f64| kepler_protocol::Seconds::new(s).unwrap();
        let mut clock = Clock::default();
        let ends = [0.01, 0.01, 0.005, 0.0, 1.0].map(|s| clock.advance(length(s)));
        assert_eq!(ends, [1, 1, 2, 2, 62].map(Some));
        let mut clock = Clock::default();
        assert_eq!(clock.advance(length(1e9)), Some(60_000_000_000));
        assert_eq!(clock.advance(length(1e14)), None);
        assert_eq!(clock.advance(length(0.0)), None);
    }

    /// Counts up to a number that its document has, once per tick.
    struct Counter {
        most: f64,
        value: f64,
        held: bool,
    }

    struct Most(f64);

    /// Counts how often it loads.
    #[derive(Default)]
    struct Loader(Cell<u32>);

    impl Load for Loader {
        type World = Most;

        fn load(&self, _: &str, documents: &BTreeMap<String, String>) -> Result<Most, Vec<String>> {
            self.0.set(self.0.get() + 1);
            let most = documents["most.json"].parse().map(Most);
            most.map_err(|e| vec![format!("most.json: {e}")])
        }
    }

    impl World for Most {
        type Game = Counter;

        fn start(&self, _: Seed) -> Counter {
            Counter {
                most: self.0,
                value: 0.0,
                held: false,
            }
        }
    }

    impl Game for Counter {
        fn set(&mut self, player: u32, input: &str, value: &InputValue) -> Result<(), String> {
            if (player, input) != (0, "Key.Up") {
                return Err(format!("no input is named `{input}`"));
            }
            self.held = value.axes() != [0.0];
            Ok(())
        }

        fn tick(&mut self) -> Result<(), String> {
            if self.held && self.value == self.most {
                return Err("it is full".into());
            }
            self.value += f64::from(u8::from(self.held));
            Ok(())
        }

        fn hash(&self) -> Result<StateHash, String> {
            Ok(StateHash(self.value.to_bits()))
        }

        fn observe(&self) -> Value {
            json!({ "one": self.value })
        }
    }

    impl Instances for Counter {
        fn has(&self, instance: &str) -> bool {
            instance == "one"
        }

        fn attribute(&self, _: &str, name: &str) -> Option<f64> {
            (name == "Count").then_some(self.value)
        }

        fn tag(&self, _: &str, tag: &str) -> Option<bool> {
            (tag == "Held").then_some(self.held)
        }
    }

    fn order(most: &str, steps: &Value) -> Order {
        let mut content = [0; 32];
        content[..most.len()].copy_from_slice(most.as_bytes());
        Order {
            scene: "s".into(),
            content: ContentHash(content),
            documents: [("most.json".into(), most.into())].into(),
            seed: Seed(3),
            script: serde_json::from_value(json!({ "steps": steps })).unwrap(),
        }
    }

    fn answers(load: &Loader, orders: &[Order]) -> Vec<Played> {
        let mut out = Vec::new();
        let orders = orders.iter().map(|o| serde_json::to_string(o).unwrap());
        serve(load, orders, &mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        let answers = out.strip_prefix(&format!("\n{HELLO}\n")).unwrap();
        let answers = answers.lines();
        answers.map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    fn answer(steps: &Value) -> Played {
        answers(&Loader::default(), &[order("100", steps)]).remove(0)
    }

    fn report(steps: &Value) -> Report {
        match answer(steps) {
            Played::Report(seen) => seen.report,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn plays_the_steps_in_order() {
        let report = report(&json!([
            { "expect": "one", "attributes": { "Count": 0 }, "without": ["Held"] },
            { "set": { "Key.Up": 1 } },
            { "expect": "one", "tags": ["Held"] },
            { "advance": 0.1 },
            { "observe": "z" },
            { "set": { "Key.Up": 0 } },
            { "advance": 0.05 },
            { "observe": "a" },
        ]));
        assert_eq!((report.ticks, report.seed), (9, Seed(3)));
        assert_eq!(report.hash, StateHash(6f64.to_bits()));
        assert_eq!(report.failures, []);
        let seen = |tick| json!({ "tick": tick, "state": { "one": 6.0 } });
        assert_eq!(report.observations["z"], seen(6));
        assert_eq!(report.observations["a"], seen(9));
    }

    #[test]
    fn a_failure_says_the_step_the_tick_and_the_value_and_the_script_goes_on() {
        let report = report(&json!([
            { "set": { "Key.Up": 1 } },
            { "advance": 0.05 },
            { "expect": "one", "attributes": { "Count": 4 }, "without": ["Held"] },
            { "advance": 0.05 },
            { "set": { "Key.Up": 0 } },
            { "expect": "one", "tags": ["Held"] },
        ]));
        let failures: Vec<_> = report
            .failures
            .iter()
            .map(|f| (f.step, f.tick, &*f.message.untrusted_text))
            .collect();
        assert_eq!(
            failures,
            [
                (2, 3, "Count of one is 3, expected 4"),
                (2, 3, "one has the tag Held"),
                (5, 6, "one doesn't have the tag Held"),
            ]
        );
        assert_eq!(report.ticks, 6);
    }

    /// So that the hub can lead an agent to the value in the script.
    #[test]
    fn a_miss_has_its_place_in_the_script() {
        let steps = json!([
            { "advance": 0.05 },
            { "expect": "one", "attributes": { "Count": 4 }, "tags": ["Held"] },
        ]);
        let Played::Report(seen) = answer(&steps) else {
            panic!("no report")
        };
        let misses: Vec<_> = seen.misses.iter().map(|m| (&*m.at, &*m.message)).collect();
        assert_eq!(
            misses,
            [
                (
                    "/steps/1/attributes/Count",
                    "at tick 3, this is 0, and the playtest expects 4"
                ),
                (
                    "/steps/1/tags/0",
                    "at tick 3, the instance doesn't have this tag"
                ),
            ]
        );
    }

    #[test]
    fn a_name_that_nothing_has_is_no_result() {
        for (step, why) in [
            (
                json!({ "set": { "Key.Pu": 1 } }),
                "no input is named `Key.Pu`",
            ),
            (json!({ "expect": "two" }), "no instance is named `two`"),
            (
                json!({ "expect": "one", "attributes": { "Conut": 1 } }),
                "`one` has no attribute `Conut`",
            ),
            (
                json!({ "expect": "one", "without": ["Hled"] }),
                "the game has no tag `Hled`",
            ),
            (json!({ "save": "x" }), NOT_YET),
        ] {
            let steps = json!([{ "advance": 1 }, step]);
            assert_eq!(answer(&steps), Played::Refused(format!("steps[1]: {why}")));
        }
        let full = json!([{ "set": { "Key.Up": 1 } }, { "advance": 2 }]);
        let why = "steps[1]: the game stopped after tick 100: it is full";
        assert_eq!(answer(&full), Played::Refused(why.into()));
    }

    #[test]
    fn a_world_loads_once_until_others_push_it_out() {
        let load = Loader::default();
        let play = |most: &str| order(most, &json!([{ "advance": 1 }]));
        answers(&load, &[play("1"), play("2"), play("1"), play("2")]);
        assert_eq!(load.0.get(), 2);

        // The one that was used last stays.
        let many = (2..=MAX_WORLDS).map(|i| i.to_string());
        let mut orders: Vec<_> = many.map(|most| play(&most)).collect();
        orders.insert(0, play("1"));
        orders.extend([play("1"), play("99"), play("1"), play("2")]);
        load.0.set(0);
        answers(&load, &orders);
        assert_eq!(u32::try_from(MAX_WORLDS).unwrap() + 2, load.0.get());
    }

    #[test]
    fn large_worlds_do_not_stay() {
        let load = Loader::default();
        let large = |most: &str| {
            let mut order = order(most, &json!([]));
            let size = MAX_KEPT / 2 + 1;
            order.documents.insert("x.json".into(), " ".repeat(size));
            order
        };
        answers(&load, &[large("1"), large("1"), large("2"), large("1")]);
        assert_eq!(load.0.get(), 3);
    }

    #[test]
    fn documents_that_make_no_game_say_why() {
        let played = answers(&Loader::default(), &[order("x", &json!([]))]);
        assert!(matches!(&played[0], Played::Unplayable(why) if why[0].starts_with("most.json: ")));
    }

    #[test]
    fn a_name_can_not_fill_a_report() {
        assert_eq!(short("a".repeat(MAX_WHY)).len(), MAX_WHY);
        let cut = short(format!("a{}", "é".repeat(MAX_WHY)));
        assert_eq!(cut.len(), MAX_WHY - 1 + " ...".len());
        let step = json!({ "expect": "one", "attributes": { "Count": 1 } });
        let failures = report(&json!(vec![step; MAX_FAILURES + 1])).failures;
        assert_eq!(failures.len(), MAX_FAILURES);
    }
}
