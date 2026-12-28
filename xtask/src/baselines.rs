//! Gates that only get stricter.
//!
//! A measured gate keeps its numbers from `main` in `gates/baselines/<name>.json`, one number per
//! key, such as a crate. A PR fails if one gets worse than that. After a merge, CI writes the
//! numbers that got better, so the next PR must hold them: see `ratchet`. Nothing here ever makes
//! one worse: the owner does that by hand.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::{
    Result,
    run::{read, target},
};

/// Numbers by key, such as line coverage by crate.
pub type Values = BTreeMap<String, f64>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Better {
    Higher,
    /// For times and sizes.
    Lower,
}

/// A gate with a baseline.
#[derive(Clone, Copy, Debug)]
pub struct Gate {
    /// The file in `gates/baselines`, without `.json`.
    pub name: &'static str,
    /// What one number is, for messages: "line coverage".
    pub what: &'static str,
    /// After a number, for messages: "%".
    pub unit: &'static str,
    pub better: Better,
    /// How much worse a number may get before the gate fails, for noise.
    pub tolerance: Tolerance,
    /// Decimals of a number in messages.
    pub decimals: usize,
}

/// How much worse a number may get.
#[derive(Clone, Copy, Debug)]
pub enum Tolerance {
    /// In the gate's unit, such as 0.5 points of coverage.
    Points(f64),
    /// A share of the baseline, in percent, such as 5 % more instructions.
    Percent(f64),
}

/// Every gate with a baseline. CI tightens these after a merge.
pub const ALL: [Gate; 2] = [crate::coverage::GATE, crate::benches::GATE];

/// Numbers keep this many decimals, so that noise below doesn't change the file.
const DECIMALS: i32 = 2;

pub fn round(value: f64) -> f64 {
    let scale = 10f64.powi(DECIMALS);
    (value * scale).round() / scale
}

impl Gate {
    pub fn file(&self) -> PathBuf {
        PathBuf::from(format!("gates/baselines/{}.json", self.name))
    }

    /// Where the gate leaves what it measured, for CI, in a build folder.
    pub fn measured_file(&self, target: &Path) -> PathBuf {
        target.join("baselines").join(format!("{}.json", self.name))
    }

    fn worse(&self, now: f64, before: f64) -> bool {
        let slack = match self.tolerance {
            Tolerance::Points(points) => points,
            Tolerance::Percent(percent) => before.abs() * percent / 100.0,
        };
        match self.better {
            Better::Higher => now < before - slack,
            Better::Lower => now > before + slack,
        }
    }

    /// The tolerance, for messages: "0.5%" or "5 %".
    fn tolerance(&self) -> String {
        match self.tolerance {
            Tolerance::Points(points) => format!("{points}{}", self.unit),
            Tolerance::Percent(percent) => format!("{percent} %"),
        }
    }

    /// A number with its unit, and how far it is from the baseline when that is in percent.
    fn show(&self, now: f64, before: f64) -> String {
        let (unit, decimals) = (self.unit, self.decimals);
        let both = format!("{now:.decimals$}{unit}, `main` has {before:.decimals$}{unit}");
        match self.tolerance {
            Tolerance::Percent(_) if before != 0.0 => {
                format!("{both} ({:+.1} %)", (now - before) / before.abs() * 100.0)
            }
            _ => both,
        }
    }

    fn best(&self, a: f64, b: f64) -> f64 {
        match self.better {
            Better::Higher => a.max(b),
            Better::Lower => a.min(b),
        }
    }

    /// Says which numbers got worse than the baseline, with both numbers. A key that the baseline
    /// doesn't have is new, and passes. A key that is gone passes too: its crate is gone.
    pub fn compare(&self, baseline: &Values, now: &Values) -> Result {
        let worse: Vec<String> = now
            .iter()
            .filter_map(|(key, &now)| {
                let &before = baseline.get(key)?;
                self.worse(now, before)
                    .then(|| format!("{key}: {}", self.show(now, before)))
            })
            .collect();
        if worse.is_empty() {
            return Ok(());
        }
        Err(format!(
            "{} got worse, by more than {}:\n  {}",
            self.what,
            self.tolerance(),
            worse.join("\n  ")
        ))
    }

    /// The baseline after a merge: the better number of each key, and new keys at their first
    /// number. A key that `now` lacks keeps its number: `now` comes from code of PRs, so a missing
    /// key proves nothing. The owner removes the key of a crate that is gone.
    pub fn tighten(&self, baseline: &Values, now: &Values) -> Values {
        let mut after = baseline.clone();
        for (key, &now) in now {
            let best = baseline.get(key).map_or(now, |&b| self.best(now, b));
            after.insert(key.clone(), round(best));
        }
        after
    }

    pub fn read(&self) -> Result<Values> {
        let file = self.file();
        if !file.exists() {
            return Ok(Values::new());
        }
        parse(&read(&file)?).map_err(|e| format!("{}: {e}", file.display()))
    }

    /// Compares with the baseline, and keeps the numbers for CI.
    pub fn check(&self, now: &Values) -> Result {
        let file = self.measured_file(&target()?);
        let folder = file.parent().ok_or("no folder")?;
        std::fs::create_dir_all(folder)
            .and_then(|()| std::fs::write(&file, show(now)))
            .map_err(|e| format!("{}: {e}", file.display()))?;
        self.compare(&self.read()?, now)
    }
}

/// The baselines that get stricter with what the gates measured, as file and new text. `main`
/// gives the baseline of a gate.
pub fn tightened(
    measured: &Value,
    main: impl Fn(&Gate) -> Result<Values>,
) -> Result<Vec<(Gate, Values, Values)>> {
    let mut changed = vec![];
    for gate in ALL {
        let Some(now) = measured.get(gate.name) else {
            continue;
        };
        let now = parse(&now.to_string()).map_err(|e| format!("{}: {e}", gate.name))?;
        let before = main(&gate)?;
        let after = gate.tighten(&before, &now);
        if after != before {
            changed.push((gate, before, after));
        }
    }
    Ok(changed)
}

/// Says what changed in a baseline, one line per key.
pub fn changes(gate: &Gate, before: &Values, after: &Values) -> Vec<String> {
    after
        .iter()
        .filter(|(key, value)| before.get(*key) != Some(value))
        .map(|(key, value)| match before.get(key) {
            Some(old) => format!("{key}: {old}{} to {value}{}", gate.unit, gate.unit),
            None => format!("{key}: new, {value}{}", gate.unit),
        })
        .chain(
            before
                .keys()
                .filter(|key| !after.contains_key(*key))
                .map(|key| format!("{key}: gone")),
        )
        .collect()
}

/// Reads a baseline. Each number must be finite: a NaN would pass every comparison.
pub fn parse(text: &str) -> Result<Values> {
    let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let object = value.as_object().ok_or("not an object")?;
    object
        .iter()
        .map(|(key, value)| match value.as_f64() {
            Some(n) if n.is_finite() => Ok((key.clone(), n)),
            _ => Err(format!("{key}: not a number")),
        })
        .collect()
}

/// A baseline as the file holds it: one key per line, sorted, so that a diff shows each change.
pub fn show(values: &Values) -> String {
    let lines: Vec<String> = values
        .iter()
        .map(|(key, value)| format!("  {}: {}", Value::from(key.as_str()), round(*value)))
        .collect();
    if lines.is_empty() {
        return "{}\n".into();
    }
    format!("{{\n{}\n}}\n", lines.join(",\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const COVERAGE: Gate = Gate {
        name: "coverage",
        what: "line coverage",
        unit: "%",
        better: Better::Higher,
        tolerance: Tolerance::Points(0.5),
        decimals: 2,
    };

    const TIME: Gate = Gate {
        name: "time",
        what: "time",
        unit: " s",
        better: Better::Lower,
        tolerance: Tolerance::Points(0.0),
        decimals: 2,
    };

    const INSTRUCTIONS: Gate = Gate {
        name: "instructions",
        what: "instructions",
        unit: "",
        better: Better::Lower,
        tolerance: Tolerance::Percent(5.0),
        decimals: 0,
    };

    fn values(pairs: &[(&str, f64)]) -> Values {
        pairs.iter().map(|&(k, v)| (k.to_owned(), v)).collect()
    }

    #[test]
    fn worse_fails_with_the_crate_and_both_numbers() {
        let baseline = values(&[("kepler-ecs", 90.0), ("kepler-math", 80.0)]);
        let now = values(&[("kepler-ecs", 85.25), ("kepler-math", 80.0)]);
        let why = COVERAGE.compare(&baseline, &now).unwrap_err();
        assert!(
            why.contains("kepler-ecs: 85.25%, `main` has 90.00%"),
            "{why}"
        );
        assert!(!why.contains("kepler-math"), "{why}");
    }

    #[test]
    fn better_or_within_tolerance_passes() {
        let baseline = values(&[("kepler-ecs", 90.0)]);
        assert!(
            COVERAGE
                .compare(&baseline, &values(&[("kepler-ecs", 95.0)]))
                .is_ok()
        );
        assert!(
            COVERAGE
                .compare(&baseline, &values(&[("kepler-ecs", 89.5)]))
                .is_ok()
        );
        assert!(
            COVERAGE
                .compare(&baseline, &values(&[("kepler-ecs", 89.4)]))
                .is_err()
        );
    }

    #[test]
    fn lower_is_better_works_the_other_way() {
        let baseline = values(&[("gate", 100.0)]);
        assert!(TIME.compare(&baseline, &values(&[("gate", 99.0)])).is_ok());
        let why = TIME
            .compare(&baseline, &values(&[("gate", 101.0)]))
            .unwrap_err();
        assert!(why.contains("gate: 101.00 s, `main` has 100.00 s"), "{why}");
        let tight = TIME.tighten(&baseline, &values(&[("gate", 98.0)]));
        assert_eq!(tight, values(&[("gate", 98.0)]));
    }

    #[test]
    fn a_share_of_the_baseline_is_noise() {
        let baseline = values(&[("ecs/iterate", 1_000_000.0), ("ecs/restore", 2_000.0)]);
        let within = values(&[("ecs/iterate", 1_050_000.0), ("ecs/restore", 1_000.0)]);
        assert!(INSTRUCTIONS.compare(&baseline, &within).is_ok());
        let slower = values(&[("ecs/iterate", 1_050_001.0), ("ecs/restore", 2_100.0)]);
        let why = INSTRUCTIONS.compare(&baseline, &slower).unwrap_err();
        assert_eq!(
            why,
            "instructions got worse, by more than 5 %:\n  \
             ecs/iterate: 1050001, `main` has 1000000 (+5.0 %)"
        );
    }

    #[test]
    fn a_new_crate_starts_at_its_first_value() {
        let baseline = values(&[("kepler-ecs", 90.0)]);
        let now = values(&[("kepler-ecs", 90.0), ("kepler-new", 12.345)]);
        assert!(COVERAGE.compare(&baseline, &now).is_ok());
        let tight = COVERAGE.tighten(&baseline, &now);
        assert_eq!(tight["kepler-new"], 12.35);
    }

    #[test]
    fn tighten_never_loosens() {
        let baseline = values(&[("up", 50.0), ("down", 50.0)]);
        let now = values(&[("up", 60.0), ("down", 49.8)]);
        let tight = COVERAGE.tighten(&baseline, &now);
        assert_eq!(tight, values(&[("up", 60.0), ("down", 50.0)]));
    }

    #[test]
    fn a_missing_key_keeps_its_baseline() {
        // A PR could leave a crate out of what it measured, to drop that crate's baseline.
        let baseline = values(&[("kepler-ecs", 90.0), ("kepler-math", 80.0)]);
        let now = values(&[("kepler-math", 85.0)]);
        let tight = COVERAGE.tighten(&baseline, &now);
        assert_eq!(
            tight,
            values(&[("kepler-ecs", 90.0), ("kepler-math", 85.0)])
        );
        assert!(
            tightened(&serde_json::json!({ "coverage": {} }), |_| Ok(
                baseline.clone()
            ))
            .unwrap()
            .is_empty()
        );
    }

    #[test]
    fn only_what_got_better_tightens() {
        let measured = serde_json::json!({ "coverage": { "a": 70.0, "b": 40.0, "c": 5.0 } });
        let main = |_: &Gate| Ok(values(&[("a", 60.0), ("b", 50.0)]));
        let changed = tightened(&measured, main).unwrap();
        let [(gate, before, after)] = &changed[..] else {
            panic!("{changed:?}");
        };
        assert_eq!(*after, values(&[("a", 70.0), ("b", 50.0), ("c", 5.0)]));
        assert_eq!(
            changes(gate, before, after),
            ["a: 60% to 70%", "c: new, 5%"]
        );
        let same = |_: &Gate| Ok(values(&[("a", 70.0), ("b", 50.0), ("c", 5.0)]));
        assert!(tightened(&measured, same).unwrap().is_empty());
        assert!(tightened(&serde_json::json!({}), main).unwrap().is_empty());
    }

    #[test]
    fn the_file_reads_back_what_it_wrote() {
        let all = values(&[("b", 1.5), ("a", 99.999)]);
        let text = show(&all);
        assert_eq!(text, "{\n  \"a\": 100,\n  \"b\": 1.5\n}\n");
        assert_eq!(parse(&text).unwrap(), values(&[("a", 100.0), ("b", 1.5)]));
        assert_eq!(parse(&show(&Values::new())).unwrap(), Values::new());
        assert!(parse("{\"a\": \"x\"}").is_err());
    }
}
