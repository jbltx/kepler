use crate::Model;
use serde::Deserialize;

/// The ticks of the simulation in a second.
pub const TICKS_PER_SECOND: f32 = 60.0;

/// One state of a project's [`States`], by its place in them. What a character does, as far as
/// its clip goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Doing(u16);

impl Doing {
    fn index(self) -> usize {
        usize::from(self.0)
    }
}

/// What picks a state.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "toml::Value")]
pub enum When {
    /// A sign that whoever plays the clips gives by its name, such as `moving`.
    Sign(String),
    /// The character has one of these tags, or one below it.
    Tags(Vec<String>),
    /// This ability of the character runs.
    Runs(String),
    /// The character lost some of this attribute in the last so many ticks.
    Loses { attribute: String, ticks: u64 },
}

/// A [`When`] that isn't a sign, as a `states.toml` writes it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Test {
    tags: Option<Vec<String>>,
    runs: Option<String>,
    loses: Option<String>,
    seconds: Option<f32>,
}

impl TryFrom<toml::Value> for When {
    type Error = String;

    fn try_from(value: toml::Value) -> Result<Self, String> {
        if let toml::Value::String(sign) = value {
            return Ok(Self::Sign(sign));
        }
        let test: Test = value.try_into().map_err(|e| format!("when: {e}"))?;
        let ticks = match test.seconds {
            Some(s) if !(s > 0.0 && s <= MOST_SECONDS) => {
                return Err(format!(
                    "when: seconds is {s}, but must be more than 0 and at most {MOST_SECONDS}"
                ));
            }
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            // In the range above.
            Some(s) => Some(((s * TICKS_PER_SECOND).round() as u64).max(1)),
            None => None,
        };
        let when = match (test.tags, test.runs, test.loses) {
            (Some(tags), None, None) if tags.is_empty() => {
                return Err("when: tags names no tag".into());
            }
            (Some(tags), None, None) => Self::Tags(tags),
            (None, Some(ability), None) => Self::Runs(ability),
            (None, None, Some(attribute)) => {
                let ticks = ticks.ok_or("when: loses needs seconds: how long it shows")?;
                return Ok(Self::Loses { attribute, ticks });
            }
            _ => return Err("when: needs a sign, or exactly one of tags, runs and loses".into()),
        };
        if ticks.is_some() {
            return Err("when: seconds goes only with loses".into());
        }
        Ok(when)
    }
}

/// The longest that a [`When`] can show a state for.
const MOST_SECONDS: f32 = 3600.0;

/// A state as a `states.toml` writes it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    name: String,
    /// What picks it. See [`States::first`].
    #[serde(default)]
    when: Option<When>,
    /// The names of its clip. The first one that a model has wins.
    #[serde(default)]
    clips: Vec<String>,
    #[serde(default)]
    loops: bool,
    /// The state whose clip it plays when the model has none of its own.
    #[serde(default)]
    otherwise: Option<String>,
    /// It plays instead of the rest state right after this one, until its clip ends.
    #[serde(default)]
    after: Option<String>,
    /// A word for whoever plays the clips, which plays this state in its own way. See
    /// [`States::role`].
    #[serde(default)]
    role: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    rest: String,
    #[serde(default)]
    state: Vec<State>,
}

/// The states of a character's picture: the project's `states.toml`. The engine ships no entries.
///
/// ```toml
/// rest = "idle"             # What it does without a sign. Its clip also stands in for a missing one.
///
/// # The first state whose sign holds wins, so the one that matters most comes first.
/// [[state]]
/// name = "fall"
/// when = "fallen"           # A sign the game gives. Leave it out for a state the game picks itself.
///                           # Or a test of the character: { tags = ["State.Down"] } while it has
///                           # one of them, { runs = "Push" } while it does this ability, or
///                           # { loses = "Energy", seconds = 0.5 } after a loss.
/// clips = ["fall", "down"]  # The names of its clip. The first one that a model has wins.
///
/// [[state]]
/// name = "walk"
/// when = "moving"
/// clips = ["walk"]
/// loops = true              # Its clip starts again at its end. The others hold their last pose.
/// role = "walk"             # A word for whoever plays the clips. See `States::role`.
///
/// [[state]]
/// name = "run"
/// clips = ["run"]
/// loops = true
/// otherwise = "walk"        # Plays the clip of walk when the model has none of its own.
///
/// [[state]]
/// name = "stand-up"
/// clips = ["stand-up"]
/// after = "fall"            # Instead of the rest state right after fall, until its clip ends.
///
/// [[state]]
/// name = "idle"
/// clips = ["idle"]
/// loops = true
/// ```
///
/// A clip name matches without regard to case, and also after the last `|`, as Blender writes
/// `Armature|Walk`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct States {
    states: Vec<State>,
    rest: Doing,
    /// Of each state, in their order.
    otherwise: Vec<Option<Doing>>,
    after: Vec<Option<Doing>>,
}

impl States {
    /// Reads a `states.toml`.
    ///
    /// # Errors
    /// If it doesn't parse, two states share a name, `rest`, `otherwise` or `after` names no
    /// state, a state is `otherwise` or `after` itself, a state with an `after` loops, the
    /// `after`s go round, two states share a sign or a role, or there are more states than a [`Doing`] can
    /// count.
    pub fn new(text: &str) -> Result<Self, String> {
        let file: File = toml::from_str(text).map_err(|e| format!("states.toml: {e}"))?;
        let states = file.state;
        if states.len() > usize::from(u16::MAX) {
            return Err("states.toml: too many states".into());
        }
        let find = |name: &str| {
            let at = states.iter().position(|s| s.name == name)?;
            u16::try_from(at).ok().map(Doing)
        };
        for (at, state) in states.iter().enumerate() {
            let fail = |why: &str| Err(format!("states.toml: {}: {why}", state.name));
            if states[..at].iter().any(|s| s.name == state.name) {
                return fail("another state has this name");
            }
            let sign = matches!(state.when, Some(When::Sign(_)));
            if state.when.is_some() && states[..at].iter().any(|s| s.when == state.when) {
                let what = if sign { "sign" } else { "when" };
                return fail(&format!("another state has its {what}, and comes first"));
            }
            if state.role.is_some() && states[..at].iter().any(|s| s.role == state.role) {
                return fail("another state has its role");
            }
            for (key, name) in [("otherwise", &state.otherwise), ("after", &state.after)] {
                if let Some(name) = name {
                    if *name == state.name {
                        return fail(&format!("it is its own {key}"));
                    }
                    if find(name).is_none() {
                        return fail(&format!("{key}: no state {name}"));
                    }
                }
            }
            // It ends when its clip ends, and a loop never does.
            if state.after.is_some() && state.loops {
                return fail("a state with an after can't loop");
            }
            // A chain of `after`s that comes back would play on for ever while the character
            // rests.
            let mut on = state.after.as_deref();
            for _ in 0..states.len() {
                let Some(name) = on else { break };
                if name == state.name {
                    return fail("its afters go round");
                }
                on = states
                    .iter()
                    .find(|s| s.name == name)
                    .and_then(|s| s.after.as_deref());
            }
        }
        let rest = find(&file.rest).ok_or(format!("states.toml: rest: no state {}", file.rest))?;
        let names = |of: fn(&State) -> &Option<String>| {
            states
                .iter()
                .map(|s| of(s).as_deref().and_then(find))
                .collect()
        };
        Ok(Self {
            otherwise: names(|s| &s.otherwise),
            after: names(|s| &s.after),
            states,
            rest,
        })
    }

    /// The state with this name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<Doing> {
        let at = self.states.iter().position(|s| s.name == name)?;
        u16::try_from(at).ok().map(Doing)
    }

    #[must_use]
    pub fn name(&self, doing: Doing) -> &str {
        &self.states[doing.index()].name
    }

    /// The state with this role. A role is a word that whoever plays the clips knows, such as a
    /// player that plays a walk as fast as the character goes. The engine gives it no meaning.
    #[must_use]
    pub fn role(&self, role: &str) -> Option<Doing> {
        let at = (self.states.iter()).position(|s| s.role.as_deref() == Some(role))?;
        u16::try_from(at).ok().map(Doing)
    }

    /// The state that this sign picks, if a state has it.
    #[must_use]
    pub fn when(&self, sign: &str) -> Option<Doing> {
        let at = (self.states.iter())
            .position(|s| matches!(&s.when, Some(When::Sign(own)) if own == sign))?;
        u16::try_from(at).ok().map(Doing)
    }

    /// What picks this state, if anything does.
    #[must_use]
    pub fn condition(&self, doing: Doing) -> Option<&When> {
        self.states[doing.index()].when.as_ref()
    }

    /// What a character does without a sign.
    #[must_use]
    pub fn rest(&self) -> Doing {
        self.rest
    }

    /// The first state whose sign is one of `signs`, else the rest state.
    #[must_use]
    pub fn of(&self, signs: &[&str]) -> Doing {
        self.first(|_, when| matches!(when, When::Sign(sign) if signs.contains(&sign.as_str())))
    }

    /// The first state whose [`When`] holds, as `holds` says, else the rest state.
    pub fn first(&self, holds: impl Fn(Doing, &When) -> bool) -> Doing {
        self.iter()
            .find(|&doing| self.condition(doing).is_some_and(|when| holds(doing, when)))
            .unwrap_or(self.rest)
    }

    /// Whether its clip starts again at its end. The others hold their last pose.
    #[must_use]
    pub fn loops(&self, doing: Doing) -> bool {
        self.states[doing.index()].loops
    }

    /// The states in their order.
    pub fn iter(&self) -> impl Iterator<Item = Doing> {
        (0..self.states.len()).filter_map(|at| u16::try_from(at).ok().map(Doing))
    }
}

/// The clip of a model for each state of [`States`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clips {
    states: States,
    chosen: Vec<Option<usize>>,
}

impl Clips {
    /// Picks the clip of each state of `states` in `model` by its names.
    #[must_use]
    pub fn new(model: &Model, states: &States) -> Self {
        let chosen = (states.states.iter())
            .map(|state| {
                state.clips.iter().find_map(|name| {
                    model
                        .clips
                        .iter()
                        .position(|clip| matches(&clip.name, name))
                })
            })
            .collect();
        Self {
            states: states.clone(),
            chosen,
        }
    }

    /// As [`Clips::new`], and marks each clip of `model` that a looping state plays as one that
    /// loops. See [`Model::loops`].
    pub fn fit(model: &mut Model, states: &States) -> Self {
        let clips = Self::new(model, states);
        for (at, clip) in model.clips.iter_mut().enumerate() {
            clip.loops = states
                .iter()
                .any(|doing| states.loops(doing) && clips.get(doing) == Some(at));
        }
        clips
    }

    #[must_use]
    pub fn states(&self) -> &States {
        &self.states
    }

    /// The clip for `doing`. A model without one plays the clip of its `otherwise` state, then
    /// that of the rest state, and without that its rest pose.
    #[must_use]
    pub fn get(&self, doing: Doing) -> Option<usize> {
        let otherwise = self.states.otherwise[doing.index()];
        (self.chosen[doing.index()])
            .or_else(|| otherwise.and_then(|o| self.chosen[o.index()]))
            .or(self.chosen[self.states.rest.index()])
    }

    /// Whether the model has a clip of its own for `doing`, without falling back to another.
    #[must_use]
    pub fn has(&self, doing: Doing) -> bool {
        self.chosen[doing.index()].is_some()
    }
}

impl crate::Clip {
    /// Whether a state that plays a clip of this name finds this one. See [`States`].
    #[must_use]
    pub fn is_named(&self, name: &str) -> bool {
        matches(&self.name, name)
    }
}

fn matches(clip: &str, name: &str) -> bool {
    let last = clip.rsplit('|').next().unwrap_or(clip);
    [clip, last]
        .iter()
        .any(|c| c.trim().eq_ignore_ascii_case(name))
}

/// The clip of one character, the tick it began, and how far into it the character is. Only the
/// picture keeps it: it follows from the [`Doing`] of each tick, and nothing goes back into the game.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Animator {
    doing: Doing,
    since: u64,
    /// The last tick of [`Animator::update`], the seconds of the clip then, and the seconds of the
    /// clip in each second of the game since.
    at: u64,
    seconds: f32,
    rate: f32,
}

impl Animator {
    #[must_use]
    pub fn new(doing: Doing, tick: u64) -> Self {
        Self {
            doing,
            since: tick,
            at: tick,
            seconds: 0.0,
            rate: 1.0,
        }
    }

    /// A clip starts again only when the [`Doing`] changes.
    pub fn update(&mut self, doing: Doing, tick: u64) {
        self.update_at_rate(doing, tick, 1.0);
    }

    /// As [`Animator::update`], and from `tick` on the clip plays `rate` seconds in each second of
    /// the game, as a walk does at the speed of the character. The clip goes on from where it is,
    /// so a new rate doesn't make it jump.
    pub fn update_at_rate(&mut self, doing: Doing, tick: u64, rate: f32) {
        if doing == self.doing {
            #[allow(clippy::cast_precision_loss)] // Ticks between two updates, a few.
            let ticks = tick.saturating_sub(self.at) as f32;
            self.seconds += ticks / TICKS_PER_SECOND * self.rate;
            self.at = self.at.max(tick);
        } else {
            *self = Self::new(doing, tick);
        }
        self.rate = if rate.is_finite() && rate > 0.0 {
            rate
        } else {
            1.0
        };
    }

    #[must_use]
    pub fn doing(&self) -> Doing {
        self.doing
    }

    /// `doing`, or a state with an `after` when the character just left that state and would
    /// only rest: until the clip of the state with the `after` ends at `tick`. Then the state
    /// after that one plays, if there is one. Anything else, such as a walk, ends it at once. A
    /// model without a clip of its own for it rests at once.
    #[must_use]
    pub fn after(&self, doing: Doing, model: &Model, clips: &Clips, tick: u64) -> Doing {
        let states = clips.states();
        if doing != states.rest {
            return doing;
        }
        let follows = |state: Doing| clips.has(state) && states.after[state.index()].is_some();
        if follows(self.doing) {
            let (clip, seconds) = self.time(model, clips, tick, 0.0);
            let length = clip.map_or(0.0, |c| model.clips[c].seconds);
            if seconds < length {
                return self.doing;
            }
        }
        states
            .iter()
            .find(|&s| follows(s) && states.after[s.index()] == Some(self.doing))
            .unwrap_or(doing)
    }

    /// The clip, and the time in it at `tick` and `part` of the next one. A loop starts again at
    /// its end, the others hold it.
    #[must_use]
    pub fn time(&self, model: &Model, clips: &Clips, tick: u64, part: f32) -> (Option<usize>, f32) {
        let clip = clips.get(self.doing);
        // Before the clip began it is at its start.
        let tick = tick.max(self.since);
        #[allow(clippy::cast_precision_loss)] // Far fewer ticks than 2^24 from the last update.
        let ticks = if tick >= self.at {
            (tick - self.at) as f32
        } else {
            -((self.at - tick) as f32)
        } + part;
        let seconds = self.seconds + ticks / TICKS_PER_SECOND * self.rate;
        let length = clip.map_or(0.0, |c| model.clips[c].seconds);
        let seconds = if clips.states.loops(self.doing) && length > 0.0 {
            // `%` on floats is exact.
            let s = seconds % length;
            if s < 0.0 { s + length } else { s }
        } else {
            kepler_math::f32::clamp(seconds, 0.0, length)
        };
        (clip, seconds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATES: &str = r#"
        rest = "idle"
        [[state]]
        name = "fall"
        when = "fallen"
        clips = ["fall"]
        [[state]]
        name = "wave"
        when = "waving"
        [[state]]
        name = "walk"
        when = "moving"
        loops = true
        [[state]]
        name = "run"
        loops = true
        otherwise = "walk"
        [[state]]
        name = "stand-up"
        after = "fall"
        [[state]]
        name = "idle"
        loops = true
    "#;

    #[test]
    fn the_first_state_whose_sign_holds_wins() {
        let states = States::new(STATES).unwrap();
        let named = |name| states.get(name).unwrap();
        let all = ["moving", "waving", "fallen"];
        assert_eq!(states.of(&all), named("fall"));
        assert_eq!(states.of(&all[..2]), named("wave"));
        assert_eq!(states.of(&all[..1]), named("walk"));
        assert_eq!(states.of(&[]), named("idle"));
        assert_eq!(states.of(&["unknown"]), states.rest());
        assert_eq!(states.name(named("run")), "run");
        assert_eq!(states.when("waving"), Some(named("wave")));
        assert_eq!(states.when("unknown"), None);
        let loops: Vec<_> = states.iter().map(|d| states.loops(d)).collect();
        assert_eq!(loops, [false, false, true, true, false, true]);
    }

    #[test]
    fn a_broken_table_is_refused_with_a_reason() {
        let refused = |text: &str| States::new(text).unwrap_err();
        let one = "rest = \"a\"\n[[state]]\nname = \"a\"\n";
        assert!(States::new(one).is_ok());
        assert_eq!(
            refused("rest = \"b\"\n[[state]]\nname = \"a\"\n"),
            "states.toml: rest: no state b"
        );
        assert_eq!(
            refused(&format!("{one}[[state]]\nname = \"a\"\n")),
            "states.toml: a: another state has this name"
        );
        assert_eq!(
            refused(&format!(
                "{one}when = \"s\"\n[[state]]\nname = \"b\"\nwhen = \"s\"\n"
            )),
            "states.toml: b: another state has its sign, and comes first"
        );
        assert_eq!(
            refused(&format!("{one}otherwise = \"c\"\n")),
            "states.toml: a: otherwise: no state c"
        );
        assert_eq!(
            refused(&format!("{one}after = \"a\"\n")),
            "states.toml: a: it is its own after"
        );
        let b = "[[state]]\nname = \"b\"\n";
        assert_eq!(
            refused(&format!("{one}{b}after = \"a\"\nloops = true\n")),
            "states.toml: b: a state with an after can't loop"
        );
        assert_eq!(
            refused(&format!("{one}after = \"b\"\n{b}after = \"a\"\n")),
            "states.toml: a: its afters go round"
        );
        let c = "[[state]]\nname = \"c\"\nafter = \"b\"\n";
        assert!(States::new(&format!("{one}{b}after = \"a\"\n{c}")).is_ok());
        assert_eq!(
            refused(&format!("{one}role = \"r\"\n{b}role = \"r\"\n")),
            "states.toml: b: another state has its role"
        );
        assert!(refused("[[state]]\nname = \"a\"\n").starts_with("states.toml: "));
        assert!(refused(&format!("{one}speed = 2\n")).contains("speed"));
    }

    /// A state can ask for what the character has, and not only for a sign.
    #[test]
    fn a_when_can_test_the_character() {
        let one = "rest = \"a\"\n[[state]]\nname = \"a\"\nwhen = ";
        let when = |text: &str| {
            let states = States::new(&format!("{one}{text}\n"))?;
            Ok::<_, String>(states.condition(states.rest()).unwrap().clone())
        };
        let tags = vec!["X.A".to_owned(), "X.B".to_owned()];
        assert_eq!(when("\"moving\""), Ok(When::Sign("moving".into())));
        assert_eq!(when("{ tags = [\"X.A\", \"X.B\"] }"), Ok(When::Tags(tags)));
        assert_eq!(when("{ runs = \"Push\" }"), Ok(When::Runs("Push".into())));
        assert_eq!(
            when("{ loses = \"Energy\", seconds = 0.5 }"),
            Ok(When::Loses {
                attribute: "Energy".into(),
                ticks: 30
            })
        );
        assert_eq!(
            when("{ loses = \"Energy\", seconds = 0.001 }"),
            Ok(When::Loses {
                attribute: "Energy".into(),
                ticks: 1
            })
        );
        for (text, why) in [
            ("{}", "exactly one of tags, runs and loses"),
            ("{ tags = [] }", "names no tag"),
            ("{ loses = \"Energy\" }", "needs seconds"),
            (
                "{ tags = [\"X\"], loses = \"Energy\", seconds = 1 }",
                "exactly one",
            ),
            ("{ tags = [\"X\"], runs = \"Push\" }", "exactly one"),
            ("{ tags = [\"X\"], seconds = 1 }", "only with loses"),
            ("{ loses = \"X\", seconds = 0 }", "more than 0"),
            ("{ loses = \"X\", seconds = nan }", "more than 0"),
            ("{ loses = \"X\", seconds = 3601 }", "at most 3600"),
            ("{ tag = \"X\" }", "unknown field `tag`"),
            ("3", "when"),
        ] {
            let refused = when(text).unwrap_err();
            assert!(refused.contains(why), "{text}: {refused}");
        }
    }

    /// The first state that holds wins, whatever its kind of `when`.
    #[test]
    fn the_first_state_that_holds_wins() {
        let states = States::new(
            "rest = \"c\"\n[[state]]\nname = \"a\"\nwhen = { tags = [\"X\"] }\n\
             [[state]]\nname = \"b\"\nwhen = \"moving\"\n[[state]]\nname = \"c\"\n",
        )
        .unwrap();
        let named = |name| states.get(name).unwrap();
        assert_eq!(states.first(|_, _| true), named("a"));
        assert_eq!(states.first(|doing, _| doing != named("a")), named("b"));
        assert_eq!(states.first(|_, _| false), named("c"));
        // A sign never picks a test.
        assert_eq!(states.of(&["X"]), named("c"));
        assert_eq!(states.when("X"), None);
    }

    /// A role names a state for whoever plays the clips, whatever the project calls it.
    #[test]
    fn a_role_finds_its_state() {
        let text = "rest = \"a\"\n[[state]]\nname = \"a\"\n[[state]]\nname = \"stroll\"\nrole = \"walk\"\n";
        let states = States::new(text).unwrap();
        assert_eq!(states.role("walk"), states.get("stroll"));
        assert_eq!(states.role("run"), None);
        assert_eq!(states.role("stroll"), None);
    }

    #[test]
    fn a_name_matches_without_case_and_after_the_armature() {
        assert!(matches("Walk", "walk"));
        assert!(matches("Armature|Walk", "walk"));
        assert!(matches(" idle ", "idle"));
        assert!(!matches("Walking", "walk"));
        assert!(!matches("Walk|Armature", "walk"));
    }
}
