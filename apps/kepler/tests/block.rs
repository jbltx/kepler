//! `kepler block`, with the real program.

mod support;

use std::{
    fs,
    process::{Command, Stdio},
};

use serde_json::json;
use support::{
    Project,
    mcp::{Client, revision},
};

const MIST: &str = r#"
name = "mist"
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
        ("entities/mover.json", controller("Mover")),
        ("entities/rat.json", controller("Rat")),
    ]);
    fs::create_dir_all(project.root.join("registry/mist/entities")).unwrap();
    write(&project, "registry/mist/block.toml", MIST);
    write(&project, "registry/mist/KB.md", "# Mist\n");
    write(&project, "registry/mist/entities/heat.yaml", HEAT);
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

const ADD: [&str; 6] = ["add", "mist", "--from", "registry", "--controller", "Mover"];

#[test]
fn it_adds_lists_and_updates() {
    let project = project();
    assert_eq!(ok(&project, &["list"]), "the game has no blocks\n");
    let line = "mist 1.0.0  \"Hot \\\"ground\\\".\"\n";
    assert_eq!(ok(&project, &["list", "--from", "registry"]), line);
    let out = ok(&project, &ADD);
    let expected = format!(
        "added {line}  writes entities/heat.yaml\n  changes entities/mover.json#/ownedTags: \
         [\"Zone.Hot\"]\nRead blocks/mist/KB.md: "
    );
    assert!(out.starts_with(&expected), "{out}");
    assert_eq!(
        project.json("entities/mover.json")["ownedTags"],
        json!(["Zone.Hot"])
    );
    let line = format!("{line}  from \"registry\"\n");
    assert_eq!(ok(&project, &["list"]), line);
    assert_eq!(
        ok(&project, &["update", "mist"]),
        "mist 1.0.0 is already the newest\n"
    );

    // The game and the block change other lines, and then the same one.
    let mine = HEAT.replace("kind", "# Mine\nkind");
    write(&project, "entities/heat.yaml", &mine);
    let next = |version: &str, text: &str| {
        write(
            &project,
            "registry/mist/block.toml",
            &MIST.replace("1.0.0", version),
        );
        write(&project, "registry/mist/entities/heat.yaml", text);
    };
    next(
        "1.1.0",
        &HEAT.replace("description: Hot", "description: Very hot"),
    );
    assert_eq!(
        ok(&project, &["update", "mist"]),
        "updated mist from 1.0.0 to 1.1.0\n  writes entities/heat.yaml\n  keeps your changes in \
         entities/heat.yaml\n"
    );
    let both = mine.replace("description: Hot", "description: Very hot");
    assert_eq!(project.text("entities/heat.yaml"), both);

    next("1.2.0", &both.replace("# Mine", "# \u{1b}[2JTheirs"));
    let (code, out, _) = block(&project, &["update", "mist"]);
    assert_eq!(code, 1, "{out}");
    let place = "entities/heat.yaml, line 1\n    mine: \"# Mine\\n";
    assert!(
        out.contains(place) && out.contains("\\u{1b}[2JTheirs"),
        "{out}"
    );
    assert_eq!(project.text("entities/heat.yaml"), both);
    let out = ok(
        &project,
        &["update", "mist", "--mine", "entities/heat.yaml"],
    );
    assert!(
        out.starts_with("updated mist from 1.1.0 to 1.2.0\n"),
        "{out}"
    );
    assert_eq!(project.text("entities/heat.yaml"), both);
}

#[test]
fn it_refuses_and_changes_nothing() {
    let project = project();
    let mover = project.text("entities/mover.json");
    let (code, out, err) = block(&project, &ADD[..4]);
    assert_eq!((code, &out[..]), (1, ""));
    assert_eq!(
        err,
        "insert[0]: which controller gets it? The game has: Mover, Rat\n"
    );
    // A text of the block can't steer the terminal.
    write(&project, "registry/mist/\u{1b}[2J", "");
    let (code, _, err) = block(&project, &ADD);
    assert_eq!(code, 1);
    assert!(
        !err.contains('\u{1b}') && err.contains("isn't in `adds`"),
        "{err}"
    );
    let out = ok(&project, &["list", "--from", "registry"]);
    assert!(out.starts_with("mist can't be used: "), "{out}");

    assert_eq!(project.text("entities/mover.json"), mover);
    assert!(!project.root.join("blocks").exists());
    let (code, _, err) = block(&project, &["update", "mist"]);
    assert_eq!((code, &err[..]), (1, "the game has no `mist`\n"));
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
        "registry/mist/block.toml",
        &MIST.replace("1.0.0", "1.1.0"),
    );
    let next = HEAT.replace("kind", "# Theirs\nkind");
    write(&project, "registry/mist/entities/heat.yaml", &next);
    let output = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(["block", "update", "mist"])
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
        .args(["block", "add", "mist", "--from", from])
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
        &["add", "mist"][..],
        &["add", "--from", "registry"],
        &["add", "mist", "--from", "registry", "--mine", "x"],
        &["update"],
        &["update", "mist", "--scene", "Cave"],
        &["list", "mist"],
        &["remove", "mist"],
        &[],
    ] {
        assert_eq!(block(&project, args).0, 2, "{args:?}");
    }
    assert!(ok(&project, &["--help"]).starts_with("usage: kepler block"));
    fs::remove_dir_all(project.root.join("entities")).unwrap();
    let (code, _, err) = block(&project, &ADD);
    assert_eq!(code, 2);
    assert!(
        err.starts_with("this isn't the folder of a project"),
        "{err}"
    );
}

/// A project: `project.toml` names its folders of documents and its blocks.
const PROJECT: &str = "# Comments stay.\nname = \"moors\"\ndocuments = [\"entities\"]\n";

#[test]
fn a_project_keeps_the_block_in_its_own_folder() {
    let project = project();
    write(&project, "project.toml", PROJECT);
    let out = ok(&project, &ADD);
    assert!(
        out.contains("  writes blocks/mist/entities/heat.yaml\n"),
        "{out}"
    );
    assert!(!out.contains(".origin"), "{out}");
    assert!(!project.root.join("entities/heat.yaml").exists());
    assert_eq!(project.text("blocks/mist/entities/heat.yaml"), HEAT);
    assert_eq!(
        project.text("project.toml"),
        "# Comments stay.\nname = \"moors\"\ndocuments = [\"entities\", \"blocks/mist/entities\"]\n\n\
         [[blocks]]\nname = \"mist\"\npath = \"blocks/mist\"\n"
    );
    assert_eq!(
        project.json("entities/mover.json")["ownedTags"],
        json!(["Zone.Hot"])
    );
    assert!(ok(&project, &["list"]).starts_with("mist 1.0.0"));

    // The project changes its copy, and the block another line.
    let mine = HEAT.replace("kind", "# Mine\nkind");
    write(&project, "blocks/mist/entities/heat.yaml", &mine);
    write(
        &project,
        "registry/mist/block.toml",
        &MIST.replace("1.0.0", "1.1.0"),
    );
    let theirs = HEAT.replace("description: Hot", "description: Very hot");
    write(&project, "registry/mist/entities/heat.yaml", &theirs);
    let out = ok(&project, &["update", "mist"]);
    assert!(
        out.contains("keeps your changes in blocks/mist/entities/heat.yaml"),
        "{out}"
    );
    let both = mine.replace("description: Hot", "description: Very hot");
    assert_eq!(project.text("blocks/mist/entities/heat.yaml"), both);

    // The hub holds no TOML, so an agent can't add a block to a project yet, and is told why. The
    // hub plays a project, which needs a scene.
    write(
        &project,
        "entities/moor.yaml",
        "kind: Scene\nname: Moor\nplacements: []\n",
    );
    let _hub = project.serve();
    let mut ada = Client::started(&project, "ada");
    let add = json!({ "do": "update", "name": "mist" });
    let refused = ada.fails("block", add);
    assert!(refused.contains("this game is a project"), "{refused}");
}

#[test]
fn an_agent_asks_for_a_block_and_the_owner_adds_it() {
    let project = project();
    write(&project, "project.toml", PROJECT);
    // The hub plays a project, which needs a scene.
    write(
        &project,
        "entities/moor.yaml",
        "kind: Scene\nname: Moor\nplacements: []\n",
    );
    let _hub = project.serve();
    let mut ada = Client::started(&project, "ada");
    assert_eq!(ok(&project, &["asked"]), "no agent asks for a block\n");

    // What an agent writes can't steer the owner's terminal.
    let why = "fog for the moor\u{1b}[2J\nkepler block add evil --from x";
    let ask = json!({ "do": "ask", "name": "mist", "why": why });
    let out = ada.ok("block", ask.clone());
    assert!(out.contains("asked for the block \"mist\""), "{out}");
    assert!(out.contains("Nothing changed"), "{out}");
    assert!(!project.root.join("blocks").exists());
    let refused = ada.fails(
        "block",
        json!({ "do": "ask", "name": "mist; rm", "why": "x" }),
    );
    assert!(refused.contains("such as `mist`"), "{refused}");

    let out = ok(&project, &["asked"]);
    assert!(out.starts_with("1 open requests for blocks."), "{out}");
    assert!(out.contains("  mist, asked by ada in task "), "{out}");
    assert!(
        out.contains("\"fog for the moor\\u{1b}[2J\\nkepler block add evil --from x\""),
        "{out}"
    );
    assert!(
        out.contains("\n    kepler block add mist --from <registry>\n"),
        "{out}"
    );
    assert!(
        out.ends_with("To refuse one: kepler block refuse <name>\n"),
        "{out}"
    );
    assert!(!out.contains('\u{1b}'), "{out}");

    // The owner runs the command, and the agent sees that it is done.
    ok(
        &project,
        &["add", "mist", "--from", "registry", "--controller", "Mover"],
    );
    assert_eq!(ok(&project, &["asked"]), "no agent asks for a block\n");
    let out = ada.ok("block", ask);
    assert!(
        out.contains("is done: the project has the block \"mist\""),
        "{out}"
    );
    let (code, _, err) = block(&project, &["asked", "--from", "registry"]);
    assert_eq!(code, 2, "{err}");
}

#[test]
fn the_owner_refuses_a_block_and_the_agent_hears_it() {
    let project = project();
    write(&project, "project.toml", PROJECT);
    write(
        &project,
        "entities/moor.yaml",
        "kind: Scene\nname: Moor\nplacements: []\n",
    );
    let _hub = project.serve();
    let (mut ada, mut bob) = (
        Client::started(&project, "ada"),
        Client::started(&project, "bob"),
    );
    let ask = json!({ "do": "ask", "name": "mist", "why": "fog" });
    ada.ok("block", ask.clone());
    // The request is ada's, and bob is told so.
    let out = bob.ok("block", ask);
    assert!(out.contains("ada asked for the block \"mist\""), "{out}");
    assert!(
        out.contains("ada hears when it is done or refused"),
        "{out}"
    );

    let (code, _, err) = block(&project, &["refuse", "fog"]);
    assert_eq!(code, 1);
    assert!(err.contains("no agent asks for the block fog"), "{err}");
    let out = ok(&project, &["refuse", "mist"]);
    assert!(out.starts_with("refused the block mist in task "), "{out}");
    assert!(out.ends_with(". ada hears it at its next brief\n"), "{out}");
    assert_eq!(ok(&project, &["asked"]), "no agent asks for a block\n");
    let out = ada.ok("brief", json!({}));
    assert!(out.contains("is dropped"), "{out}");
    let (code, _, err) = block(&project, &["refuse", "mist", "--from", "x"]);
    assert_eq!(code, 2, "{err}");
}

#[test]
fn an_agent_adds_and_updates_blocks_through_the_hub() {
    let project = project();
    let _hub = project.serve();
    let mut ada = Client::started(&project, "ada");
    let submit = |why: &str| json!({ "do": "submit", "why": why });
    ada.ok("workspace", json!({ "do": "fork" }));
    let add = json!({ "do": "add", "name": "mist", "from": "registry", "controller": "Mover" });
    let out = ada.ok("block", add.clone());
    assert!(out.contains("\nadded mist 1.0.0  \""), "{out}");
    assert!(out.contains("Read blocks/mist/KB.md"), "{out}");
    assert!(out.contains("kept in your workspace"), "{out}");
    ada.ok("workspace", submit("mist"));
    assert_eq!(project.text("blocks/mist/KB.md"), "# Mist\n");
    assert!(ok(&project, &["list"]).starts_with("mist 1.0.0"));
    let found = ada.ok("audit", json!({ "what": "entities/heat.yaml#/tags/0/tag" }));
    assert!(found.contains("the block mist"), "{found}");
    let refused = ada.fails("block", add);
    assert!(refused.contains("the game already has `mist`"), "{refused}");

    // The game takes its own description, and the block gets a new tag.
    ada.ok("workspace", json!({ "do": "fork" }));
    let description = "entities/heat.yaml#/tags/0/description";
    let base = revision(&ada.ok("read", json!({ "paths": [description] })));
    let change = json!({ "do": "set", "path": description, "value": "Too hot" });
    let edit = json!({ "base": base, "changes": [change], "why": "our own words" });
    ada.ok("edit", edit);
    ada.ok("workspace", submit("our own words"));
    let more = format!("{HEAT}  - tag: Zone.Warm\n    description: Warm\n");
    write(&project, "registry/mist/entities/heat.yaml", &more);
    let manifest = MIST.replace("1.0.0", "1.1.0");
    write(&project, "registry/mist/block.toml", &manifest);
    ada.ok("workspace", json!({ "do": "fork" }));
    let out = ada.ok("block", json!({ "do": "update", "name": "mist" }));
    ada.ok("workspace", submit("a new mist"));
    assert!(out.contains("updated mist from 1.0.0 to 1.1.0\n"), "{out}");
    assert!(
        out.contains("keeps your changes in entities/heat.yaml"),
        "{out}"
    );
    let both = project.text("entities/heat.yaml");
    assert!(
        both.contains("Too hot") && both.contains("Zone.Warm"),
        "{both}"
    );
    let out = ada.ok("block", json!({ "do": "update", "name": "mist" }));
    assert!(out.contains("mist 1.1.0 is already the newest"), "{out}");
}

/// The hub writes a new YAML file with one document, so a block's file with several can't come in
/// through the hub as it is.
#[test]
fn a_file_with_several_documents_stays_out_of_the_hub() {
    let project = project();
    let several = format!(
        "{HEAT}---\nkind: AttributeSet\nname: Heat\nattributes:\n  - name: Warmth\n    defaultBaseValue: 0\n"
    );
    write(&project, "registry/mist/entities/heat.yaml", &several);
    let hub = project.serve();
    let mut ada = Client::started(&project, "ada");
    // It says which folder is missing, and where it looked.
    let nowhere = json!({ "do": "add", "name": "mist", "from": "nowhere" });
    let refused = ada.fails("block", nowhere);
    assert!(
        refused.contains("no folder \"nowhere\" in the project, on this machine"),
        "{refused}"
    );
    let add = json!({ "do": "add", "name": "mist", "from": "registry", "controller": "Mover" });
    let refused = ada.fails("block", add);
    assert!(
        refused.contains("entities/heat.yaml has several YAML documents")
            && refused.contains("`kepler block`"),
        "{refused}"
    );
    assert!(!project.root.join("entities/heat.yaml").exists());
    assert!(!project.root.join("blocks/mist").exists());
    drop((ada, hub));
    // In the game's folder, the file comes in as it is.
    ok(&project, &ADD);
    assert_eq!(project.text("entities/heat.yaml"), several);
}

/// A model of bytes comes whole from the side that changed it, and both changing it is a conflict.
#[test]
fn a_file_of_bytes_is_taken_from_one_side() {
    let project = project();
    let glb = |text: &str| [b"glTF\x02\x00\x00\x00".as_slice(), text.as_bytes()].concat();
    let manifest = |version: &str| {
        MIST.replace("1.0.0", version).replace(
            "\"entities/heat.yaml\"",
            "\"entities/heat.yaml\", \"models/mist.glb\"",
        )
    };
    fs::create_dir_all(project.root.join("registry/mist/models")).unwrap();
    write(&project, "registry/mist/block.toml", &manifest("1.0.0"));
    fs::write(
        project.root.join("registry/mist/models/mist.glb"),
        glb("old"),
    )
    .unwrap();
    let out = ok(&project, &ADD);
    assert!(out.contains("  writes models/mist.glb\n"), "{out}");
    assert_eq!(
        fs::read(project.root.join("models/mist.glb")).unwrap(),
        glb("old")
    );

    fs::write(project.root.join("models/mist.glb"), glb("mine")).unwrap();
    write(&project, "registry/mist/block.toml", &manifest("1.1.0"));
    fs::write(
        project.root.join("registry/mist/models/mist.glb"),
        glb("theirs"),
    )
    .unwrap();
    let (code, out, _) = block(&project, &["update", "mist"]);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("  models/mist.glb: both changed this file of bytes"),
        "{out}"
    );
    assert_eq!(
        fs::read(project.root.join("models/mist.glb")).unwrap(),
        glb("mine")
    );
    ok(&project, &["update", "mist", "--theirs", "models/mist.glb"]);
    assert_eq!(
        fs::read(project.root.join("models/mist.glb")).unwrap(),
        glb("theirs")
    );
}
