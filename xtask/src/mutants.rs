//! Mutation testing of the simulation code that a change touches.
//!
//! `cargo-mutants` changes each touched line in small ways, such as `<` to `<=`, and runs the tests
//! of its crate. A test that still passes checks too little, so the gate fails with the mutation.
//! It has no baseline: the bar is already the strictest one, no mutant survives.
//!
//! Only lines in `crates/sim` count, and only those that differ from where the branch left `main`.
//! A large change has more mutants than a gate has time for. The gate then checks some from each
//! file, always the same ones. The nightly run checks a seventh of all, so each gets its turn once a
//! week.
//!
//! Both mutate the checkout itself, to reuse its build: a copy would build Jolt again.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    path::Path,
    process::{Child, ExitStatus},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime},
};

use crate::{
    Result,
    run::{bytes_in, command, output, read, show_command, target},
    tools::hex_sha256,
};

/// The version to install, in a folder of its own, if it isn't there yet.
const VERSION: &str = "27.1.0";

/// Mutants that change nothing a test could see, with the reason for each. It isn't in `gates/`:
/// the reviewer of a PR judges its entries, not the owner.
const EXCEPTIONS: &str = "crates/sim/equivalent-mutants.txt";

/// The code the gate mutates. In git's pathspecs, `*` also matches `/`.
const SIM: &str = "crates/sim/*.rs";

/// The same for cargo-mutants.
const SIM_GLOB: &str = "crates/sim/**";

/// This crate has no tests of its own. Those of the SDK and of the grader check it.
const SCRIPT: &str = "crates/sim/script/";
const SCRIPT_GLOB: &str = "crates/sim/script/**";
const SCRIPT_TESTS: [&str; 7] = [
    "--test-package=kepler-script",
    "--test-package=kepler-sdk",
    "--test-package=kepler-grader",
    "--features=wasm",
    // Without it, the limit comes from the crate's own tests, which take no time.
    "--timeout=120",
    "--file",
    SCRIPT_GLOB,
];

/// Set by CI: what the change is compared with, such as `HEAD^1`.
const BASE: &str = "KEPLER_DIFF_BASE";

/// All other crates. Each one's own tests check it.
const REST: [&str; 4] = ["--file", SIM_GLOB, "--exclude", SCRIPT_GLOB];

/// What cargo-mutants writes next to each change. In two parts, or this file would hold it too.
pub const MARK: &str = concat!("/* ~ changed by ", "cargo-mutants ~ */");

/// What to do about that mark.
pub const UNDO: &str = "`cargo xtask mutants` or the gate still tests this change, or was killed. \
    If nothing runs, look at it with `git diff` and undo it. `git restore <file>` undoes your own changes too";

/// How long the gate may mutate, in seconds on CI's machine. With a test that hangs, it takes about
/// two minutes.
const BUDGET: u32 = 100;

/// The nightly run checks one part of all mutants, and starts again after a week.
const PARTS: u64 = 7;

/// Seconds that one mutant takes there, to build and test. Counted, not measured during the run:
/// the same change must always get the same mutants.
fn cost(file: &str) -> u32 {
    match file.split('/').nth(2) {
        Some("math" | "spatial") => 4,
        Some("ecs") => 6,
        Some("script") => 25,
        _ => 12,
    }
}

/// One change to the code.
#[derive(Debug, PartialEq, Eq)]
struct Mutant<'a> {
    /// All of it, as cargo-mutants names it.
    name: &'a str,
    file: &'a str,
    /// Line and column, such as `147:15`.
    at: String,
    /// Such as `replace < with <= in check_contacts`.
    mutation: &'a str,
}

/// Lines from cargo-mutants' lists: `file:line:column: mutation`.
fn mutants(text: &str) -> Result<Vec<Mutant<'_>>> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let mut parts = line.splitn(4, ':');
            let (Some(file), Some(row), Some(column), Some(mutation)) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                return Err(format!("cargo-mutants wrote a line we can't read: {line}"));
            };
            Ok(Mutant {
                name: line,
                file,
                at: format!("{row}:{column}"),
                mutation: mutation.trim(),
            })
        })
        .collect()
}

/// The exceptions, as file and mutation. Lines move, so an exception doesn't name one.
fn exceptions(text: &str) -> Result<Vec<(&str, &str)>> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|line| {
            let wrong = |what: &str| format!("{EXCEPTIONS}: {what}: {line}");
            let (what, why) = line.split_once(" # ").ok_or_else(|| wrong("no reason"))?;
            if why.trim().is_empty() {
                return Err(wrong("no reason"));
            }
            let (file, mutation) = what
                .trim()
                .split_once(' ')
                .ok_or_else(|| wrong("no mutation"))?;
            Ok((file, mutation.trim()))
        })
        .collect()
}

/// Fails with each mutant that survived and isn't an exception.
fn judge(missed: &[Mutant], exceptions: &[(&str, &str)]) -> Result {
    let survived: Vec<String> = missed
        .iter()
        .filter(|m| !exceptions.contains(&(m.file, m.mutation)))
        .map(|m| format!("{}:{}: {}", m.file, m.at, m.mutation))
        .collect();
    if survived.is_empty() {
        return Ok(());
    }
    Err(format!(
        "no test failed with these changes, so the tests check too little:\n  {}\n\
         Add a test that fails with each one. If one changes nothing that a test could see, add it \
         to {EXCEPTIONS} with the reason.",
        survived.join("\n  ")
    ))
}

/// Fails with each exception whose file has no such mutant any more.
fn stale(all: &[Mutant], exceptions: &[(&str, &str)]) -> Result {
    let all: BTreeSet<_> = all.iter().map(|m| (m.file, m.mutation)).collect();
    let gone: Vec<String> = exceptions
        .iter()
        .filter(|e| !all.contains(e))
        .map(|(file, mutation)| format!("{file} {mutation}"))
        .collect();
    if gone.is_empty() {
        return Ok(());
    }
    Err(format!(
        "{EXCEPTIONS}: no such mutant any more, so remove:\n  {}",
        gone.join("\n  ")
    ))
}

/// cargo-mutants 27.1.0 applies no `--re` to these, so it tests each one in the diff.
fn is_forced(mutant: &Mutant) -> bool {
    mutant.mutation.starts_with("delete field ")
}

/// The mutants that fit the budget: at least one from each file, then more from each in turn, spread
/// over the file.
fn select<'a, 'b>(all: &'b [Mutant<'a>]) -> Vec<&'b Mutant<'a>> {
    let (forced, free): (Vec<&Mutant>, Vec<&Mutant>) = all.iter().partition(|m| is_forced(m));
    let mut files: BTreeMap<&str, Vec<&Mutant>> = BTreeMap::new();
    for mutant in free {
        files.entry(mutant.file).or_default().push(mutant);
    }
    // The tests of each crate also run once without a change.
    let crates: BTreeMap<_, _> = all
        .iter()
        .map(|m| (m.file.split('/').nth(2), cost(m.file)))
        .collect();
    let mut spent: u32 = crates.values().sum();
    spent += forced.iter().map(|m| cost(m.file)).sum::<u32>();
    let mut counts: BTreeMap<&str, usize> = files.keys().map(|file| (*file, 1)).collect();
    spent += files.keys().map(|file| cost(file)).sum::<u32>();
    loop {
        let before = spent;
        for (file, mutants) in &files {
            let count = counts.entry(file).or_default();
            if *count < mutants.len() && spent + cost(file) <= BUDGET {
                *count += 1;
                spent += cost(file);
            }
        }
        if spent == before {
            break;
        }
    }
    let chosen = files.iter().flat_map(|(file, mutants)| {
        let count = counts[file];
        // From the middle of each part: a file often starts with what only prints.
        (0..count).map(move |i| mutants[(2 * i + 1) * mutants.len() / (2 * count)])
    });
    forced.into_iter().chain(chosen).collect()
}

/// A regular expression that matches only this name.
fn exactly(name: &str) -> String {
    let mut pattern = String::from("^");
    for c in name.chars() {
        if r"\.+*?()|[]{}^$".contains(c) {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern + "$"
}

/// Where the change starts: what CI says, or where this branch left `main`.
pub fn base() -> Result<String> {
    if let Ok(base) = std::env::var(BASE) {
        return output(
            "git",
            &["rev-parse", "--verify", &format!("{base}^{{commit}}")],
        );
    }
    output("git", &["merge-base", "HEAD", "origin/main"]).map_err(|e| {
        format!("can't find where this branch left `main`: run `git fetch origin main`, or set {BASE}\n{e}")
    })
}

/// The program, installed in the shared cache the first time.
pub fn program() -> Result<String> {
    let root = crate::tools::cache()?.join(format!("cargo-mutants-{VERSION}"));
    let program = root
        .join("bin")
        .join(format!("cargo-mutants{}", std::env::consts::EXE_SUFFIX));
    if !program.exists() {
        let root_arg = root.display().to_string();
        let crate_arg = format!("cargo-mutants@{VERSION}");
        let install = [
            "install", "--locked", "--quiet", "--root", &root_arg, &crate_arg,
        ];
        show_command(&mut command("cargo", &install))?;
    }
    Ok(program.display().to_string())
}

/// The change since `base`, with the bytes as git prints them: cargo-mutants counts the lines, also
/// a blank one at the end. It compares the working tree, so that a gate before a commit sees the
/// change too.
fn change(folder: &Path, base: &str) -> Result<Vec<u8>> {
    let args = [
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--no-renames",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--diff-filter=AM",
        base,
        "--",
        SIM,
    ];
    bytes_in(folder, "git", &args)
}

/// Runs one thing at a time in a folder, also if other checkouts share it.
fn alone<T>(folder: &Path, work: impl FnOnce() -> Result<T>) -> Result<T> {
    let problem = |e: std::io::Error| format!("{}: {e}", folder.display());
    std::fs::create_dir_all(folder).map_err(problem)?;
    let lock = File::create(folder.join("lock")).map_err(problem)?;
    if lock.try_lock().is_err() {
        println!("waits for another run in {}", folder.display());
        lock.lock().map_err(problem)?;
    }
    // It's free again when the file closes, also if somebody kills this program.
    work()
}

/// The names of the mutants that these arguments choose, one per line.
fn list(program: &str, args: &[&str]) -> Result<String> {
    let mut all = vec!["mutants", "--no-config", "--list", "--colors=never"];
    all.extend(args);
    output(program, &all)
}

/// Waits for a program. If somebody stops this one first, it stops that one too and lets it finish:
/// cargo-mutants then restores the file it changed.
fn wait(child: &mut Child, stop: &AtomicBool) -> Result<ExitStatus> {
    let mut told = false;
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return if told {
                Err("stopped".into())
            } else {
                Ok(status)
            };
        }
        if stop.load(Ordering::Relaxed) && !told {
            told = true;
            output("kill", &["-TERM", &child.id().to_string()])?;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Set once somebody asks this program to stop.
#[cfg(unix)]
fn stop_flag() -> Result<Arc<AtomicBool>> {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    let stop = Arc::new(AtomicBool::new(false));
    for signal in [SIGHUP, SIGINT, SIGTERM] {
        signal_hook::flag::register(signal, Arc::clone(&stop)).map_err(|e| e.to_string())?;
    }
    Ok(stop)
}

/// There, Ctrl-C reaches cargo-mutants itself.
#[cfg(not(unix))]
fn stop_flag() -> Result<Arc<AtomicBool>> {
    Ok(Arc::default())
}

/// Tests the mutants that `which` chooses, and returns the names of those that no test caught.
fn run(program: &str, folder: &Path, which: &[&str]) -> Result<String> {
    // Counted before and after: none may get lost.
    let expected = list(program, which)?.lines().count();
    if expected == 0 {
        return Ok(String::new());
    }
    let folder_arg = folder.display().to_string();
    let mut mutants = command(
        program,
        &["mutants", "--no-config", "--output", &folder_arg],
    );
    mutants.arg("--in-place").args(which);
    println!("$ cargo mutants --in-place # {expected} mutants");
    // Before the start, so that no signal gets lost.
    let stop = stop_flag()?;
    let mut child = mutants
        .spawn()
        .map_err(|e| format!("can't run cargo-mutants: {e}"))?;
    let status = wait(&mut child, &stop)?;
    // 2 is a missed mutant and 3 a timeout, which a test caught by never ending.
    if !matches!(status.code(), Some(0 | 2 | 3)) {
        return Err(format!("cargo-mutants failed: {status}"));
    }
    let out = folder.join("mutants.out");
    let mut tested = 0;
    for name in ["caught.txt", "missed.txt", "timeout.txt", "unviable.txt"] {
        tested += read(out.join(name))?.lines().count();
    }
    if tested != expected {
        return Err(format!(
            "cargo-mutants tested {tested} mutants, not {expected}"
        ));
    }
    read(out.join("missed.txt"))
}

/// Tests these mutants, each with the tests of its crate, and returns the names of those that no
/// test caught.
fn run_each(program: &str, folder: &Path, which: &[&str], all: &[&Mutant]) -> Result<String> {
    let (script, rest): (Vec<&Mutant>, Vec<&Mutant>) =
        all.iter().partition(|m| m.file.starts_with(SCRIPT));
    // A test that hangs costs up to twice what the tests take.
    let rest_tests = [&REST[..], &["--timeout-multiplier=2"]].concat();
    let mut missed = String::new();
    for (group, tests) in [(rest, &rest_tests[..]), (script, &SCRIPT_TESTS)] {
        if group.is_empty() {
            continue;
        }
        let names: Vec<String> = group.iter().map(|m| exactly(m.name)).collect();
        let mut which = [tests, which].concat();
        which.extend(names.iter().flat_map(|name| ["--re", name]));
        let found = list(program, &which)?;
        if let Some(lost) = group.iter().find(|m| !found.lines().any(|l| l == m.name)) {
            return Err(format!("cargo-mutants doesn't find {}", lost.name));
        }
        missed += &run(program, folder, &which)?;
    }
    Ok(missed)
}

/// Mutates changed lines of `crates/sim` and fails if a test misses one.
pub fn check() -> Result {
    // A broken file fails even when there is nothing to mutate.
    let allowed = read(EXCEPTIONS)?;
    let allowed = exceptions(&allowed)?;

    let base = base()?;
    let diff = change(Path::new("."), &base)?;
    if diff.is_empty() {
        println!("no simulation code changed since {base}");
        return Ok(());
    }
    if String::from_utf8_lossy(&diff).contains(MARK) {
        return Err(format!(
            "the change since {base} has a mutation in it. {UNDO}"
        ));
    }
    let program = program()?;
    let folder = target()?.join("mutants");
    alone(&folder, || {
        let file = folder.join("change.diff");
        std::fs::write(&file, &diff).map_err(|e| format!("{}: {e}", file.display()))?;
        let file = file.display().to_string();
        let changed = list(&program, &["--file", SIM_GLOB, "--in-diff", &file])?;
        let mut changed = mutants(&changed)?;
        // No test catches these, so don't spend time on them.
        changed.retain(|m| !allowed.contains(&(m.file, m.mutation)));
        let selected = select(&changed);
        let left = changed.len() - selected.len();
        println!("{} of {} mutants", selected.len(), changed.len());
        if left > 0 {
            println!(
                "{left} mutants left out to save time: the nightly runs check each one within a week"
            );
        }

        let missed = run_each(&program, &folder, &["--in-diff", &file], &selected)?;
        judge(&mutants(&missed)?, &allowed)
    })
}

/// The part whose turn it is on a day, counted from 1970 in UTC.
fn part_on(time: SystemTime) -> Result<u64> {
    let since = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|e| e.to_string())?;
    Ok(since.as_secs() / (24 * 60 * 60) % PARTS)
}

/// The part that a mutant is in. It depends on nothing that another change moves, such as its line
/// or its place in the list, or a mutant could miss its turn. A hash also spreads each crate evenly.
fn part_of(mutant: &Mutant) -> u64 {
    let hash = hex_sha256(format!("{} {}", mutant.file, mutant.mutation).as_bytes());
    hash.bytes()
        .fold(0, |rest, digit| (rest * 16 + u64::from(digit)) % PARTS)
}

/// Mutates one part of all of `crates/sim`, and fails if a test misses a mutant. `part` is a number
/// or `today`. It uses the checkout too: each copy would build all dependencies, and CI's machine has
/// little disk.
pub fn check_part(part: &str) -> Result {
    let part = match part {
        "today" => part_on(SystemTime::now())?,
        part => part
            .parse()
            .ok()
            .filter(|part| *part < PARTS)
            .ok_or_else(|| format!("no part {part}: say `today`, or 0 to {}", PARTS - 1))?,
    };
    let allowed = read(EXCEPTIONS)?;
    let allowed = exceptions(&allowed)?;
    let program = program()?;
    let all = list(&program, &["--file", SIM_GLOB])?;
    let all = mutants(&all)?;
    // All exceptions each time, because it takes no time.
    stale(&all, &allowed)?;
    let chosen: Vec<&Mutant> = all
        .iter()
        .filter(|m| part_of(m) == part && !allowed.contains(&(m.file, m.mutation)))
        .collect();
    println!(
        "part {part} of 0 to {}: {} of {} mutants. `cargo xtask mutants --part {part}` runs it again",
        PARTS - 1,
        chosen.len(),
        all.len()
    );
    let folder = target()?.join("mutants");
    alone(&folder, || {
        let missed = run_each(&program, &folder, &[], &chosen)?;
        judge(&mutants(&missed)?, &allowed)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHYSICS: &str = "crates/sim/physics/src/jolt/state.rs";

    #[test]
    fn reads_the_lists_of_cargo_mutants() {
        let text = format!(
            "{PHYSICS}:147:15: replace < with <= in check_contacts\n\
             crates/sim/spatial/src/lib.rs:228:9: replace <impl Part for Regions>::take_touched -> bool with true\n"
        );
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            mutants(&text).unwrap(),
            [
                Mutant {
                    name: lines[0],
                    file: PHYSICS,
                    at: "147:15".into(),
                    mutation: "replace < with <= in check_contacts",
                },
                Mutant {
                    name: lines[1],
                    file: "crates/sim/spatial/src/lib.rs",
                    at: "228:9".into(),
                    mutation: "replace <impl Part for Regions>::take_touched -> bool with true",
                },
            ]
        );
        assert_eq!(mutants("").unwrap(), []);
        assert!(mutants("crates/sim/a.rs: replace").is_err());
    }

    #[test]
    fn each_exception_has_a_reason() {
        let text = format!(
            "# A comment.\n\n{PHYSICS} replace < with <= in check_contacts # Both find the same contact.\n"
        );
        assert_eq!(
            exceptions(&text).unwrap(),
            [(PHYSICS, "replace < with <= in check_contacts")]
        );
        for line in [
            format!("{PHYSICS} replace < with <= in check_contacts"),
            format!("{PHYSICS} replace < with <= in check_contacts # "),
            format!("{PHYSICS} # Why."),
        ] {
            assert!(exceptions(&line).is_err(), "{line}");
        }
    }

    #[test]
    fn notices_an_exception_without_a_mutant() {
        let text = format!("{PHYSICS}:147:15: replace < with <= in check_contacts\n");
        let all = mutants(&text).unwrap();
        let here = (PHYSICS, "replace < with <= in check_contacts");
        assert_eq!(stale(&all, &[here]), Ok(()));
        let why = stale(&all, &[here, ("crates/sim/ecs/src/lib.rs", here.1)]).unwrap_err();
        assert!(why.contains("ecs") && !why.contains(PHYSICS), "{why}");
    }

    /// Mutants of a file, one per line.
    fn names(file: &str, count: usize) -> String {
        (1..=count)
            .map(|line| format!("{file}:{line}:5: replace + with -\n"))
            .collect()
    }

    #[test]
    fn a_small_change_gets_all_its_mutants() {
        let text = names("crates/sim/math/src/vector.rs", 15);
        assert_eq!(select(&mutants(&text).unwrap()).len(), 15);
    }

    #[test]
    fn a_large_change_gets_mutants_from_all_its_files() {
        let files = [
            (PHYSICS, 80),
            ("crates/sim/physics/src/lib.rs", 1),
            ("crates/sim/math/src/vector.rs", 40),
        ];
        let text: String = files.iter().map(|(file, n)| names(file, *n)).collect();
        let all = mutants(&text).unwrap();
        let selected = select(&all);
        let time: u32 = selected.iter().map(|m| cost(m.file)).sum();
        assert!(time <= BUDGET && time > BUDGET / 2, "{time}");
        for (file, count) in files {
            let lines: Vec<usize> = selected
                .iter()
                .filter(|m| m.file == file)
                .map(|m| m.at.split(':').next().unwrap().parse().unwrap())
                .collect();
            assert!(!lines.is_empty(), "{file}");
            // From all over the file, and none twice.
            assert!(lines.is_sorted_by(|a, b| a < b), "{lines:?}");
            assert!(
                count == 1 || lines[lines.len() - 1] > count / 2,
                "{lines:?}"
            );
        }
        // However many files there are.
        let many: String = (0..50)
            .map(|i| names(&format!("{PHYSICS}{i}"), 2))
            .collect();
        assert_eq!(select(&mutants(&many).unwrap()).len(), 50);
    }

    #[test]
    fn a_field_uses_the_budget_of_other_mutants() {
        let fields: String = (1..=9)
            .map(|line| format!("{PHYSICS}:{line}:5: delete field a from struct A expression\n"))
            .collect();
        let text = fields + &names(PHYSICS, 40);
        let all = mutants(&text).unwrap();
        let (fields, rest): (Vec<_>, Vec<_>) = select(&all).into_iter().partition(|m| is_forced(m));
        assert_eq!((fields.len(), rest.len()), (9, 1));
    }

    #[test]
    fn each_part_has_its_day() {
        let day = |day: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(day * 24 * 60 * 60);
        let week: Vec<u64> = (20_000..20_007).map(|d| part_on(day(d)).unwrap()).collect();
        assert_eq!(week.iter().collect::<BTreeSet<_>>().len(), 7);
        assert_eq!(part_on(day(20_007)), part_on(day(20_000)));
        let evening = day(20_001) - Duration::from_secs(1);
        assert_eq!(part_on(evening), part_on(day(20_000)));
    }

    #[test]
    fn a_crate_is_spread_over_the_parts() {
        let text: String = (0..700)
            .map(|i| format!("{PHYSICS}:{i}:5: replace f{i} with ()\n"))
            .collect();
        let mut counts = [0; PARTS as usize];
        for mutant in mutants(&text).unwrap() {
            counts[part_of(&mutant) as usize] += 1;
        }
        assert!(counts.iter().all(|n| (70..=130).contains(n)), "{counts:?}");
    }

    #[test]
    fn a_mutant_stays_in_its_part_when_its_line_moves() {
        let text = format!("{PHYSICS}:1:5: replace f with ()\n{PHYSICS}:90:9: replace f with ()\n");
        let both = mutants(&text).unwrap();
        assert_eq!(part_of(&both[0]), part_of(&both[1]));
    }

    #[test]
    fn a_pattern_has_no_special_characters() {
        let name = r"a.rs:1:2: replace <A as B>::f -> [u8; 2] with (x^y)|{*$} + \?";
        let pattern =
            r"^a\.rs:1:2: replace <A as B>::f -> \[u8; 2\] with \(x\^y\)\|\{\*\$\} \+ \\\?$";
        assert_eq!(exactly(name), pattern);
    }

    /// An empty folder for one test.
    fn folder(name: &str) -> std::path::PathBuf {
        let folder = std::env::temp_dir().join(format!("kepler-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn a_change_keeps_a_blank_line_at_its_end() {
        let root = folder("change");
        let file = root.join("crates/sim/a.rs");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let git = |args: &[&str]| bytes_in(&root, "git", args).unwrap();
        git(&["init", "--quiet"]);
        std::fs::write(&file, "one\ntwo\nthree\n\nfive\n").unwrap();
        git(&["add", "."]);
        let who = ["-c", "user.name=a", "-c", "user.email=a@example.com"];
        let commit = ["-c", "commit.gpgsign=false", "commit", "--quiet", "-m", "a"];
        git(&[&who[..], &commit].concat());
        std::fs::write(&file, "ONE\ntwo\nthree\n\nfive\n").unwrap();
        let diff = String::from_utf8(change(&root, "HEAD").unwrap()).unwrap();
        let hunk = "@@ -1,4 +1,4 @@\n-one\n+ONE\n two\n three\n \n";
        assert!(diff.ends_with(hunk), "{diff:?}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn two_runs_in_one_folder_take_turns() {
        let folder = folder("alone");
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let first = || {
                scope.spawn(|| {
                    let second = || {
                        assert!(done.load(Ordering::SeqCst));
                        Ok(())
                    };
                    alone(&folder, second).unwrap();
                });
                // The second one can't have it now, however late it asks.
                let lock = File::open(folder.join("lock")).unwrap();
                assert!(lock.try_lock().is_err());
                done.store(true, Ordering::SeqCst);
                Ok(())
            };
            alone(&folder, first).unwrap();
        });
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_stop_lets_the_program_clean_up() {
        use std::io::{BufRead, BufReader};
        let folder = folder("stop");
        let file = folder.join("source");
        std::fs::write(&file, "mutated").unwrap();
        let script = "trap 'sleep 0.2; echo restored > \"$0\"; exit 1' TERM
            echo ready; while :; do sleep 0.05; done";
        let mut child = command("sh", &["-c", script, &file.display().to_string()])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        out.read_line(&mut line).unwrap();
        assert!(wait(&mut child, &AtomicBool::new(true)).is_err());
        assert_eq!(read(&file).unwrap(), "restored\n");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_surviving_mutant_fails_with_its_place() {
        let text = format!(
            "{PHYSICS}:147:15: replace < with <= in check_contacts\n\
             {PHYSICS}:161:23: replace += with *= in check_contacts\n"
        );
        let missed = mutants(&text).unwrap();
        let why = judge(&missed, &[]).unwrap_err();
        assert!(
            why.contains(&format!(
                "{PHYSICS}:147:15: replace < with <= in check_contacts"
            )),
            "{why}"
        );
        assert!(
            why.contains(&format!("{PHYSICS}:161:23: replace += with *=")),
            "{why}"
        );

        let allowed = [
            (PHYSICS, "replace < with <= in check_contacts"),
            (PHYSICS, "replace += with *= in check_contacts"),
        ];
        assert_eq!(judge(&missed, &allowed), Ok(()));
        // An exception counts only for its own file.
        let elsewhere = [("crates/sim/ecs/src/lib.rs", allowed[0].1), allowed[1]];
        let why = judge(&missed, &elsewhere).unwrap_err();
        assert!(why.contains(":147:") && !why.contains(":161:"), "{why}");
    }
}
