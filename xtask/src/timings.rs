//! How long the builds take, against the budgets in `gates/budgets.json`.
//!
//! `cargo xtask gate` saves its times. This command adds the time from an edit to a test result,
//! and compares with the last run on `main` if there is one. Machines differ too much for a hard
//! limit: a slower PR says why.
//!
//! CI runs the parts of the gate at the same time, and each job reports its own part. So the gate
//! fits its budget if each part does.

use std::{
    fmt::Write,
    path::PathBuf,
    time::{Instant, SystemTime},
};

use serde_json::{Value, json};

use crate::{
    Result,
    gate::Part,
    run::{output, read, target},
};

/// A PR that is slower than `main` by more than this gives a reason.
const TOLERANCE: f64 = 1.2;
/// Below this, the difference is noise.
const NOISE: f64 = 5.0;
/// Set by CI at the start of a job, in seconds since 1970.
const START: &str = "KEPLER_JOB_START";

fn file() -> Result<PathBuf> {
    Ok(target()?.join("timings.json"))
}

fn write(value: &Value) -> Result {
    let file = file()?;
    std::fs::write(&file, value.to_string()).map_err(|e| format!("{}: {e}", file.display()))
}

/// Keeps the times of a gate that passed.
pub fn save(part: Option<Part>, steps: &[(&str, f64)]) -> Result {
    let total: f64 = steps.iter().map(|s| s.1).sum();
    let steps: Vec<Value> = steps.iter().map(|(name, s)| json!([name, s])).collect();
    write(&json!({ "part": part.map(Part::name), "gate": total, "steps": steps }))
}

/// Seconds since the job started, if CI says when: the time for the toolchain, the cache and this
/// program.
pub fn setup() -> Result<Option<f64>> {
    let Ok(start) = std::env::var(START) else {
        return Ok(None);
    };
    let start: u64 = start.parse().map_err(|e| format!("{START}: {e}"))?;
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    let now = now.map_err(|e| e.to_string())?.as_secs();
    Ok(Some(now.saturating_sub(start) as f64))
}

/// The time from saving a file in `kepler-ecs` to its test results.
fn edit() -> Result<f64> {
    let test = ["test", "-p", "kepler-ecs", "--locked", "--quiet"];
    output("cargo", &test)?;
    // A new time stamp is an edit for cargo, and leaves the file as it is.
    let source = "crates/sim/ecs/src/lib.rs";
    let edited = std::fs::File::options()
        .append(true)
        .open(source)
        .and_then(|f| f.set_modified(std::time::SystemTime::now()));
    edited.map_err(|e| format!("{source}: {e}"))?;
    let start = Instant::now();
    output("cargo", &test)?;
    Ok(start.elapsed().as_secs_f64())
}

pub fn report() -> Result {
    let missing = |e| format!("{e}\nRun `cargo xtask gate` first");
    let mut now = parse(&read(file()?).map_err(missing)?)?;
    // Only this part has the build of `kepler-ecs` that an edit starts from.
    if now["part"].is_null() || now["part"] == Part::Checks.name() {
        now["edit"] = json!(edit()?);
    }
    write(&now)?;
    let before = match std::env::var("KEPLER_BASELINE") {
        Ok(path) if PathBuf::from(&path).exists() => parse(&read(path)?)?,
        _ => Value::Null,
    };
    let budgets = parse(&read("gates/budgets.json")?)?;
    let table = table(&budgets, &now, &before);
    println!("{table}");
    if let Some(summary) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        std::fs::write(summary, table).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn parse(text: &str) -> Result<Value> {
    serde_json::from_str(text).map_err(|e| e.to_string())
}

fn table(budgets: &Value, now: &Value, before: &Value) -> String {
    let mut out = String::from("| | Time | Budget | `main` | |\n|---|---|---|---|---|\n");
    let mut row = |what: &str, now: Option<f64>, budget: Option<f64>, before: Option<f64>| {
        let cell = |x: Option<f64>| x.map_or("".into(), |x| format!("{x:.1} s"));
        let slower =
            matches!((now, before), (Some(n), Some(b)) if n > b * TOLERANCE && n - b > NOISE);
        let over = matches!((now, budget), (Some(n), Some(b)) if n > b);
        let note = match (over, slower) {
            (true, true) => "over budget, and slower than `main`: say why in the PR",
            (true, false) => "over budget",
            (false, true) => "slower than `main`: say why in the PR",
            (false, false) => "",
        };
        let (now, budget, before) = (cell(now), cell(budget), cell(before));
        let _ = writeln!(out, "| {what} | {now} | {budget} | {before} | {note} |");
    };
    for (name, budget) in budgets.as_object().into_iter().flatten() {
        let mut what = budget["what"].as_str().unwrap_or(name).to_owned();
        match now["part"].as_str() {
            Some(part) if name == "gate" => what += &format!(", {part}"),
            // Another part measures it.
            Some(_) if now[name].is_null() => continue,
            _ => {}
        }
        row(
            &what,
            now[name].as_f64(),
            budget["seconds"].as_f64(),
            before[name].as_f64(),
        );
    }
    let steps = |run: &Value| run["steps"].as_array().cloned().unwrap_or_default();
    let old = steps(before);
    for step in steps(now) {
        let same = old.iter().find(|o| o[0] == step[0]);
        let name = format!("Gate step: {}", step[0].as_str().unwrap_or_default());
        row(
            &name,
            step[1].as_f64(),
            None,
            same.and_then(|s| s[1].as_f64()),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_got_slower() {
        let budgets = json!({ "gate": { "what": "Gates", "seconds": 100 } });
        let run = |gate: f64, step: f64| json!({ "gate": gate, "steps": [["lints", step]] });
        let lines = |now: Value, before: Value| -> Vec<String> {
            let table = table(&budgets, &now, &before);
            table.lines().skip(2).map(str::to_owned).collect()
        };
        assert_eq!(
            lines(run(50.0, 4.0), Value::Null),
            [
                "| Gates | 50.0 s | 100.0 s |  |  |",
                "| Gate step: lints | 4.0 s |  |  |  |"
            ]
        );
        let slow = lines(run(130.0, 8.0), run(100.0, 4.0));
        assert!(slow[0].ends_with("| over budget, and slower than `main`: say why in the PR |"));
        // Twice as long, but only by a few seconds.
        assert!(slow[1].ends_with("| 4.0 s |  |"));
        assert!(lines(run(119.0, 4.0), run(100.0, 4.0))[0].ends_with("| over budget |"));
    }

    #[test]
    fn a_part_reports_only_what_it_measured() {
        let budgets = json!({
            "gate": { "what": "Gates", "seconds": 100 },
            "edit": { "what": "Edit", "seconds": 10 }
        });
        let now = json!({ "part": "tests", "gate": 120.0, "steps": [] });
        let table = table(&budgets, &now, &Value::Null);
        let lines: Vec<&str> = table.lines().skip(2).collect();
        assert_eq!(
            lines,
            ["| Gates, tests | 120.0 s | 100.0 s |  | over budget |"]
        );
    }
}
