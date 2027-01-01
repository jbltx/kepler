//! `kepler play <project>` runs any project through the runtime, and `kepler replay` checks the
//! run. The project in `tests/projects/still` names no game.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU32, Ordering::SeqCst},
};

use serde_json::{Value, json};

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "project-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, SeqCst)
        );
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }

    fn write(&self, file: &str, value: &Value) -> String {
        let path = self.0.join(file);
        fs::write(&path, value.to_string()).unwrap();
        path.to_str().unwrap().to_owned()
    }

    fn path(&self, file: &str) -> String {
        self.0.join(file).to_str().unwrap().to_owned()
    }

    /// A copy of the neutral project, with `name` in its project.toml.
    fn project(&self, name: &str) -> String {
        let to = self.0.join(name);
        copy(&still(), &to);
        let toml = to.join("project.toml");
        let text = fs::read_to_string(&toml).unwrap();
        let text = text.replace("name = \"still-field\"", &format!("name = \"{name}\""));
        fs::write(&toml, text).unwrap();
        to.to_str().unwrap().to_owned()
    }
}

fn still() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/projects/still")
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Exit code, standard output and standard error.
fn kepler(args: &[&str]) -> (i32, String, String) {
    let Output {
        status,
        stdout,
        stderr,
    } = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(args)
        .output()
        .unwrap();
    (
        status.code().unwrap(),
        String::from_utf8(stdout).unwrap(),
        String::from_utf8(stderr).unwrap(),
    )
}

fn playtest(action: &str) -> Value {
    json!({
        "seed": "0000000000000003",
        "steps": [
            {"set": {action: 1}},
            {"advance": 0.5},
            {"observe": "pushed"},
            {"set": {action: 0}},
            {"advance": 1.0},
        ]
    })
}

#[test]
fn a_project_plays_and_its_replay_checks() {
    let folder = Folder::new();
    let script = folder.write("push.json", &playtest("Push"));
    let out = folder.path("push.replay");
    let project = still();
    let project = project.to_str().unwrap();

    let (code, stdout, stderr) = kepler(&["play", project, "--script", &script, "--out", &out]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("@30 pushed"), "{stdout}");
    assert!(stdout.contains("recorded 90 ticks"), "{stdout}");

    let (code, stdout, stderr) = kepler(&["replay", "check", &out, "--project", project]);
    assert_eq!(code, 0, "{stdout}{stderr}");
}

#[test]
fn a_replay_of_one_project_does_not_check_with_another() {
    let folder = Folder::new();
    let script = folder.write("push.json", &playtest("Push"));
    let out = folder.path("push.replay");
    let project = still();
    let (code, _, stderr) = kepler(&[
        "play",
        project.to_str().unwrap(),
        "--script",
        &script,
        "--out",
        &out,
    ]);
    assert_eq!(code, 0, "{stderr}");

    let other = folder.project("other-field");
    let (code, stdout, stderr) = kepler(&["replay", "check", &out, "--project", &other]);
    assert_ne!(code, 0, "{stdout}{stderr}");
}

#[test]
fn an_action_that_the_project_lacks_fails_at_its_step() {
    let folder = Folder::new();
    let script = folder.write("typo.json", &playtest("Psuh"));
    let out = folder.path("typo.replay");
    let project = still();
    let (code, _, stderr) = kepler(&[
        "play",
        project.to_str().unwrap(),
        "--script",
        &script,
        "--out",
        &out,
    ]);
    assert_eq!(code, 2, "{stderr}");
    assert!(
        stderr.contains("step 2") && stderr.contains("Psuh"),
        "{stderr}"
    );
    assert!(!Path::new(&out).exists());
}

#[test]
fn a_project_brings_its_own_documents() {
    let folder = Folder::new();
    let script = folder.write("push.json", &playtest("Push"));
    let project = still();
    let (code, _, stderr) = kepler(&[
        "play",
        project.to_str().unwrap(),
        "--script",
        &script,
        "--documents",
        project.to_str().unwrap(),
    ]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("leave out --documents"), "{stderr}");
}
