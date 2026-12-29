//! Fails a PR that makes a frame of the render samples much slower than `main`'s, without a
//! graphics card: see docs/decisions/0008-frame-budgets.md.
//!
//! CI has no graphics card, so the samples draw on Mesa's software rasterizer, lavapipe. Its
//! milliseconds say nothing about a real card, and a shared machine changes them from one run to
//! the next. So this builds `main` too, runs both builds in turns in the same job, and compares
//! their times: a ratio, not a number of milliseconds. The budgets of each `stage.toml` hold on a
//! real card, with `kepler-render-samples --bench`.
//!
//! A PR that makes a case slower on purpose adds a line to `samples/render/slower.txt`. That
//! loosens the gate, so it needs `gate-review`.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::{
    Result, loosening, mutants,
    run::{command, output, read, show_command, target},
};

/// The geometric mean of the ratios of all cases may not pass this. A change to what every pixel
/// does shows in every case: #520 made a scene 22 times slower on a graphics card, and about 2
/// times on lavapipe. The noise of single cases cancels: 0.99 between two builds that draw the same.
pub const MEAN_LIMIT: f64 = 1.1;
/// Nor may one case pass this. Between two builds that draw the same, a case differed by up to
/// 1.3 times on a busy machine.
pub const LIMIT: f64 = 1.5;
/// Small enough for a software rasterizer on four cores, large enough that the pixels cost more
/// than the calls.
const SIZE: &str = "640x360";
const FRAMES: &str = "4";
const TRIES: &str = "1";
/// Runs of each sample of each build, in turns.
const ROUNDS: usize = 3;
const PACKAGE: &str = "kepler-render-samples";
/// Each line lets a case get slower in the PR that adds it.
pub const SLOWER: &str = "samples/render/slower.txt";
/// What else changes what the samples draw, besides the crates they are built from. The root
/// `Cargo.toml` belongs to no crate, but its profiles, such as `opt-level`, change every sample.
const ALSO: [&str; 6] = [
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    ".cargo/",
    "xtask/src/frames.rs",
    SLOWER,
];

pub fn check() -> Result {
    let base = mutants::base()?;
    let paths = draws(&metadata()?)?;
    let mut diff = command("git", &["diff", "--quiet", &base, "--"]);
    diff.args(&paths);
    if diff.status().map_err(|e| e.to_string())?.success() {
        println!("nothing that the render samples are built from changed since {base}");
        return Ok(());
    }
    let folder = target()?.join("frames");
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let this = build(Path::new("."), None, &folder.join("this"))?;
    let main = build_base(&base, &folder)?;
    let help = output(path(&main)?, &["--help"])?;
    if !help.contains("--raw") {
        println!("the samples of {base} can't print raw times yet, so there is nothing to compare");
        return Ok(());
    }
    let bins = [main, this];
    // A sample that only the PR has has nothing to be compared with.
    let theirs = names(&output(path(&bins[0])?, &[])?);
    let samples: Vec<String> = names(&output(path(&bins[1])?, &[])?)
        .into_iter()
        .filter(|s| theirs.contains(s))
        .collect();
    let mut times = [BTreeMap::new(), BTreeMap::new()];
    let card = measure(&bins, &samples, &mut times)?;
    let before = output("git", &["show", &format!("{base}:{SLOWER}")]).unwrap_or_default();
    let allowed = loosening::new_lines(&before, &read(SLOWER).unwrap_or_default());
    let first = compare(&times[0], &times[1], &allowed);
    let mut rounds = ROUNDS;
    if !first.passes() {
        // Noise seldom strikes the same case twice: a case gets slower only if it stays slower.
        let again: Vec<String> = samples
            .iter()
            .filter(|s| {
                first.mean > MEAN_LIMIT
                    || first
                        .over
                        .iter()
                        .any(|case| case.starts_with(&format!("{s}/")))
            })
            .cloned()
            .collect();
        println!("measures again: {}", again.join(", "));
        measure(&bins, &again, &mut times)?;
        rounds *= 2;
    }
    let verdict = compare(&times[0], &times[1], &allowed);
    let clock = if cfg!(target_os = "linux") {
        "processor time"
    } else {
        "time"
    };
    println!(
        "{card}, {clock}, the fastest of {rounds} runs each, in turns\n{}",
        verdict.table
    );
    if verdict.passes() {
        return Ok(());
    }
    let mut why = vec![];
    if verdict.mean > MEAN_LIMIT {
        why.push(format!(
            "All cases take {:.2} times as long as on {base}, more than {MEAN_LIMIT}",
            verdict.mean
        ));
    }
    if !verdict.over.is_empty() {
        why.push(format!(
            "These take more than {LIMIT} times as long as on {base}: {}",
            verdict.over.join(", ")
        ));
    }
    Err(format!(
        "{}\n`cargo run --release -p {PACKAGE} -- <sample> --bench` measures on a graphics card. \
         If that's on purpose, add a line `<case> # why` to {SLOWER} for each, which needs \
         `gate-review`",
        why.join("\n")
    ))
}

/// Runs each sample of each build [`ROUNDS`] times, and keeps the fastest time of each case. The
/// builds take turns one sample at a time, so that both see the machine as it is then. Gives the
/// graphics card.
fn measure(
    bins: &[PathBuf; 2],
    samples: &[String],
    times: &mut [BTreeMap<String, f64>; 2],
) -> Result<String> {
    let mut card = String::new();
    for round in 0..ROUNDS {
        for (i, sample) in samples.iter().enumerate() {
            for side in order(round + i) {
                let mut args = vec![
                    sample.as_str(),
                    "--bench",
                    "--raw",
                    "--size",
                    SIZE,
                    "--frames",
                    FRAMES,
                    "--tries",
                    TRIES,
                ];
                if cfg!(target_os = "linux") {
                    args.push("--cpu");
                }
                let (name, run) = parse(&output(path(&bins[side])?, &args)?)?;
                card = name;
                fastest(&mut times[side], run);
            }
        }
    }
    Ok(card)
}

/// The samples, from what `kepler-render-samples` prints without arguments: one per line, its name
/// first.
fn names(list: &str) -> Vec<String> {
    list.lines()
        .filter_map(|l| l.split_whitespace().next())
        .map(str::to_owned)
        .collect()
}

fn path(bin: &Path) -> Result<&str> {
    bin.to_str()
        .ok_or_else(|| format!("{} isn't UTF-8", bin.display()))
}

fn metadata() -> Result<Value> {
    let text = output("cargo", &["metadata", "--format-version", "1", "--locked"])?;
    serde_json::from_str(&text).map_err(|e| format!("cargo metadata: {e}"))
}

/// The folders of the workspace's crates that the samples are built from, and the files in
/// [`ALSO`], relative to the root.
fn draws(metadata: &Value) -> Result<Vec<String>> {
    let root = metadata["workspace_root"]
        .as_str()
        .ok_or("no workspace root")?;
    let packages = metadata["packages"].as_array().ok_or("no packages")?;
    let nodes = metadata["resolve"]["nodes"]
        .as_array()
        .ok_or("no resolve")?;
    let deps: BTreeMap<&str, Vec<&str>> = nodes
        .iter()
        .filter_map(|node| {
            let id = node["id"].as_str()?;
            let deps = node["dependencies"].as_array()?;
            Some((id, deps.iter().filter_map(Value::as_str).collect()))
        })
        .collect();
    let id = |p: &Value| p["id"].as_str().unwrap_or_default().to_owned();
    let start = packages
        .iter()
        .find(|p| p["name"] == PACKAGE)
        .map(id)
        .ok_or_else(|| format!("no package {PACKAGE}"))?;
    let mut seen = vec![start.clone()];
    let mut next = vec![start];
    while let Some(at) = next.pop() {
        for dep in deps.get(at.as_str()).into_iter().flatten() {
            if !seen.iter().any(|s| s == dep) {
                seen.push((*dep).to_owned());
                next.push((*dep).to_owned());
            }
        }
    }
    let mut paths: Vec<String> = packages
        .iter()
        .filter(|p| seen.contains(&id(p)))
        .filter_map(|p| {
            let folder = Path::new(p["manifest_path"].as_str()?).parent()?;
            let inside = folder.strip_prefix(root).ok()?.to_str()?;
            Some(format!("{inside}/"))
        })
        .collect();
    paths.sort();
    paths.extend(ALSO.map(str::to_owned));
    Ok(paths)
}

/// `main` in a checkout of its own, with its own build folder: cargo names a crate's files by its
/// path inside the workspace, so in a shared folder one build could take the other's for new.
fn build_base(base: &str, folder: &Path) -> Result<PathBuf> {
    let checkout = folder.join("main");
    let at = path(&checkout)?;
    if checkout.exists() {
        let _ = output("git", &["worktree", "remove", "--force", at]);
        std::fs::remove_dir_all(&checkout).ok();
    }
    output("git", &["worktree", "prune"])?;
    output("git", &["worktree", "add", "--detach", at, base])?;
    let built = build(
        &checkout,
        Some(&folder.join("main-target")),
        &folder.join("main-bin"),
    );
    output("git", &["worktree", "remove", "--force", at])?;
    built
}

/// Builds the samples for speed in `checkout`, and copies the program to `to`.
fn build(checkout: &Path, target_dir: Option<&Path>, to: &Path) -> Result<PathBuf> {
    let mut cargo = command("cargo", &["build", "--release", "--locked", "-p", PACKAGE]);
    cargo.current_dir(checkout);
    if let Some(dir) = target_dir {
        cargo.env("CARGO_TARGET_DIR", dir);
    }
    show_command(&mut cargo)?;
    let dir = match target_dir {
        Some(dir) => dir.to_owned(),
        None => target()?,
    };
    let built = dir
        .join("release")
        .join(format!("{PACKAGE}{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(&built, to)
        .map_err(|e| format!("{} to {}: {e}", built.display(), to.display()))?;
    Ok(to.to_owned())
}

/// Which build runs first in a round: `main` (0) or the PR (1). Turns, so that neither is always
/// the one on a warmer or a busier machine.
fn order(round: usize) -> [usize; 2] {
    if round.is_multiple_of(2) {
        [0, 1]
    } else {
        [1, 0]
    }
}

/// The graphics card, and the milliseconds of each case, from what `--bench --raw` prints.
fn parse(text: &str) -> Result<(String, Vec<(String, f64)>)> {
    let mut lines = text.lines();
    let card = lines
        .next()
        .and_then(|l| l.strip_prefix("# "))
        .ok_or_else(|| format!("no `# <card>` line first in\n{text}"))?;
    let mut cases = vec![];
    for line in lines {
        let wrong = || format!("not `<case>\\t<ms>`: {line}");
        let (name, ms) = line.split_once('\t').ok_or_else(wrong)?;
        let ms: f64 = ms.parse().map_err(|_| wrong())?;
        if !ms.is_finite() || ms <= 0.0 {
            return Err(wrong());
        }
        cases.push((name.to_owned(), ms));
    }
    if cases.is_empty() {
        return Err(format!("no cases in\n{text}"));
    }
    Ok((card.to_owned(), cases))
}

fn fastest(best: &mut BTreeMap<String, f64>, run: Vec<(String, f64)>) {
    for (name, ms) in run {
        let at = best.entry(name).or_insert(ms);
        *at = at.min(ms);
    }
}

/// How the PR's times compare with `main`'s.
struct Verdict {
    table: String,
    /// The cases over [`LIMIT`] that slower.txt doesn't allow.
    over: Vec<String>,
    /// The geometric mean of the ratios of the cases that slower.txt doesn't allow.
    mean: f64,
}

impl Verdict {
    fn passes(&self) -> bool {
        self.over.is_empty() && self.mean <= MEAN_LIMIT
    }
}

/// A table of each case on `main` and in the PR, and what's too slow. A case that only one side
/// has isn't compared.
fn compare(
    main: &BTreeMap<String, f64>,
    this: &BTreeMap<String, f64>,
    allowed: &[String],
) -> Verdict {
    let mut table = format!("{:<28} {:>9} {:>9} {:>7}\n", "ms", "main", "this", "ratio");
    let mut over = vec![];
    let (mut logs, mut counted) = (0.0, 0u32);
    let mut names: Vec<&String> = main.keys().chain(this.keys()).collect();
    names.sort();
    names.dedup();
    for name in names {
        let cell = |t: Option<&f64>| t.map_or_else(|| "-".into(), |t| format!("{t:.2}"));
        let (m, t) = (main.get(name), this.get(name));
        let (ratio, note) = match (m, t) {
            (Some(m), Some(t)) => {
                let ratio = t / m;
                if !allowed.contains(name) {
                    logs += ratio.ln();
                    counted += 1;
                }
                let note = if ratio <= LIMIT {
                    ""
                } else if allowed.contains(name) {
                    "  slower, as slower.txt allows"
                } else {
                    over.push(name.clone());
                    "  too slow"
                };
                (format!("{ratio:.2}"), note)
            }
            (None, _) => ("new".into(), ""),
            (_, None) => ("gone".into(), ""),
        };
        table.push_str(&format!(
            "{name:<28} {:>9} {:>9} {ratio:>7}{note}\n",
            cell(m),
            cell(t)
        ));
    }
    let mean = if counted == 0 {
        1.0
    } else {
        (logs / f64::from(counted)).exp()
    };
    table.push_str(&format!(
        "{:<28} {:>9} {:>9} {mean:>7.2}\n",
        "geometric mean", "", ""
    ));
    Verdict { table, over, mean }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn times(cases: &[(&str, f64)]) -> BTreeMap<String, f64> {
        cases.iter().map(|(n, t)| ((*n).to_owned(), *t)).collect()
    }

    #[test]
    fn the_raw_times_are_read_and_mistakes_refused() {
        let (card, cases) = parse("# llvmpipe, 640 x 360\na/scene\t1.5\na/all\t2.25\n").unwrap();
        assert_eq!(card, "llvmpipe, 640 x 360");
        assert_eq!(cases, [("a/scene".into(), 1.5), ("a/all".into(), 2.25)]);
        for wrong in [
            "",
            "a/scene\t1.5",
            "# card\n",
            "# card\na/scene 1.5",
            "# card\na/scene\tfast",
            "# card\na/scene\t0",
            "# card\na/scene\tNaN",
        ] {
            assert!(parse(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn the_names_of_the_samples_come_first() {
        let list = "bloom          A street at night\nlighting       A square\n\n";
        assert_eq!(names(list), ["bloom", "lighting"]);
    }

    #[test]
    fn the_fastest_run_counts() {
        let mut best = BTreeMap::new();
        fastest(&mut best, vec![("a".into(), 3.0), ("b".into(), 1.0)]);
        fastest(&mut best, vec![("a".into(), 2.0), ("b".into(), 4.0)]);
        assert_eq!(best, times(&[("a", 2.0), ("b", 1.0)]));
    }

    #[test]
    fn the_builds_take_turns_going_first() {
        assert_eq!(order(0), [0, 1]);
        assert_eq!(order(1), [1, 0]);
        assert_eq!(order(2), [0, 1]);
    }

    #[test]
    fn a_case_over_the_limit_fails_unless_slower_txt_allows_it() {
        let main = times(&[("a/scene", 1.0), ("a/all", 2.0), ("a/gone", 1.0)]);
        let this = times(&[("a/scene", 1.2), ("a/all", 3.2), ("a/new", 9.0)]);
        let v = compare(&main, &this, &[]);
        assert_eq!(v.over, ["a/all"], "{}", v.table);
        assert!(v.table.contains("1.60  too slow"), "{}", v.table);
        assert!(
            v.table.contains("new") && v.table.contains("gone"),
            "{}",
            v.table
        );
        assert!(!v.passes());
        let v = compare(&main, &this, &["a/all".into()]);
        assert!(v.over.is_empty(), "{}", v.table);
        assert!(v.table.contains("as slower.txt allows"), "{}", v.table);
        // Only a/scene counts then.
        assert!((v.mean - 1.2).abs() < 1e-9, "{}", v.mean);
        assert!(!v.passes());
        // Exactly at the limits still passes.
        let v = compare(&main, &times(&[("a/scene", MEAN_LIMIT)]), &[]);
        assert!(v.passes(), "{}", v.table);
        let v = compare(
            &times(&[("a", 1.0), ("b", 1.0)]),
            &times(&[("a", LIMIT), ("b", 0.8)]),
            &[],
        );
        assert!(
            v.over.is_empty() && v.mean < MEAN_LIMIT && v.passes(),
            "{}",
            v.table
        );
    }

    #[test]
    fn many_cases_a_little_slower_fail_together() {
        let names = ["a", "b", "c", "d"];
        let main = times(&names.map(|n| (n, 1.0)));
        let v = compare(&main, &times(&names.map(|n| (n, 1.2))), &[]);
        assert!(v.over.is_empty() && !v.passes(), "{}", v.table);
        assert!(
            v.table.contains("geometric mean") && v.table.contains("1.20"),
            "{}",
            v.table
        );
        // Nothing to compare is no slower.
        assert!(compare(&main, &BTreeMap::new(), &[]).passes());
    }

    #[test]
    fn the_crates_that_the_samples_use_and_nothing_else() {
        let package = |name: &str, path: &str| json!({ "name": name, "id": format!("{name}-id"), "manifest_path": format!("/w/{path}/Cargo.toml") });
        let node = |name: &str, deps: &[&str]| {
            let deps: Vec<String> = deps.iter().map(|d| format!("{d}-id")).collect();
            json!({ "id": format!("{name}-id"), "dependencies": deps })
        };
        let metadata = json!({
            "workspace_root": "/w",
            "packages": [
                package(PACKAGE, "samples/render"),
                package("kepler-render", "crates/present/render"),
                package("kepler-math", "crates/sim/math"),
                package("kepler-ecs", "crates/sim/ecs"),
                // Outside the workspace, such as one from crates.io.
                json!({ "name": "wgpu", "id": "wgpu-id", "manifest_path": "/registry/wgpu/Cargo.toml" }),
            ],
            "resolve": { "nodes": [
                node(PACKAGE, &["kepler-render", "wgpu"]),
                node("kepler-render", &["kepler-math", "wgpu", PACKAGE]),
                node("kepler-math", &[]),
                node("kepler-ecs", &["kepler-math"]),
                node("wgpu", &[]),
            ]},
        });
        let paths = draws(&metadata).unwrap();
        let mut want = vec![
            "crates/present/render/",
            "crates/sim/math/",
            "samples/render/",
        ];
        want.extend(ALSO);
        assert_eq!(paths, want);
        assert!(
            draws(&json!({ "workspace_root": "/w", "packages": [], "resolve": { "nodes": [] } }))
                .is_err()
        );
    }

    /// The real workspace: the renderer is in, the simulation's crates that don't draw are out.
    #[test]
    fn the_samples_are_built_from_the_renderer() {
        let paths = draws(&metadata().unwrap()).unwrap();
        assert!(
            paths.iter().any(|p| p == "crates/present/render/"),
            "{paths:?}"
        );
        assert!(paths.iter().any(|p| p == "samples/render/"), "{paths:?}");
        assert!(!paths.iter().any(|p| p == "crates/sim/ecs/"), "{paths:?}");
        // The profiles of the release build.
        assert!(paths.iter().any(|p| p == "Cargo.toml"), "{paths:?}");
    }

    #[test]
    fn slower_txt_is_there() {
        let text = include_str!("../../samples/render/slower.txt");
        assert!(
            text.lines()
                .all(|l| l.is_empty() || l.starts_with('#') || l.contains(" # "))
        );
    }
}
