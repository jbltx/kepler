//! Benchmarks that fail a PR when the simulation gets slower.
//!
//! Each `crates/sim/*/benches/*.rs` is a program with functions named `bench_*`, which its `main`
//! calls once each. This runs the program under callgrind once per function, and counts the
//! instructions of that call alone, without the setup around it. The same build gives the same
//! count on every run, and on a busy shared machine too, unlike a time. More than 5 % above
//! `main`'s count fails, and names the benchmark.
//!
//! Callgrind is part of valgrind, which runs on Linux: a pinned version, see `tools::valgrind`.
//! Elsewhere the gate passes and says so, except in CI. The counts of another machine can differ a
//! little from CI's, which keeps the baseline.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
};

use proc_macro2::{TokenStream, TokenTree};
use serde_json::Value;

use crate::{
    Result,
    baselines::{Better, Gate, Tolerance, Values},
    rules::name,
    run::{command, read, target},
    tools,
};

pub const GATE: Gate = Gate {
    name: "benches",
    what: "instructions of a benchmark",
    unit: "",
    better: Better::Lower,
    // Room for what a compiler makes of nearly the same code, such as another inlining.
    tolerance: Tolerance::Percent(5.0),
    decimals: 0,
};

/// The folder whose benchmarks count.
const SIM: &str = "crates/sim/";

/// One `bench_*` function of a program.
#[derive(Debug, PartialEq)]
struct Bench {
    /// The crate and the function without `bench_`, such as `kepler-ecs/iterate`.
    key: String,
    program: String,
    /// The crate's folder, for `CARGO_MANIFEST_DIR`.
    folder: PathBuf,
    /// As callgrind names it, such as `ecs::bench_iterate`.
    function: String,
}

pub fn check() -> Result {
    let Some(valgrind) = valgrind()? else {
        return Ok(());
    };
    let benches = build()?;
    if benches.is_empty() {
        return Err(format!("no `bench_*` functions in {SIM}*/benches"));
    }
    unique(&benches)?;
    let folder = target()?.join("benches");
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let now = measure(&valgrind, &benches, &folder)?;
    let before = GATE.read()?;
    for (key, count) in &now {
        let change = before
            .get(key)
            .map(|b| format!("{:+7.2} %", (count - b) / b * 100.0))
            .unwrap_or_else(|| "    new".into());
        println!("{count:>14}  {change}  {key}");
    }
    GATE.check(&now).map_err(|e| {
        let out = folder.display();
        format!("{e}\n`callgrind_annotate {out}/<crate>.<benchmark>.out` shows where they go")
    })
}

/// Valgrind, if it runs here. In CI it must.
fn valgrind() -> Result<Option<String>> {
    if cfg!(target_os = "linux") {
        return tools::valgrind().map(|path| Some(path.display().to_string()));
    }
    if std::env::var_os("CI").is_some() {
        return Err("the benchmarks need valgrind, which runs on Linux".into());
    }
    println!("valgrind doesn't run here, so no benchmarks: CI runs them");
    Ok(None)
}

/// Builds the benchmarks as `cargo bench` does, and finds their functions.
fn build() -> Result<Vec<Bench>> {
    let args = [
        "bench",
        "--workspace",
        "--bench",
        "*",
        "--locked",
        "--no-run",
        "--message-format=json-render-diagnostics",
    ];
    let out = command("cargo", &args)
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("can't build the benchmarks: {e}"))?;
    if !out.status.success() {
        return Err("the benchmarks don't build".into());
    }
    let mut all = vec![];
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let Some(program) = Program::of(&message) {
            let source = read(&program.source)?;
            let benches = program.benches(&source);
            all.extend(benches.map_err(|e| format!("{}: {e}", program.source.display()))?);
        }
    }
    Ok(all)
}

/// A benchmark program of `crates/sim`, from a message of cargo.
struct Program {
    package: String,
    /// The target's name, as the program's own functions start.
    name: String,
    source: PathBuf,
    program: String,
    folder: PathBuf,
}

impl Program {
    fn of(message: &Value) -> Option<Self> {
        if message["reason"] != "compiler-artifact" {
            return None;
        }
        let target = &message["target"];
        let kinds = target["kind"].as_array()?;
        if !kinds.iter().any(|k| k == "bench") {
            return None;
        }
        let source = PathBuf::from(target["src_path"].as_str()?);
        let folder = Path::new(message["manifest_path"].as_str()?).parent()?;
        let root = std::env::current_dir().ok()?;
        folder.strip_prefix(root.join(SIM)).ok()?;
        // `path+file:///…/ecs#kepler-ecs@0.0.0`, or without the name if the folder has it.
        let id = message["package_id"].as_str()?;
        let after = id.rsplit_once('#').map_or(id, |(_, after)| after);
        let package = match after.split_once('@') {
            Some((name, _)) => name.to_owned(),
            None => folder.file_name()?.to_str()?.to_owned(),
        };
        Some(Self {
            package,
            name: target["name"].as_str()?.replace('-', "_"),
            source,
            program: message["executable"].as_str()?.to_owned(),
            folder: folder.to_owned(),
        })
    }

    fn benches(&self, source: &str) -> Result<Vec<Bench>> {
        let benches = functions(source)?.into_iter().map(|name| Bench {
            key: format!("{}/{name}", self.package),
            program: self.program.clone(),
            folder: self.folder.clone(),
            function: format!("{}::bench_{name}", self.name),
        });
        Ok(benches.collect())
    }
}

/// The names after `fn bench_` of the functions at the top of a source file, in their order. Not
/// in comments, strings or modules: callgrind names those otherwise, and `main` doesn't call them.
fn functions(source: &str) -> Result<Vec<String>> {
    let tokens: TokenStream = source.parse().map_err(|e| format!("not Rust: {e}"))?;
    let mut found = vec![];
    let mut after_fn = false;
    for token in tokens {
        let TokenTree::Ident(word) = token else {
            after_fn = false;
            continue;
        };
        let word = name(&word);
        if after_fn
            && let Some(bench) = word.strip_prefix("bench_")
            && !bench.is_empty()
        {
            found.push(bench.to_owned());
        }
        after_fn = word == "fn";
    }
    Ok(found)
}

/// Refuses two benchmarks with one key, such as two programs of a crate with the same function:
/// they would write to one count, and to one file of callgrind.
fn unique(benches: &[Bench]) -> Result {
    let mut seen = std::collections::BTreeMap::new();
    for bench in benches {
        if let Some(first) = seen.insert(&bench.key, &bench.program) {
            return Err(format!(
                "two benchmarks are `{}`, in {first} and {}. Rename one",
                bench.key, bench.program
            ));
        }
    }
    Ok(())
}

/// Counts each benchmark, a few at once.
fn measure(valgrind: &str, benches: &[Bench], folder: &Path) -> Result<Values> {
    let at_once = std::thread::available_parallelism().map_or(2, usize::from);
    let next = AtomicUsize::new(0);
    let results = Mutex::new(vec![]);
    std::thread::scope(|scope| {
        for _ in 0..at_once.min(benches.len()) {
            scope.spawn(|| {
                while let Some(bench) = benches.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let counted = count(valgrind, bench, folder).map(|n| (bench.key.clone(), n));
                    let mut all = results.lock().unwrap_or_else(PoisonError::into_inner);
                    all.push(counted);
                }
            });
        }
    });
    let results = results.into_inner().unwrap_or_else(PoisonError::into_inner);
    results.into_iter().collect()
}

/// The instructions of one call of the function, from callgrind.
fn count(valgrind: &str, bench: &Bench, folder: &Path) -> Result<f64> {
    let out = folder.join(format!("{}.out", bench.key.replace('/', ".")));
    let args = [
        "--tool=callgrind".into(),
        format!("--callgrind-out-file={}", out.display()),
        "--collect-atstart=no".into(),
        format!("--toggle-collect={}", bench.function),
        bench.program.clone(),
    ];
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    // Not in the crate's folder, as cargo would: valgrind leaves a core dump there after a crash.
    let run = command(valgrind, &args)
        .current_dir(folder)
        .env("CARGO_MANIFEST_DIR", &bench.folder)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("can't run valgrind: {e}"))?;
    let text = String::from_utf8_lossy(&run.stderr);
    if !run.status.success() {
        return Err(format!("{} failed:\n{text}", bench.key));
    }
    match collected(&text) {
        Some(0) | None => Err(format!(
            "{}: callgrind counted nothing in `{}`. Does `main` call it, and is it \
             `#[inline(never)]`?",
            bench.key, bench.function
        )),
        Some(n) => Ok(n as f64),
    }
}

/// The number in callgrind's line `==123== Collected : 330416`.
fn collected(stderr: &str) -> Option<u64> {
    stderr
        .lines()
        .find_map(|line| line.split_once("Collected :"))
        .and_then(|(_, n)| n.trim().parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_each_bench_function() {
        let source = "fn main() {}\n#[inline(never)]\nfn bench_iterate(w: &World) {}\n\
                      pub fn\n  bench_apply_effect() {}\nfn benchmark() {}\nfn bench_() {}\n\
                      fn r#bench_raw() {}";
        assert_eq!(
            functions(source).unwrap(),
            ["iterate", "apply_effect", "raw"]
        );
        // Words that only look like one, and functions that aren't at the top.
        let source = "// fn bench_old() {}\n/* fn bench_gone() */\nconst A: &str = \"fn bench_s\";\n\
                      mod m { fn bench_inner() {} }\nfn main() { fn bench_local() {} }";
        assert!(functions(source).unwrap().is_empty());
        assert!(functions("fn bench_a( {").is_err());
        let program = Program {
            package: "kepler-ecs".into(),
            name: "ecs".into(),
            source: "benches/ecs.rs".into(),
            program: "/t/ecs-123".into(),
            folder: "crates/sim/ecs".into(),
        };
        assert_eq!(
            program.benches("fn bench_iterate() {}").unwrap(),
            [Bench {
                key: "kepler-ecs/iterate".into(),
                program: "/t/ecs-123".into(),
                folder: "crates/sim/ecs".into(),
                function: "ecs::bench_iterate".into(),
            }]
        );
    }

    #[test]
    fn two_benchmarks_with_one_key_fail() {
        let bench = |key: &str, program: &str| Bench {
            key: key.into(),
            program: program.into(),
            folder: "crates/sim/ecs".into(),
            function: "x::bench_a".into(),
        };
        let a = bench("kepler-ecs/a", "/t/one-1");
        let b = bench("kepler-ecs/b", "/t/one-1");
        assert!(unique(&[a, b]).is_ok());
        let a = bench("kepler-ecs/a", "/t/one-1");
        let again = bench("kepler-ecs/a", "/t/two-2");
        let said = unique(&[a, again]).unwrap_err();
        assert!(
            said.contains("`kepler-ecs/a`, in /t/one-1 and /t/two-2"),
            "{said}"
        );
    }

    #[test]
    fn reads_what_callgrind_counted() {
        let stderr = "==177202== Events    : Ir\n==177202== Collected : 330416\n==177202== \n\
                      ==177202== I   refs:      330,416\n";
        assert_eq!(collected(stderr), Some(330_416));
        assert_eq!(collected("==1== I   refs: 5\n"), None);
    }

    #[test]
    fn only_benchmarks_of_sim_count() {
        let root = std::env::current_dir().unwrap();
        let message = |folder: &str, kind: &str, id: &str| {
            let folder = root.join(folder);
            serde_json::json!({
                "reason": "compiler-artifact",
                "package_id": id,
                "manifest_path": folder.join("Cargo.toml"),
                "target": { "kind": [kind], "name": "my-bench", "src_path": folder.join("benches/my-bench.rs") },
                "executable": "/t/my_bench-1",
            })
        };
        let ecs = Program::of(&message(
            "crates/sim/ecs",
            "bench",
            "path+file:///r/crates/sim/ecs#kepler-ecs@0.0.0",
        ))
        .unwrap();
        assert_eq!(
            (ecs.package.as_str(), ecs.name.as_str()),
            ("kepler-ecs", "my_bench")
        );
        let same = Program::of(&message(
            "crates/sim/ecs",
            "bench",
            "path+file:///r/crates/sim/ecs#0.0.0",
        ))
        .unwrap();
        assert_eq!(same.package, "ecs");
        assert!(Program::of(&message("crates/sim/ecs", "test", "x#a@1")).is_none());
        assert!(Program::of(&message("crates/present/ui", "bench", "x#a@1")).is_none());
    }
}
