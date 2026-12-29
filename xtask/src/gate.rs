//! The gates that a PR must pass, and the parts in which CI runs them.

use std::time::Instant;

use crate::{
    Result, benches, coverage, deny, frames, fuzz, gltf_samples, hashes, mutants, rules, run::show,
    timings, web,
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

fn cargo(args: &'static str) -> impl Fn() -> Result {
    move || show("cargo", &args.split(' ').collect::<Vec<_>>())
}

/// Every PR gate, cheapest first.
pub fn all() -> Result {
    run(|_| true, None)
}

/// One part, for a job of CI.
pub fn part(part: Part) -> Result {
    run(|p| p == part, Some(part))
}

fn run(wanted: impl Fn(Part) -> bool, only: Option<Part>) -> Result {
    let steps: [Step; 15] = [
        (Part::Checks, "format", &cargo("fmt --all --check")),
        (Part::Checks, "rules", &rules::check),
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
        // Not more than 1.5 times `main`'s time in a case of the render samples, nor 1.1 times
        // on average.
        (Part::Frames, "frame times", &frames::check),
        // Last, because it runs the tests of a crate once per mutant.
        (Part::Mutants, "mutants", &mutants::check),
    ];
    let mut times = vec![];
    // Counts what CI did before this, such as loading the cache.
    times.extend(timings::setup()?.map(|seconds| ("setup", seconds)));
    for (_, name, step) in steps.iter().filter(|(part, ..)| wanted(*part)) {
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

    #[test]
    fn an_unknown_part_is_refused() {
        assert_eq!(Part::parse("tests"), Ok(Part::Tests));
        assert!(Part::parse("test").is_err());
    }
}
