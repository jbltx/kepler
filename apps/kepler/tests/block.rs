//! `kepler block`, with the real program.

mod support;

use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
};

use serde_json::json;
use support::{
    ARENA, Project,
    mcp::{Client, revision},
};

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

/// This repository, which is also a registry.
const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// A game where a hero can walk, and nothing else happens. Only its input is that of arena.
fn empty_game() -> Project {
    let project = Project::new(&[]);
    fs::create_dir(project.root.join("entities")).unwrap();
    for file in [
        "fire_action.yaml",
        "mouse_sensitivity_modifier.yaml",
        "onfoot_action_set.yaml",
        "onfoot_actions.yaml",
        "onfoot_pc_mapping.yaml",
        "vital_stats_attribute_set.yaml",
    ] {
        let to = project.root.join("entities").join(file);
        fs::copy(ARENA.join("entities").join(file), to).unwrap();
    }
    write(
        &project,
        "entities/game.yaml",
        "kind: TagRegistry
tags: [State.Alive, State.Dead, State.InVehicle, State.Cutscene, Input.Type.Combat, Input.Type.Movement]
---
kind: GameplayController
name: Hero
attributeSets:
  - name: VitalStatsSet
ownedTags:
  - State.Alive
---
kind: GameplayController
name: Dummy
attributeSets:
  - name: VitalStatsSet
---
kind: Scene
name: Arena
placements:
  - controller: Hero
    instanceId: player-1
    playerIndex: 0
    position: [0, 0, 0]
    team: Player
  - controller: Dummy
    instanceId: goblin-1
    position: [5, 0, 3]
    team: Enemy
    attributeOverrides:
      Health: 60
  - controller: Dummy
    instanceId: goblin-2
    position: [-4, 0, 6]
    team: Enemy
",
    );
    project
}

/// Runs a playtest with its `expect` steps on the documents of a game. Gives whether it passed.
fn passes(root: &Path, playtest: &str) -> bool {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kepler"));
    command.args(["play", "--game", "arena", "--documents", "entities"]);
    command.args(["--script", playtest, "--out", "run.replay"]);
    let output = command.current_dir(root).output().unwrap();
    let code = output.status.code().unwrap();
    assert!(code < 2, "{playtest}: {output:?}");
    code == 0
}

#[test]
fn an_empty_game_gets_both_blocks_and_passes_their_playtests() {
    let project = empty_game();
    for args in [
        ["add", "fireball", "--from", REPO, "--controller", "Hero"],
        ["add", "lava", "--from", REPO, "--scene", "Arena"],
    ] {
        ok(&project, &args);
    }
    let playtests = [
        "playtests/cast-fireball.json",
        "playtests/walk-into-lava.json",
    ];
    for playtest in playtests {
        assert!(passes(&project.root, playtest), "{playtest}");
    }
    // They can fail.
    let curve = project.text("entities/damage_by_level_curve.yaml");
    let weak = curve.replace("out: 25", "out: 24");
    assert_ne!(weak, curve);
    write(&project, "entities/damage_by_level_curve.yaml", &weak);
    assert!(!passes(&project.root, playtests[0]));

    // An update keeps that change.
    let registry = project.root.join("next");
    fs::create_dir_all(registry.join("fireball/entities")).unwrap();
    fs::create_dir_all(registry.join("fireball/playtests")).unwrap();
    let block = Path::new(REPO).join("blocks/fireball");
    for folder in ["", "entities", "playtests"] {
        for file in fs::read_dir(block.join(folder)).unwrap() {
            let from = file.unwrap().path();
            if from.is_file() {
                let to = registry.join("fireball").join(folder);
                fs::copy(&from, to.join(from.file_name().unwrap())).unwrap();
            }
        }
    }
    let change = |file: &str, from: &str, to: &str| {
        let file = format!("next/fireball/{file}");
        let text = project.text(&file);
        assert!(text.contains(from), "{file} has no {from:?}");
        write(&project, &file, &text.replace(from, to));
    };
    change("block.toml", "version = \"1.0.0\"", "version = \"1.1.0\"");
    change("entities/damage_by_level_curve.yaml", "out: 90", "out: 95");
    let out = ok(&project, &["update", "fireball", "--from", "next"]);
    assert!(
        out.starts_with("updated fireball from 1.0.0 to 1.1.0\n"),
        "{out}"
    );
    let merged = weak.replace("out: 90", "out: 95");
    assert_eq!(project.text("entities/damage_by_level_curve.yaml"), merged);
}

#[test]
fn arena_can_update_its_blocks() {
    let project = Project::arena();
    let copy = |folder: &str| {
        fs::create_dir_all(project.root.join(folder)).unwrap();
        for file in fs::read_dir(ARENA.join(folder)).unwrap() {
            let from = file.unwrap().path();
            if from.is_file() {
                let to = project.root.join(folder).join(from.file_name().unwrap());
                fs::copy(&from, to).unwrap();
            }
        }
    };
    for name in ["fireball", "lava"] {
        for folder in ["", "/entities", "/playtests"] {
            copy(&format!("blocks/{name}{folder}"));
        }
        // From the folder of arena, this is the repository.
        let origin = project.json(&format!("blocks/{name}/origin.json"));
        assert_eq!(origin["from"], "../..");
        ok(&project, &["update", name, "--from", REPO]);
    }
}

/// The blocks of the repo, in the order that they go into a game.
const BLOCKS: [&str; 2] = ["fireball", "lava"];

/// Arena without what the blocks bring: an empty game for them. The blocks go to `registry/`.
fn empty_arena() -> Project {
    let repo = ARENA.join("../../blocks");
    let mut adds = vec![];
    let mut tags = vec![];
    for block in BLOCKS {
        let manifest = fs::read_to_string(repo.join(block).join("block.toml")).unwrap();
        adds.extend(manifest.lines().filter_map(|line| {
            let line = line.trim().trim_end_matches(',');
            Some(
                line.strip_prefix("\"entities/")?
                    .trim_end_matches('"')
                    .to_owned(),
            )
        }));
        let own = fs::read_to_string(repo.join(block).join(format!("entities/{block}_tags.yaml")));
        let own = own.unwrap();
        let found = own
            .lines()
            .filter_map(|line| line.strip_prefix("  - tag: "));
        tags.extend(found.map(str::to_owned));
    }
    let project = Project::new(&[]);
    for folder in ["entities", "playtests"] {
        fs::create_dir(project.root.join(folder)).unwrap();
    }
    for file in fs::read_dir(ARENA.join("entities")).unwrap() {
        let name = file.unwrap().file_name().into_string().unwrap();
        if adds.contains(&name) {
            continue;
        }
        let text = fs::read_to_string(ARENA.join("entities").join(&name)).unwrap();
        let text = match &name[..] {
            "arena_controllers.yaml" => without(
                &text,
                &[
                    "  - name: SpellcastingSet\n",
                    "abilities:\n  - abilityClass: FireballAbility\n    level: 1\n    inputId: Fire\n",
                    "  - State.CanCast\n",
                ],
            ),
            "arena_scene.yaml" => {
                let start = text.find("  - name: LavaPit\n").unwrap();
                let end = text.find("spawnPoints:").unwrap();
                format!(
                    "{}{}",
                    text[..start].replace("regions:\n", "regions: []\n"),
                    &text[end..]
                )
            }
            // Each entry of a tag ends before the next one, a comment or an empty line.
            "tag_registry.yaml" => {
                let mut skip = false;
                let lines = text.split_inclusive('\n').filter(|line| {
                    if let Some(tag) = line.strip_prefix("  - tag: ") {
                        skip = tags.iter().any(|t| t == tag.trim());
                    } else if line.trim().is_empty() || line.trim_start().starts_with('#') {
                        skip = false;
                    }
                    !skip
                });
                lines.collect()
            }
            _ => text,
        };
        write(&project, &format!("entities/{name}"), &text);
    }
    let walk = fs::read_to_string(ARENA.join("playtests/move-right.json")).unwrap();
    write(&project, "playtests/move-right.json", &walk);
    for block in BLOCKS {
        copy(
            &repo.join(block),
            &project.root.join("registry").join(block),
        );
    }
    project
}

fn without(text: &str, parts: &[&str]) -> String {
    parts.iter().fold(text.to_owned(), |text, part| {
        assert!(text.contains(part), "{part}");
        text.replacen(part, "", 1)
    })
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let to = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &to);
        } else {
            fs::copy(entry.path(), to).unwrap();
        }
    }
}

#[test]
fn an_agent_adds_and_updates_blocks_through_the_hub() {
    let project = empty_arena();
    let _hub = project.serve();
    let mut ada = Client::started(&project, "ada");
    ada.ok("workspace", json!({ "do": "fork" }));
    let fire = json!({ "do": "add", "name": "fireball", "from": "registry", "controller": "PlayerCharacter" });
    let out = ada.ok("block", fire);
    assert!(out.contains("\nadded fireball 1.0.0  \""), "{out}");
    assert!(out.contains("Read blocks/fireball/KB.md"), "{out}");
    assert!(out.contains("kept in your workspace"), "{out}");
    let out = ada.ok(
        "block",
        json!({ "do": "add", "name": "lava", "from": "registry" }),
    );
    assert!(
        out.contains("changes entities/arena_scene.yaml#/regions"),
        "{out}"
    );
    // Their playtests run with the game's own, and pass.
    ada.ok(
        "workspace",
        json!({ "do": "submit", "why": "fire and lava" }),
    );
    let kb = fs::read_to_string(ARENA.join("../../blocks/lava/KB.md")).unwrap();
    assert_eq!(project.text("blocks/lava/KB.md"), kb);
    let listed = ok(&project, &["list"]);
    assert!(
        listed.starts_with("fireball 1.0.0") && listed.contains("\nlava 1.0.0"),
        "{listed}"
    );
    let found = ada.ok(
        "audit",
        json!({ "what": "entities/lava_burn_effect.yaml#/name" }),
    );
    assert!(found.contains("the block lava"), "{found}");
    let again = json!({ "do": "add", "name": "lava", "from": "registry" });
    let refused = ada.fails("block", again);
    assert!(refused.contains("the game already has `lava`"), "{refused}");

    // The game takes its own icon, and the block gets a new description.
    let submit = |why: &str| json!({ "do": "submit", "why": why });
    ada.ok("workspace", json!({ "do": "fork" }));
    let icon = "entities/lava_burn_effect.yaml#/metadata/icon";
    let base = revision(&ada.ok("read", json!({ "paths": [icon] })));
    let change = json!({ "do": "set", "path": icon, "value": "ui/icons/lava.png" });
    let edit = json!({ "base": base, "changes": [change], "why": "our own icon" });
    ada.ok("edit", edit);
    ada.ok("workspace", submit("our own icon"));
    let effect = "registry/lava/entities/lava_burn_effect.yaml";
    let text = project
        .text(effect)
        .replace("lava burns for", "lava hurts for");
    write(&project, effect, &text);
    let manifest = project.text("registry/lava/block.toml");
    write(
        &project,
        "registry/lava/block.toml",
        &manifest.replace("1.0.0", "1.1.0"),
    );
    ada.ok("workspace", json!({ "do": "fork" }));
    let out = ada.ok("block", json!({ "do": "update", "name": "lava" }));
    ada.ok("workspace", submit("a new lava"));
    assert!(out.contains("updated lava from 1.0.0 to 1.1.0\n"), "{out}");
    assert!(
        out.contains("keeps your changes in entities/lava_burn_effect.yaml"),
        "{out}"
    );
    let both = project.text("entities/lava_burn_effect.yaml");
    assert!(
        both.contains("ui/icons/lava.png") && both.contains("lava hurts for"),
        "{both}"
    );
    let out = ada.ok("block", json!({ "do": "update", "name": "lava" }));
    assert!(out.contains("lava 1.1.0 is already the newest"), "{out}");
}

/// The hub writes a new YAML file with one document, so a block's file with several can't come in
/// through the hub as it is.
#[test]
fn a_file_with_several_documents_stays_out_of_the_hub() {
    let project = project();
    let several = format!(
        "{HEAT}---\nkind: AttributeSet\nname: Heat\nattributes:\n  - name: Warmth\n    defaultBaseValue: 0\n"
    );
    write(&project, "registry/lava/entities/heat.yaml", &several);
    let hub = project.serve();
    let mut ada = Client::started(&project, "ada");
    // It says which folder is missing, and where it looked.
    let nowhere = json!({ "do": "add", "name": "lava", "from": "nowhere" });
    let refused = ada.fails("block", nowhere);
    assert!(
        refused.contains("no folder \"nowhere\" in the project, on this machine"),
        "{refused}"
    );
    let add = json!({ "do": "add", "name": "lava", "from": "registry", "controller": "Hero" });
    let refused = ada.fails("block", add);
    assert!(
        refused.contains("entities/heat.yaml has several YAML documents")
            && refused.contains("`kepler block`"),
        "{refused}"
    );
    assert!(!project.root.join("entities/heat.yaml").exists());
    assert!(!project.root.join("blocks/lava").exists());
    drop((ada, hub));
    // In the game's folder, the file comes in as it is.
    ok(&project, &ADD);
    assert_eq!(project.text("entities/heat.yaml"), several);
}
