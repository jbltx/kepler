use std::time::Instant;

use crate::{Result, coverage, hashes, rules, run::show, timings};

fn cargo(args: &'static str) -> impl Fn() -> Result {
    move || show("cargo", &args.split(' ').collect::<Vec<_>>())
}

/// Every PR gate, cheapest first.
pub fn all() -> Result {
    let steps: [(&str, &dyn Fn() -> Result); 7] = [
        ("format", &cargo("fmt --all --check")),
        ("rules", &rules::check),
        (
            "lints",
            &cargo("clippy --workspace --all-targets --locked -- -D warnings"),
        ),
        // The tests run once, with coverage, which may not drop below `main`'s.
        ("tests and coverage", &coverage::tests),
        (
            "script lints",
            &cargo(
                "clippy -p kepler-script -p kepler-grader --features kepler-script/wasm,kepler-grader/wasm --all-targets --locked -- -D warnings",
            ),
        ),
        (
            "scripts, native and wasm",
            &cargo("test -p kepler-grader --features wasm --locked --quiet"),
        ),
        ("state hashes", &|| {
            hashes::compare(hashes::Options::default())
        }),
    ];
    let mut times = vec![];
    for (name, step) in steps {
        let start = Instant::now();
        step().map_err(|e| format!("{e}\n\ngate failed: {name}"))?;
        times.push((name, start.elapsed().as_secs_f64()));
    }
    println!("\nall gates pass");
    for (name, seconds) in &times {
        println!("{seconds:>7.1} s  {name}");
    }
    timings::save(&times)
}
