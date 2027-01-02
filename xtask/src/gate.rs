//! The gates that a PR must pass, and the parts in which CI runs them.

use std::time::Instant;

use crate::{
    Result, benches, coverage, deny, frames, fuzz, gltf_samples, hashes, mutants, rules, run::show,
    soak, timings, web,
};

/// CI runs each part on a machine of its own, at the same time: see the matrix in
/// `.github/workflows/ci.yml`. A gate goes into the part that builds the same things. If a part
/// gets slower than the budget, move a gate or make a new part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// What needs normal builds.
    Checks,
    /// The tests, in a build with coverage.
    Tests,
    /// The fuzz targets, in a build of their own.
    Fuzz,
    /// Instruction counts, in a build for speed.
    Benches,
    /// Frame times of the render samples against `main`'s, in two builds for speed.
    Frames,
    /// Only for PRs. On `main` the change is already in.
    Mutants,
}

impl Part {
    const ALL: [Self; 6] = [
        Self::Checks,
        Self::Tests,
        Self::Fuzz,
        Self::Benches,
        Self::Frames,
        Self::Mutants,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Checks => "checks",
            Self::Tests => "tests",
            Self::Fuzz => "fuzz",
            Self::Benches => "benches",
            Self::Frames => "frames",
            Self::Mutants => "mutants",
        }
    }

    pub fn parse(name: &str) -> Result<Self> {
        let part = Self::ALL.into_iter().find(|part| part.name() == name);
        part.ok_or_else(|| {
            let all = Self::ALL.map(Self::name).join(", ");
            format!("the gate has no part {name}, only {all}")
        })
    }
}

type Step<'a> = (Part, &'a str, &'a dyn Fn() -> Result);

/// Set by CI to `true` on a PR whose files `xtask/docs-only.sh` finds are only docs. Nothing there
/// is built or tested, so only the rules run: titles, change files, the review record and the guide.
const DOCS_ONLY: &str = "KEPLER_DOCS_ONLY";
/// The one gate that a PR of docs still passes.
const RULES: &str = "rules";

fn cargo(args: &'static str) -> impl Fn() -> Result {
    move || show("cargo", &args.split(' ').collect::<Vec<_>>())
}

/// Every PR gate, cheapest first.
pub fn all() -> Result {
    run(|_, _| true, None)
}

/// One part, for a job of CI.
pub fn part(part: Part) -> Result {
    let docs_only = std::env::var(DOCS_ONLY).is_ok_and(|value| value == "true");
    run(wanted(part, docs_only), Some(part))
}

/// Whether a part of CI runs a gate.
fn wanted(part: Part, docs_only: bool) -> impl Fn(Part, &str) -> bool {
    move |p, name| p == part && (!docs_only || name == RULES)
}

fn run(wanted: impl Fn(Part, &str) -> bool, only: Option<Part>) -> Result {
    let steps: [Step; 16] = [
        (Part::Checks, "format", &cargo("fmt --all --check")),
        (Part::Checks, RULES, &rules::check),
        (Part::Checks, "licenses", &deny::check),
        (
            Part::Checks,
            "lints",
            &cargo("clippy --workspace --all-targets --locked -- -D warnings"),
        ),
        // The tests run once, with coverage, which may not drop below `main`'s.
        (Part::Tests, "tests and coverage", &coverage::tests),
        (
            Part::Checks,
            "script lints",
            &cargo(
                "clippy -p kepler-script -p kepler-grader --features kepler-script/wasm,kepler-grader/wasm --all-targets --locked -- -D warnings",
            ),
        ),
        (
            Part::Checks,
            "scripts, native and wasm",
            &cargo("test -p kepler-grader --features wasm --locked --quiet"),
        ),
        (Part::Checks, "state hashes", &|| {
            hashes::compare(hashes::Options::default())
        }),
        // Fetched once into `target/`, which CI keeps in a cache of its own.
        (Part::Checks, "glTF sample models", &gltf_samples::check),
        // Both after the state hashes, which build Jolt for wasm32.
        (Part::Checks, "web lints", &web::lints),
        (Part::Checks, "web page", &web::check),
        // About 30 s of fuzzing, after its own build.
        (Part::Fuzz, "fuzz", &fuzz::check),
        // Not more than 5 % more instructions than `main`'s, in each benchmark.
        (Part::Benches, "benchmarks", &benches::check),
        // In the same build for speed: no leak and no rise per tick over 30 minutes of the test game.
        (Part::Benches, "soak", &soak::check),
        // Not more than 1.5 times `main`'s time in a case of the render samples, nor 1.1 times
        // on average.
        (Part::Frames, "frame times", &frames::check),
        // Last, because it runs the tests of a crate once per mutant.
        (Part::Mutants, "mutants", &mutants::check),
    ];
    let mut times = vec![];
    // Counts what CI did before this, such as loading the cache.
    times.extend(timings::setup()?.map(|seconds| ("setup", seconds)));
    for (_, name, step) in steps.iter().filter(|(part, name, _)| wanted(*part, name)) {
        let start = Instant::now();
        step().map_err(|e| format!("{e}\n\ngate failed: {name}"))?;
        times.push((*name, start.elapsed().as_secs_f64()));
    }
    match only {
        None => println!("\nall gates pass"),
        Some(part) => println!("\nall gates of the part {} pass", part.name()),
    }
    for (name, seconds) in &times {
        println!("{seconds:>7.1} s  {name}");
    }
    timings::save(only, &times)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A part without a job would never run on a PR.
    #[test]
    fn ci_runs_every_part() {
        let ci = include_str!("../../.github/workflows/ci.yml");
        let parts = Part::ALL.map(|part| format!("{:?}", part.name()));
        let jobs = format!("[{}]", parts.join(", "));
        assert!(ci.contains(&jobs), "no {jobs} in ci.yml");
        assert!(ci.contains("cargo xtask gate --part ${{ matrix.part }}"));
    }

    /// A list with a limit misses the old issues past it, and a red night would open a second one.
    #[test]
    fn red_night_reads_every_open_issue() {
        let red = include_str!("../../.github/workflows/red-night.yml");
        let list = red
            .lines()
            .find(|line| line.contains("state=open") || line.contains("--state open"))
            .expect("red-night.yml lists the open issues");
        assert!(list.contains("--paginate"), "{list}");
        assert!(!red.contains("--limit"), "red-night.yml stops at a limit");
    }

    /// A PR of docs passes the rules and nothing else, and any other PR every gate of its part.
    #[test]
    fn a_pr_of_docs_runs_only_the_rules() {
        let docs = wanted(Part::Checks, true);
        assert!(docs(Part::Checks, RULES));
        assert!(!docs(Part::Checks, "format"));
        assert!(!docs(Part::Checks, "lints"));
        let tests = wanted(Part::Tests, true);
        assert!(!tests(Part::Tests, "tests and coverage"));
        assert!(!tests(Part::Checks, RULES));

        let code = wanted(Part::Checks, false);
        assert!(code(Part::Checks, RULES));
        assert!(code(Part::Checks, "format"));
        assert!(!code(Part::Tests, "tests and coverage"));
    }

    /// CI decides before it builds anything, and tells the gate.
    #[test]
    fn ci_asks_the_script_and_tells_the_gate() {
        let ci = include_str!("../../.github/workflows/ci.yml");
        assert!(
            ci.contains("xtask/docs-only.sh HEAD^1"),
            "ci.yml doesn't ask"
        );
        assert!(
            ci.contains(&format!("{DOCS_ONLY}: ")),
            "ci.yml doesn't set {DOCS_ONLY}"
        );
        assert!(
            ci.contains(r#"'["checks"]'"#),
            "a PR of docs still runs every part"
        );
    }

    #[test]
    fn an_unknown_part_is_refused() {
        assert_eq!(Part::parse("tests"), Ok(Part::Tests));
        assert!(Part::parse("test").is_err());
    }
}
