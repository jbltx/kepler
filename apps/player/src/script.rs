//! Keys to press without a window, in the format of UGAS's playtests, such as those in a
//! project's `playtests` folder. What they `observe` and `expect` is for tests and is left out here.

#[cfg(not(target_arch = "wasm32"))]
use crate::Result;
use kepler_ugas::Time;
use serde::{Deserialize, de::IgnoredAny};
use std::collections::BTreeMap;
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;

#[derive(Deserialize)]
struct Script {
    steps: Vec<Step>,
}

/// Has one of these.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    /// A key is down if its number isn't zero.
    #[serde(default)]
    set: BTreeMap<String, f64>,
    /// In seconds.
    advance: Option<f64>,
    #[serde(rename = "observe")]
    _observe: Option<IgnoredAny>,
    /// With the next three.
    #[serde(rename = "expect")]
    _expect: Option<IgnoredAny>,
    #[serde(rename = "attributes")]
    _attributes: Option<IgnoredAny>,
    #[serde(rename = "tags")]
    _tags: Option<IgnoredAny>,
    #[serde(rename = "without")]
    _without: Option<IgnoredAny>,
}

/// A key goes down or up before a tick.
#[derive(Clone, Debug, PartialEq)]
pub struct Press {
    pub tick: u64,
    pub key: String,
    pub down: bool,
}

/// How far a script is. Its steps are in seconds, and the game counts ticks.
///
/// It adds the seconds up before it rounds. So many short steps end at the same tick as one long
/// step, and steps shorter than a tick count too.
#[derive(Default)]
struct Clock(Time);

impl Clock {
    /// Returns how many ticks have passed since the start: those nearest to the time, and the later
    /// one of two. `None` if the number is negative or not finite, and then nothing changes.
    fn advance(&mut self, seconds: f64) -> Option<u64> {
        self.0 = self.0.after(Time::from_seconds(seconds)?);
        let near = kepler_math::f64::round(self.0.seconds() * 60.0) as u64;
        // Seconds in floating point can be a bit off, and that matters at a half tick. `Time` is
        // exact, and half a tick is a whole number of its units.
        let half = Time::from_seconds(0.5 / 60.0).expect("a time");
        let is_reached = |tick: u64| {
            let before = tick.checked_sub(1).map(Time::from_ticks);
            before.is_none_or(|before| self.0 >= before.after(half))
        };
        let ticks = [near + 1, near, near.saturating_sub(1)];
        ticks.into_iter().find(|tick| is_reached(*tick))
    }
}

/// The presses of the script at `path`, in the order of their ticks.
#[cfg(not(target_arch = "wasm32"))]
pub fn read(path: &Path) -> Result<Vec<Press>> {
    let text = std::fs::read_to_string(path);
    let text = text.map_err(|e| format!("can't read {}: {e}", path.display()))?;
    Ok(parse(&text).map_err(|e| format!("{}: {e}", path.display()))?)
}

/// The presses of the script `text`, in the order of their ticks.
///
/// # Errors
/// What is wrong with the script.
pub fn parse(text: &str) -> std::result::Result<Vec<Press>, String> {
    let script: Script = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let (mut clock, mut tick, mut presses) = (Clock::default(), 0, vec![]);
    for step in script.steps {
        presses.extend(step.set.into_iter().map(|(key, value)| Press {
            tick,
            key,
            down: value != 0.0,
        }));
        if let Some(seconds) = step.advance {
            let is_allowed = (0.0..=86_400.0).contains(&seconds);
            let now = is_allowed.then(|| clock.advance(seconds)).flatten();
            tick =
                now.ok_or_else(|| format!("`advance` can't be {seconds}: use 0 to 86400 seconds"))?;
        }
    }
    Ok(presses)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_playtest_gives_its_keys_at_their_ticks() {
        let text = r#"{"steps": [
            {"set": {"Key.S": 1}}, {"advance": 1.6}, {"set": {"Key.S": 0}}, {"advance": 3},
            {"set": {"Key.W": 1}}, {"observe": ["speed"]}, {"advance": 2},
            {"expect": {"speed": 1}}, {"set": {"Key.W": 0}}, {"advance": 1}
        ]}"#;
        let press = |tick, key: &str, down| Press {
            tick,
            key: key.into(),
            down,
        };
        let want = [
            press(0, "Key.S", true),
            press(96, "Key.S", false),
            press(276, "Key.W", true),
            press(396, "Key.W", false),
        ];
        assert_eq!(parse(text).unwrap(), want);
    }

    #[test]
    fn short_steps_press_the_keys_at_the_same_ticks() {
        let script = |first: &str, second: &str| {
            let text = format!(
                r#"{{"steps": [{{"set": {{"Key.W": 1}}}}, {first}, {{"set": {{"Key.W": 0}}}},
                              {second}, {{"set": {{"Key.A": 1}}}}]}}"#
            );
            parse(&text).unwrap()
        };
        let times = |count, seconds| vec![format!(r#"{{"advance": {seconds}}}"#); count].join(",");
        let whole = script(&times(1, 1.0), &times(1, 0.5));
        let ticks: Vec<u64> = whole.iter().map(|press| press.tick).collect();
        assert_eq!(ticks, [0, 60, 90]);
        // The second is shorter than half a tick.
        assert_eq!(script(&times(100, 0.01), &times(100, 0.005)), whole);
        assert_eq!(script(&times(3, 0.333_333_333), &times(4, 0.125)), whole);
    }

    #[test]
    fn a_script_that_makes_no_sense_is_refused() {
        for (bad, why) in [
            ("{", "EOF"),
            (r#"{"steps": [{"jump": 1}]}"#, "jump"),
            (r#"{"steps": [{"advance": -1}]}"#, "`advance` can't be -1"),
        ] {
            let error = parse(bad).unwrap_err();
            assert!(error.contains(why), "{bad}: {error}");
        }
        let error = read(Path::new("no/such.json")).unwrap_err().to_string();
        assert!(error.starts_with("can't read no/such.json: "), "{error}");
    }
}
