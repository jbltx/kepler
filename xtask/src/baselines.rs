//! Gates that only get stricter.
//!
//! A measured gate keeps its numbers from `main` in `gates/baselines/<name>.json`, one number per
//! key, such as a crate. A PR fails if one gets worse than that. After a merge, the train writes the
//! numbers that got better, so the next PR must hold them. Nothing here ever makes one worse: the
//! owner does that by hand, in a PR with the label `gate-change`.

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
    // For times and sizes, which no gate measures yet.
    #[cfg_attr(not(test), expect(dead_code))]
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
    pub tolerance: f64,
}

/// Every gate with a baseline. The train tightens these after a merge.
pub const ALL: [Gate; 1] = [crate::coverage::GATE];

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

    /// Where the gate leaves what it measured, for the train, in a build folder.
    pub fn measured_file(&self, target: &Path) -> PathBuf {
        target.join("baselines").join(format!("{}.json", self.name))
    }

    fn worse(&self, now: f64, before: f64) -> bool {
        match self.better {
            Better::Higher => now < before - self.tolerance,
            Better::Lower => now > before + self.tolerance,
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
                self.worse(now, before).then(|| {
                    let unit = self.unit;
                    format!("{key}: {now:.2}{unit}, `main` has {before:.2}{unit}")
                })
            })
            .collect();
        if worse.is_empty() {
            return Ok(());
        }
        Err(format!(
            "{} got worse, by more than {}{}:\n  {}",
            self.what,
            self.tolerance,
            self.unit,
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

    /// Compares with the baseline, and keeps the numbers for the train.
    pub fn check(&self, now: &Values) -> Result {
        let file = self.measured_file(&target()?);
        let folder = file.parent().ok_or("no folder")?;
        std::fs::create_dir_all(folder)
            .and_then(|()| std::fs::write(&file, show(now)))
            .map_err(|e| format!("{}: {e}", file.display()))?;
        self.compare(&self.read()?, now)
    }
}

/// What the last gate measured in a build folder, by gate name, for the train. Removes it, so that
/// it can't count twice.
pub fn take_measured(target: &Path) -> Result<Value> {
    let mut all = serde_json::Map::new();
    for gate in ALL {
        let file = gate.measured_file(target);
        if let Ok(text) = read(&file) {
            all.insert(
                gate.name.into(),
                serde_json::to_value(parse(&text)?).map_err(|e| e.to_string())?,
            );
            let _ = std::fs::remove_file(&file);
        }
    }
    Ok(Value::Object(all))
}

/// Says whether numbers from an earlier run hold these baselines. Each gate must have measured.
pub fn hold(measured: &Value, baseline: impl Fn(&Gate) -> Result<Values>) -> Result {
    for gate in ALL {
        let now = measured.get(gate.name).ok_or("a gate has no numbers")?;
        let now = parse(&now.to_string()).map_err(|e| format!("{}: {e}", gate.name))?;
        if now.is_empty() {
            return Err(format!("{}: no numbers", gate.name));
        }
        gate.compare(&baseline(&gate)?, &now)?;
    }
    Ok(())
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
        tolerance: 0.5,
    };

    const TIME: Gate = Gate {
        name: "time",
        what: "time",
        unit: " s",
        better: Better::Lower,
        tolerance: 0.0,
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
    fn the_train_tightens_only_what_got_better() {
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
