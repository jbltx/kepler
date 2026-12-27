//! Runs the scenes of `gates/scenes` and compares the state hashes of every tick.
//!
//! Every platform must match the golden file. So two platforms that pass also match each other.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    thread,
};

use serde_json::{Value, json};

use crate::{
    Result,
    run::{command, output, read, show, show_command, target},
    tools::{hex_sha256, wasi_sdk},
};

const GOLDEN: &str = "gates/golden/hashes.json";
/// How many hashes the golden file holds per scene, to say where a difference starts.
const MARKS: usize = 10;

#[derive(Clone, Copy, Default)]
pub struct Options {
    native_only: bool,
    release: bool,
}

impl Options {
    pub fn parse(flags: &[&str]) -> Result<Self> {
        let mut options = Self::default();
        for flag in flags {
            match *flag {
                "--native" => options.native_only = true,
                "--release" => options.release = true,
                _ => return Err(format!("hash-compare has no option {flag}")),
            }
        }
        Ok(options)
    }
}

/// Runs one program per scene at the same time.
fn each_scene(
    scenes: &[String],
    program: &str,
    args: impl Fn(&str) -> Vec<String> + Sync,
) -> Result {
    let args = &args;
    thread::scope(|scope| {
        let runs: Vec<_> = scenes
            .iter()
            .map(|scene| {
                scope.spawn(move || {
                    let args = args(scene);
                    let args: Vec<&str> = args.iter().map(String::as_str).collect();
                    output(program, &args).map(|text| println!("{text}"))
                })
            })
            .collect();
        let results = runs.into_iter().map(|run| {
            run.join()
                .unwrap_or_else(|_| Err("a scene run died".into()))
        });
        let errors: Vec<String> = results.filter_map(Result::err).collect();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("\n"))
        }
    })
}

/// Runs every scene natively. Returns the folder with the results and their summary.
fn native(options: Options) -> Result<(PathBuf, Value)> {
    let target = target()?;
    let mut build = vec![
        "build",
        "-p",
        "kepler-scenes",
        "--bin",
        "kepler-scenes",
        "--locked",
    ];
    if options.release {
        build.push("--release");
    }
    show("cargo", &build)?;
    let folder = target.join("hash-compare");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let profile = if options.release { "release" } else { "debug" };
    let name = format!("kepler-scenes{}", std::env::consts::EXE_SUFFIX);
    let program = target.join(profile).join(name).display().to_string();
    let names = output(&program, &["names"])?;
    let names: Vec<String> = names.split(' ').map(str::to_owned).collect();
    each_scene(&names, &program, |scene| {
        vec![scene.into(), folder.display().to_string()]
    })?;

    let mut scenes = BTreeMap::new();
    for scene in names {
        let file = folder.join(format!("{scene}.hashes"));
        let bytes = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let (words, _) = bytes.as_chunks::<8>();
        let hashes: Vec<String> = words
            .iter()
            .map(|word| format!("{:016x}", u64::from_le_bytes(*word)))
            .collect();
        let step = (hashes.len() / MARKS).max(1);
        let marks: Vec<&String> = hashes.iter().skip(step - 1).step_by(step).collect();
        scenes.insert(
            scene,
            json!({ "ticks": hashes.len(), "marks": marks, "sha256": hex_sha256(&bytes) }),
        );
    }
    let math = output(&program, &["math"])?;
    Ok((folder, json!({ "math": math, "scenes": scenes })))
}

pub fn compare(options: Options) -> Result {
    let (folder, got) = native(options)?;
    let golden: Value = serde_json::from_str(&read(GOLDEN)?).map_err(|e| e.to_string())?;
    let differences = differences(&golden, &got);
    if !differences.is_empty() {
        return Err(format!(
            "{}\nIf this change should alter the simulation, run `cargo xtask golden` and say why in the PR.",
            differences.join("\n")
        ));
    }
    println!("native: equal to {GOLDEN}");
    if options.native_only {
        return Ok(());
    }

    let mut build = command(
        "cargo",
        &[
            "rustc",
            "-p",
            "kepler-scenes",
            "--lib",
            "--crate-type",
            "cdylib",
            "--target",
            "wasm32-unknown-unknown",
            "--locked",
        ],
    );
    if options.release {
        build.arg("--release");
    }
    build.env("WASI_SDK_PATH", wasi_sdk()?);
    show_command(&mut build)?;
    let profile = if options.release { "release" } else { "debug" };
    let module = target()?
        .join("wasm32-unknown-unknown")
        .join(profile)
        .join("kepler_scenes.wasm");
    let runner = "gates/scenes/wasm.mjs";
    let math = output("node", &[runner, &module.display().to_string(), "math"])?;
    same_math(&got["math"], &math)?;
    let scenes = got["scenes"].as_object().ok_or("no scenes")?;
    let names: Vec<String> = scenes.keys().cloned().collect();
    each_scene(&names, "node", |scene| {
        vec![
            runner.into(),
            module.display().to_string(),
            scene.into(),
            folder.display().to_string(),
        ]
    })?;
    println!("wasm32: equal to native");
    Ok(())
}

/// Covers functions that no scene calls.
fn same_math(native: &Value, wasm: &str) -> Result {
    if native == wasm {
        Ok(())
    } else {
        Err(format!(
            "kepler-math as wasm: digest {wasm}, but {native} natively"
        ))
    }
}

/// Says for each scene between which ticks the first difference is.
fn differences(golden: &Value, got: &Value) -> Vec<String> {
    let mut found = vec![];
    if golden["math"] != got["math"] {
        found.push("kepler-math gives other bits than the golden file".into());
    }
    let none = serde_json::Map::new();
    let scenes = |run: &Value| run["scenes"].as_object().unwrap_or(&none).clone();
    let names: BTreeSet<String> = [golden, got]
        .iter()
        .flat_map(|run| scenes(run).into_iter().map(|(name, _)| name))
        .collect();
    for scene in &names {
        let (want, got) = (&golden["scenes"][scene], &got["scenes"][scene]);
        if want == got {
            continue;
        }
        let empty = vec![];
        let marks = |v: &Value| v["marks"].as_array().unwrap_or(&empty).clone();
        let (a, b) = (marks(want), marks(got));
        let ticks = got["ticks"].as_u64().unwrap_or(0);
        if want["ticks"] != got["ticks"] || a.len() != b.len() {
            found.push(format!(
                "{scene}: the golden file has another number of ticks, or one of the two lacks it"
            ));
            continue;
        }
        let step = ticks / MARKS as u64;
        let first = a.iter().zip(&b).position(|(a, b)| a != b);
        found.push(match first {
            Some(i) => format!(
                "{scene}: the state differs from the golden file by tick {}",
                (i as u64 + 1) * step
            ),
            None => format!("{scene}: the state differs for a while and is equal again later"),
        });
    }
    found
}

pub fn write_golden() -> Result {
    let (_, got) = native(Options::default())?;
    let text = serde_json::to_string_pretty(&got).map_err(|e| e.to_string())?;
    std::fs::write(GOLDEN, text + "\n").map_err(|e| format!("{GOLDEN}: {e}"))?;
    println!("wrote {GOLDEN}. Say in the PR why it changed. The owner has to add `gate-change`.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn math_must_match_in_wasm() {
        let native = json!("00ff");
        assert!(same_math(&native, "00ff").is_ok());
        assert!(same_math(&native, "00fe").is_err());
        assert!(same_math(&native, "").is_err());
    }

    #[test]
    fn says_where_a_difference_starts() {
        let run = |marks: [&str; 3], sha: &str| {
            let scene = json!({ "ticks": 30, "marks": marks, "sha256": sha });
            json!({ "math": "1", "scenes": { "stack": scene, "ragdolls": 1, "characters": 1 } })
        };
        let golden = run(["a", "b", "c"], "x");
        assert!(differences(&golden, &golden).is_empty());
        let got = differences(&golden, &run(["a", "z", "z"], "y"));
        assert_eq!(
            got,
            ["stack: the state differs from the golden file by tick 6"]
        );
        let got = differences(&golden, &run(["a", "b", "c"], "y"));
        assert!(got[0].contains("equal again later"));
        assert_eq!(differences(&json!({}), &golden).len(), 4);
    }
}
