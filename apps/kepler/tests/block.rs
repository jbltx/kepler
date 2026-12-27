//! `kepler block`, with the real program.

mod support;

use std::{
    fs,
    process::{Command, Stdio},
};

use serde_json::json;
use support::Project;

const LAVA: &str = r#"
name = "lava"
version = "1.0.0"
about = "Hot \"ground\"."
license = "MIT"
adds = ["entities/heat.yaml"]

[[insert]]
into = "controller"
list = "ownedTags"
value = "Zone.Hot"
"#;
const HEAT: &str = "kind: TagRegistry\ntags:\n  - tag: Zone.Hot\n    description: Hot\n";

/// A game with two controllers, and a registry with one block next to its documents.
fn project() -> Project {
    let controller = |name| json!({ "kind": "GameplayController", "name": name, "attributeSets": [{ "name": "Vitals" }] });
    let vitals = json!({
        "kind": "AttributeSet", "name": "Vitals",
        "attributes": [{ "name": "Health", "defaultBaseValue": 100 }],
    });
    let project = Project::new(&[
        ("entities/vitals.json", vitals),
        ("entities/hero.json", controller("Hero")),
        ("entities/rat.json", controller("Rat")),
    ]);
    fs::create_dir_all(project.root.join("registry/lava/entities")).unwrap();
    write(&project, "registry/lava/block.toml", LAVA);
    write(&project, "registry/lava/KB.md", "# Lava\n");
    write(&project, "registry/lava/entities/heat.yaml", HEAT);
    project
}

fn write(project: &Project, file: &str, text: &str) {
    fs::write(project.root.join(file), text).unwrap();
}

/// The exit code, what it printed and what it complained about.
fn block(project: &Project, args: &[&str]) -> (i32, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kepler"));
    command.arg("block").args(args).current_dir(&project.root);
    let output = command.stdin(Stdio::null()).output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    let code = output.status.code().unwrap();
    (code, text(output.stdout), text(output.stderr))
}

fn ok(project: &Project, args: &[&str]) -> String {
    let (code, out, err) = block(project, args);
    assert_eq!((code, &err[..]), (0, ""), "{args:?}");
    out
}

const ADD: [&str; 6] = ["add", "lava", "--from", "registry", "--controller", "Hero"];

#[test]
fn it_adds_lists_and_updates() {
    let project = project();
    assert_eq!(ok(&project, &["list"]), "the game has no blocks\n");
    let line = "lava 1.0.0  \"Hot \\\"ground\\\".\"\n";
    assert_eq!(ok(&project, &["list", "--from", "registry"]), line);
    let out = ok(&project, &ADD);
    let expected = format!(
        "added {line}  writes entities/heat.yaml\n  changes entities/hero.json#/ownedTags: \
         [\"Zone.Hot\"]\nRead blocks/lava/KB.md: "
    );
    assert!(out.starts_with(&expected), "{out}");
    assert_eq!(
        project.json("entities/hero.json")["ownedTags"],
        json!(["Zone.Hot"])
    );
    let line = format!("{line}  from \"registry\"\n");
    assert_eq!(ok(&project, &["list"]), line);
    assert_eq!(
        ok(&project, &["update", "lava"]),
        "lava 1.0.0 is already the newest\n"
    );

    // The game and the block change other lines, and then the same one.
    let mine = HEAT.replace("kind", "# Mine\nkind");
    write(&project, "entities/heat.yaml", &mine);
    let next = |version: &str, text: &str| {
        write(
            &project,
            "registry/lava/block.toml",
            &LAVA.replace("1.0.0", version),
        );
        write(&project, "registry/lava/entities/heat.yaml", text);
    };
    next(
        "1.1.0",
        &HEAT.replace("description: Hot", "description: Very hot"),
    );
    assert_eq!(
        ok(&project, &["update", "lava"]),
        "updated lava from 1.0.0 to 1.1.0\n  writes entities/heat.yaml\n  keeps your changes in \
         entities/heat.yaml\n"
    );
    let both = mine.replace("description: Hot", "description: Very hot");
    assert_eq!(project.text("entities/heat.yaml"), both);

    next("1.2.0", &both.replace("# Mine", "# \u{1b}[2JTheirs"));
    let (code, out, _) = block(&project, &["update", "lava"]);
    assert_eq!(code, 1, "{out}");
    let place = "entities/heat.yaml, line 1\n    mine: \"# Mine\\n";
    assert!(
        out.contains(place) && out.contains("\\u{1b}[2JTheirs"),
        "{out}"
    );
    assert_eq!(project.text("entities/heat.yaml"), both);
    let out = ok(
        &project,
        &["update", "lava", "--mine", "entities/heat.yaml"],
    );
    assert!(
        out.starts_with("updated lava from 1.1.0 to 1.2.0\n"),
        "{out}"
    );
    assert_eq!(project.text("entities/heat.yaml"), both);
}

#[test]
fn it_refuses_and_changes_nothing() {
    let project = project();
    let hero = project.text("entities/hero.json");
    let (code, out, err) = block(&project, &ADD[..4]);
    assert_eq!((code, &out[..]), (1, ""));
    assert_eq!(
        err,
        "insert[0]: which controller gets it? The game has: Hero, Rat\n"
    );
    // A text of the block can't steer the terminal.
    write(&project, "registry/lava/\u{1b}[2J", "");
    let (code, _, err) = block(&project, &ADD);
    assert_eq!(code, 1);
    assert!(
        !err.contains('\u{1b}') && err.contains("isn't in `adds`"),
        "{err}"
    );
    let out = ok(&project, &["list", "--from", "registry"]);
    assert!(out.starts_with("lava can't be used: "), "{out}");

    assert_eq!(project.text("entities/hero.json"), hero);
    assert!(!project.root.join("blocks").exists());
    let (code, _, err) = block(&project, &["update", "lava"]);
    assert_eq!((code, &err[..]), (1, "the game has no `lava`\n"));
}

#[cfg(unix)]
#[test]
fn a_change_during_the_download_counts() {
    use std::os::unix::fs::PermissionsExt;
    let project = project();
    // In place of `git`: it takes the folder, and somebody edits the game meanwhile.
    let git = "#!/bin/sh
case \"$*\" in *rev-parse*) echo abc; exit;; esac
for to; do :; done
cp -R registry \"$to\"
echo '# Mine' >> entities/heat.yaml
";
    fs::create_dir(project.root.join("bin")).unwrap();
    write(&project, "bin/git", git);
    let program = project.root.join("bin/git");
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        project.root.join("bin").display(),
        std::env::var("PATH").unwrap()
    );
    ok(&project, &ADD);
    write(
        &project,
        "registry/lava/block.toml",
        &LAVA.replace("1.0.0", "1.1.0"),
    );
    let next = HEAT.replace("kind", "# Theirs\nkind");
    write(&project, "registry/lava/entities/heat.yaml", &next);
    let output = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(["block", "update", "lava"])
        .args(["--from", "https://example.invalid/blocks"])
        .current_dir(&project.root)
        .env("PATH", path)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        project.text("entities/heat.yaml"),
        format!("{next}# Mine\n")
    );
}

/// Git puts the real address into its messages, and that can have a token in it.
#[test]
fn a_token_in_the_settings_of_git_stays_there() {
    let project = project();
    let nowhere = project.root.join("secret");
    let mut command = Command::new(env!("CARGO_BIN_EXE_kepler"));
    let from = "https://example.invalid/blocks";
    let output = command
        .args(["block", "add", "lava", "--from", from])
        .current_dir(&project.root)
        .stdin(Stdio::null())
        // So nothing goes over the network.
        .env("GIT_CONFIG_COUNT", "1")
        .env(
            "GIT_CONFIG_KEY_0",
            format!("url.file://{}/.insteadOf", nowhere.display()),
        )
        .env("GIT_CONFIG_VALUE_0", "https://example.invalid/")
        .env("GIT_TRACE", "1")
        .output()
        .unwrap();
    let err = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1), "{err}");
    assert!(err.starts_with("git can't read the registry"), "{err}");
    assert!(!err.contains("secret") && output.stdout.is_empty(), "{err}");
    assert!(!project.root.join("blocks").exists());
}

#[test]
fn wrong_arguments_are_told_apart() {
    let project = project();
    for args in [
        &["add", "lava"][..],
        &["add", "--from", "registry"],
        &["add", "lava", "--from", "registry", "--mine", "x"],
        &["update"],
        &["update", "lava", "--scene", "Cave"],
        &["list", "lava"],
        &["remove", "lava"],
        &[],
    ] {
        assert_eq!(block(&project, args).0, 2, "{args:?}");
    }
    assert!(ok(&project, &["--help"]).starts_with("usage: kepler block"));
    fs::remove_dir_all(project.root.join("entities")).unwrap();
    let (code, _, err) = block(&project, &ADD);
    assert_eq!(code, 2);
    assert!(err.starts_with("this isn't the folder of a game"), "{err}");
}
