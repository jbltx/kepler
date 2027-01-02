//! Adds blocks to a small game, also blocks that mean harm.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use kepler_blocks::{
    Block, Edit, Game, MAX_FILE, MAX_FILES, MAX_INSERTS, MAX_MANIFEST, MAX_TOTAL, Origin, Plan,
    Refused, Targets, add,
};
use serde_json::json;

type Files = BTreeMap<String, String>;

const VITALS: &str = "kind: AttributeSet
name: Vitals
attributes:
  - name: Health
    defaultBaseValue: 100
";
const TAGS: &str = "kind: TagRegistry
tags:
  - tag: State.Dead.Forever
";
const CONTROLLERS: &str = "# Who is there
kind: GameplayController
name: Walker
attributeSets:
  - name: Vitals
---
kind: GameplayController
name: Rat
attributeSets: [{ name: Vitals }]
ownedTags: [State.Dead]
";
const SCENE: &str = "kind: Scene
name: Cave
placements:
  - controller: Walker
    position: [0, 0, 0] # the door
";
const BURN: &str = "kind: GameplayEffect
name: Burn
durationPolicy: Instant
modifiers:
  - attribute: Health
    operation: Add
    magnitude: { type: ScalableFloat, value: -5 }
";
const HOT: &str = "kind: TagRegistry\ntags:\n  - tag: Zone.Hot\n";
const WALK: &str = r#"{ "steps": [{ "advance": 1.0 }] }"#;
const ACID: &str = r#"
name = "acid"
version = "1.0.0"
about = "Ground that burns."
license = "MIT"
adds = ["entities/burn.yaml", "entities/hot.yaml", "playtests/walk.json"]

[needs]
attributes = ["Health"]
tags = ["State.Dead"]

[[insert]]
into = "scene"
list = "regions"
value = { name = "Pit", shape = "Sphere", origin = [0, 0, 9], radius = 4, appliedEffects = ["Burn"] }

[[insert]]
into = "controller"
list = "ownedTags"
value = "Zone.Hot"
"#;

fn files(list: &[(&str, &str)]) -> Files {
    let list = list.iter();
    list.map(|(name, text)| ((*name).into(), (*text).into()))
        .collect()
}

fn game() -> Files {
    files(&[
        ("entities/vitals.yaml", VITALS),
        ("entities/tags.yaml", TAGS),
        ("entities/controllers.yaml", CONTROLLERS),
        ("entities/scene.yaml", SCENE),
    ])
}

fn acid() -> Files {
    files(&[
        ("block.toml", ACID),
        ("KB.md", "# Acid\n"),
        ("entities/burn.yaml", BURN),
        ("entities/hot.yaml", HOT),
        ("playtests/walk.json", WALK),
    ])
}

fn walker() -> Targets {
    Targets {
        controller: Some("Walker".into()),
        ..Targets::default()
    }
}

fn origin() -> Origin {
    Origin {
        from: "../shelf".into(),
        commit: None,
    }
}

/// The files that a plan writes. It removes none.
fn texts(plan: &Plan) -> Files {
    let texts = plan.texts.iter();
    texts
        .map(|(name, text)| (name.clone(), text.clone().unwrap()))
        .collect()
}

fn plan(block: Files, game: Files, into: &Targets) -> Result<Plan, Refused> {
    add(
        &Block::from_files(block)?,
        &Game::new(game),
        &origin(),
        into,
    )
}

/// Why the acid with one file changed isn't a block. The new text is `None` for no such file.
fn refused(name: &str, text: Option<&str>) -> String {
    let mut files = acid();
    match text {
        Some(text) => files.insert(name.into(), text.into()),
        None => files.remove(name),
    };
    Block::from_files(files).expect_err(name).to_string()
}

/// The same for a part of its `block.toml`.
fn refused_manifest(from: &str, to: &str) -> String {
    assert!(ACID.contains(from), "{from}");
    refused("block.toml", Some(&ACID.replacen(from, to, 1)))
}

/// An empty folder for one test.
fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

fn write(folder: &Path, files: &Files) {
    for (name, text) in files {
        let path = folder.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

/// All files in a folder.
fn read(folder: &Path) -> Files {
    let mut found = Files::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(next) = folders.pop() {
        for entry in fs::read_dir(next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let name = path.strip_prefix(folder).unwrap().to_str().unwrap();
                found.insert(name.into(), fs::read_to_string(&path).unwrap());
            }
        }
    }
    found
}

#[test]
fn a_block_brings_its_files_and_its_entries() {
    let plan = plan(acid(), game(), &walker()).unwrap();
    let scene = format!(
        "{SCENE}regions:\n  - name: Pit\n    shape: Sphere\n    origin: [0, 0, 9]\n    radius: 4\n    \
         appliedEffects:\n      - Burn\n"
    );
    let controllers = CONTROLLERS.replace(
        "  - name: Vitals\n",
        "  - name: Vitals\nownedTags:\n  - Zone.Hot\n",
    );
    let mut expected = files(&[
        ("entities/burn.yaml", BURN),
        ("entities/hot.yaml", HOT),
        ("playtests/walk.json", WALK),
        ("entities/scene.yaml", &scene),
        ("entities/controllers.yaml", &controllers),
    ]);
    let copies = acid().into_iter();
    expected.extend(copies.map(|(name, text)| (format!("blocks/acid/{name}"), text)));
    let mut texts = texts(&plan);
    let origin = texts.remove("blocks/acid/origin.json").unwrap();
    assert!(
        origin.starts_with("{\n  \"from\": \"../shelf\",\n  \"sha256\": "),
        "{origin}"
    );
    assert_eq!(texts, expected);

    // The entries as the hub takes them, after the files that they need.
    let values: Vec<_> = plan
        .edits
        .iter()
        .skip_while(|edit| matches!(edit, Edit::File { .. }))
        .map(|edit| match edit {
            Edit::Value(change) => serde_json::to_value(change).unwrap(),
            other => panic!("{other:?} comes too late"),
        })
        .collect();
    let pit = json!({
        "name": "Pit", "shape": "Sphere", "origin": [0, 0, 9], "radius": 4,
        "appliedEffects": ["Burn"],
    });
    assert_eq!(
        values,
        [
            json!({ "do": "set", "path": "entities/scene.yaml#/regions", "value": [pit] }),
            json!({
                "do": "set", "path": "entities/controllers.yaml#/0/ownedTags",
                "value": ["Zone.Hot"],
            }),
        ]
    );
}

#[test]
fn an_entry_joins_a_list_and_a_text_only_once() {
    let rat = Targets {
        controller: Some("Rat".into()),
        ..Targets::default()
    };
    let new = plan(acid(), game(), &rat).unwrap();
    let text = &texts(&new)["entities/controllers.yaml"];
    assert!(
        text.ends_with("ownedTags: [State.Dead, \"Zone.Hot\"]\n"),
        "{text}"
    );
    let Some(Edit::Value(change)) = new.edits.last() else {
        panic!("{:?}", new.edits);
    };
    assert_eq!(
        serde_json::to_value(change).unwrap(),
        json!({
            "do": "insert", "path": "entities/controllers.yaml#/1/ownedTags/-", "value": "Zone.Hot",
        })
    );

    let mut block = acid();
    let manifest = ACID.replace("value = \"Zone.Hot\"", "value = \"State.Dead\"");
    block.insert("block.toml".into(), manifest);
    let new = plan(block, game(), &rat).unwrap();
    assert!(!new.texts.contains_key("entities/controllers.yaml"));
}

#[test]
fn it_says_all_that_a_game_lacks() {
    let mut game = game();
    game.remove("entities/vitals.yaml");
    game.remove("entities/tags.yaml");
    game.remove("entities/scene.yaml");
    let Refused(problems) = plan(acid(), game, &Targets::default()).unwrap_err();
    assert_eq!(
        problems,
        [
            "the block needs the attribute \"Health\", and the game has none",
            "the block needs the tag \"State.Dead\", and the game has none",
            "insert[0]: the game has no scene",
            "insert[1]: which controller gets it? The game has: Walker, Rat",
        ]
    );
    let into = Targets {
        controller: Some("Cat".into()),
        ..Targets::default()
    };
    let why = plan(acid(), self::game(), &into).unwrap_err().to_string();
    assert_eq!(
        why,
        "insert[1]: the game has no controller \"Cat\". It has: Walker, Rat"
    );
}

#[test]
fn it_never_replaces_a_file_of_the_game() {
    for (there, why) in [
        ("entities/burn.yaml", "entities/burn.yaml is already there"),
        (
            "entities/Burn.yaml",
            "entities/burn.yaml is already there as entities/Burn.yaml: some disks take them for \
             one file",
        ),
        (
            "playtests/walk.json/deep.json",
            "playtests/walk.json is already there",
        ),
        (
            "blocks/acid/block.toml",
            "the game already has `acid`. Use `kepler block update acid`",
        ),
    ] {
        let mut game = game();
        game.insert(there.into(), VITALS.replace("Vitals", "More"));
        let found = plan(acid(), game, &walker()).unwrap_err().to_string();
        assert_eq!(found, why, "{there}");
    }
}

#[test]
fn a_game_can_leave_a_file_out() {
    // Both register the tag.
    let mut game = game();
    game.insert(
        "entities/tags.yaml".into(),
        format!("{TAGS}  - tag: Zone.Hot\n"),
    );
    let why = plan(acid(), game.clone(), &walker())
        .unwrap_err()
        .to_string();
    assert!(why.contains("`Zone.Hot` is already a tag"), "{why}");

    let without = |file: &str| Targets {
        without: [file.to_owned()].into(),
        ..walker()
    };
    let plan = |game, file| plan(acid(), game, &without(file));
    let new = plan(game, "entities/hot.yaml").unwrap();
    assert!(!new.texts.contains_key("entities/hot.yaml"));
    assert!(new.texts.contains_key("blocks/acid/entities/hot.yaml"));

    // The game needs what is in it.
    let why = plan(self::game(), "entities/hot.yaml")
        .unwrap_err()
        .to_string();
    assert!(why.contains("`Zone.Hot` isn't a tag"), "{why}");
    let why = plan(self::game(), "KB.md").unwrap_err().to_string();
    assert_eq!(why, "`acid` has no file \"KB.md\"");
}

#[test]
fn documents_that_do_not_fit_together_are_refused() {
    // The game already has that effect, in another file.
    let mut twice = game();
    twice.insert("entities/fire.yaml".into(), BURN.into());
    let why = plan(acid(), twice, &walker()).unwrap_err().to_string();
    assert!(
        why.starts_with("with this block: ") && why.contains("`Burn` is already"),
        "{why}"
    );

    // An entry that isn't a region.
    let mut block = acid();
    block.insert(
        "block.toml".into(),
        ACID.replace("radius = 4", "radius = \"wide\""),
    );
    let why = plan(block, game(), &walker()).unwrap_err().to_string();
    assert!(
        why.contains("the entry doesn't fit into `regions` of entities/scene.yaml"),
        "{why}"
    );

    // What was wrong before isn't the fault of the block.
    let mut broken = game();
    broken.insert(
        "entities/rat.yaml".into(),
        "kind: GameplayController\nname: Bat\nattributeSets: [{ name: Nothing }]\n".into(),
    );
    assert!(plan(acid(), broken, &walker()).is_ok());

    // In a file with a document that nobody can read, a list isn't easy to find.
    let mut broken = game();
    broken.insert(
        "entities/controllers.yaml".into(),
        CONTROLLERS.replace("name: Rat", "nam: Rat"),
    );
    let into = Targets {
        scene: Some("Cave".into()),
        ..walker()
    };
    let why = plan(acid(), broken.clone(), &into).unwrap_err().to_string();
    assert_eq!(
        why,
        "insert[1]: entities/controllers.yaml has problems. Solve them first"
    );
    let why = plan(acid(), broken, &walker()).unwrap_err().to_string();
    assert!(
        why.contains("which scene gets it? Some documents can't be read"),
        "{why}"
    );
}

#[test]
fn a_path_never_leaves_its_folders() {
    for bad in [
        "../entities/burn.yaml",
        "entities/../../burn.yaml",
        "entities/./burn.yaml",
        "/etc/passwd.yaml",
        "C:/burn.yaml",
        "entities\\\\burn.yaml",
        "entities//burn.yaml",
        "entities/con.yaml",
        "entities/LPT1.json",
        "entities/.git/burn.yaml",
        "entities/BURN~1.yaml",
        "entities/b\\u00fcrn.yaml",
        "entities/a b.yaml",
        "entities/burn.yaml#/name",
        "burn.yaml",
        "Entities/burn.yaml",
        "blocks/other/block.yaml",
        ".kepler/hub.json",
        ".github/workflows/burn.yaml",
        "playtests/burn.yaml",
        "entities/burn.wasm",
        "entities/burn",
        "scripts/burn.rs",
        "block.toml",
    ] {
        let why = refused_manifest("entities/burn.yaml", bad);
        assert!(why.starts_with("block.toml: `adds`: "), "{bad}: {why}");
    }
}

#[test]
fn a_manifest_says_only_what_it_may() {
    for (from, to, part) in [
        ("\"acid\"", "\"Acid\"", "`name` starts"),
        ("\"acid\"", "\"../acid\"", "`name` starts"),
        ("\"acid\"", "\"--from\"", "`name` starts"),
        ("\"acid\"", "\"nul\"", "`name` starts"),
        ("\"acid\"", "\"\"", "`name` starts"),
        ("\"1.0.0\"", "\"1.0\"", "`version` is three"),
        ("\"1.0.0\"", "\"1.0.0.0\"", "`version` is three"),
        ("\"1.0.0\"", "\"+1.0.0\"", "`version` is three"),
        ("\"1.0.0\"", "\"1.0.99999999999\"", "`version` is three"),
        ("burns.", "\\u001b[2Jburns.", "`about` is one line"),
        ("\"MIT\"", "\" \"", "`license` is one line"),
        (
            "name = \"acid\"",
            "name = \"acid\"\nrun = \"rm\"",
            "unknown field `run`",
        ),
        ("license = \"MIT\"", "", "missing field `license`"),
        (
            "into = \"scene\"",
            "into = \"effect\"",
            "unknown variant `effect`",
        ),
        ("\"regions\"", "\"regions/0/tags\"", "`list` is a key"),
        ("radius = 4", "radius = nan", "isn't finite"),
        ("radius = 4", "radius = 2026-01-01", "a date"),
        ("name = \"acid\"", "name = ", "block.toml: "),
        (
            "\"entities/hot.yaml\"",
            "\"entities/burn.yaml\"",
            "is already there",
        ),
        (
            "\"entities/hot.yaml\"",
            "\"entities/Burn.yaml\"",
            "as entities/burn.yaml",
        ),
        (
            "\"entities/hot.yaml\"",
            "\"entities/burn.yaml/a.yaml\"",
            "is already there",
        ),
    ] {
        let why = refused_manifest(from, to);
        assert!(why.contains(part), "{to}: {why}");
    }
}

#[test]
fn a_block_has_exactly_the_files_that_it_lists() {
    assert_eq!(refused("block.toml", None), "it has no block.toml");
    assert_eq!(
        refused("KB.md", None),
        "it has no KB.md, which says how to use it"
    );
    assert_eq!(
        refused("entities/hot.yaml", None),
        "`adds` has entities/hot.yaml, and there is no such file"
    );
    assert_eq!(
        refused("build.rs", Some("")),
        "\"build.rs\" isn't in `adds`"
    );
    assert_eq!(
        refused("entities/x.yaml", Some("")),
        "\"entities/x.yaml\" isn't in `adds`"
    );
    let why = refused("playtests/walk.json", Some("{ \"steps\": 1 }"));
    assert!(
        why.starts_with("playtests/walk.json: it isn't a playtest: "),
        "{why}"
    );
    let why = refused("entities/burn.yaml", Some("name: Burn\n"));
    assert!(why.starts_with("entities/burn.yaml: "), "{why}");
    // A few such lines can stand for gigabytes.
    let bomb = "a: &a [x, x]\nb: &b [*a, *a]\nc: [*b, *b]\n";
    let why = refused("entities/burn.yaml", Some(bomb));
    assert_eq!(
        why,
        "entities/burn.yaml: a block can't use anchors and aliases"
    );
    // A license is fine.
    let mut files = acid();
    files.insert("LICENSE".into(), "MIT".into());
    assert!(Block::from_files(files).is_ok());
}

#[test]
fn everything_has_a_limit() {
    let why = refused("entities/burn.yaml", Some(&"#".repeat(MAX_FILE + 1)));
    assert!(why.contains("more than 1048576 bytes"), "{why}");
    let why = refused("KB.md", Some(&"#".repeat(MAX_TOTAL)));
    assert_eq!(why, "it has more than 8 MiB");
    let long = format!("{ACID}#{}", "#".repeat(MAX_MANIFEST));
    assert_eq!(
        refused("block.toml", Some(&long)),
        "block.toml: it has more than 64 KiB"
    );

    let names: String = (0..=MAX_FILES)
        .map(|i| format!("\"entities/{i}.yaml\","))
        .collect();
    let why = refused_manifest("adds = [", &format!("adds = [{names}"));
    assert!(why.contains("it adds more than 256 files"), "{why}");
    let entry = "\n[[insert]]\ninto = \"scene\"\nlist = \"regions\"\nvalue = 1\n";
    let why = refused(
        "block.toml",
        Some(&(ACID.to_owned() + &entry.repeat(MAX_INSERTS))),
    );
    assert_eq!(why, "block.toml: it has more than 32 `insert`");
    let names = "\"Health\",".repeat(5_000);
    let why = refused_manifest("attributes = [", &format!("attributes = [{names}"));
    assert_eq!(
        why,
        "block.toml: `needs.attributes` has more than 256 names"
    );
    let why = refused_manifest(
        "value = \"Zone.Hot\"",
        &format!("value = {}", "[".repeat(50_000)),
    );
    assert!(why.starts_with("block.toml: "), "{why}");
}

#[test]
fn a_block_and_a_game_in_folders_give_the_same() {
    let root = folder("add-folders");
    write(&root.join("acid"), &acid());
    fs::write(root.join("acid/.DS_Store"), [0xff]).unwrap();
    write(&root.join("game"), &game());
    fs::write(root.join("game/entities/icon.png"), [0xff]).unwrap();
    let block = Block::read(&root.join("acid")).unwrap();
    fs::remove_file(root.join("game/entities/icon.png")).unwrap();

    let before = Game::read(&root.join("game")).unwrap();
    let new = add(&block, &before, &origin(), &walker()).unwrap();
    assert_eq!(new, plan(acid(), game(), &walker()).unwrap());
    before.write(&root.join("game"), &new).unwrap();
    let mut expected = game();
    expected.extend(texts(&new));
    assert_eq!(read(&root.join("game")), expected);

    let after = Game::read(&root.join("game")).unwrap();
    let why = add(&block, &after, &origin(), &walker())
        .unwrap_err()
        .to_string();
    assert_eq!(
        why,
        "the game already has `acid`. Use `kepler block update acid`"
    );
}

#[test]
fn a_folder_with_too_much_in_it_is_refused_early() {
    let root = folder("add-large");
    write(&root, &acid());
    // It has no blocks on the disk, so this is quick.
    let file = fs::File::create(root.join("entities/large.yaml")).unwrap();
    file.set_len(1 << 40).unwrap();
    let why = Block::read(&root).unwrap_err().to_string();
    assert_eq!(why, "entities/large.yaml: it has more than 1048576 bytes");
    fs::write(root.join("entities/large.yaml"), [0xff]).unwrap();
    let why = Block::read(&root).unwrap_err().to_string();
    assert_eq!(why, "entities/large.yaml: it isn't UTF-8");
    fs::create_dir(root.join("many")).unwrap();
    for i in 0..4 * MAX_FILES {
        fs::create_dir(root.join(format!("many/{i}"))).unwrap();
    }
    let why = Block::read(&root).unwrap_err().to_string();
    assert_eq!(why, "it has more than 1024 files and folders");
}

#[test]
fn a_game_that_changed_in_the_meantime_stays_as_it_is() {
    let root = folder("add-raced");
    write(&root, &game());
    let before = Game::read(&root).unwrap();
    let new = plan(acid(), game(), &walker()).unwrap();

    for (name, text) in [
        ("entities/scene.yaml", "name: Other"),
        ("entities/burn.yaml", ""),
    ] {
        fs::write(root.join(name), text).unwrap();
        let now = read(&root);
        let why = before.write(&root, &new).unwrap_err().to_string();
        assert!(
            why.starts_with(name) && why.contains("in the meantime"),
            "{why}"
        );
        assert_eq!(read(&root), now);
        fs::write(root.join("entities/scene.yaml"), SCENE).unwrap();
    }
}

#[test]
fn a_plan_is_refused_if_a_file_changed_that_it_only_depends_on() {
    let root = folder("add-stale");
    let block = Block::from_files(acid()).unwrap();
    let health = VITALS.replace("Health", "Energy");
    // Without the needed attribute, without its file, and with a new file that has the same effect.
    for (name, text) in [
        ("entities/vitals.yaml", Some(health.as_str())),
        ("entities/vitals.yaml", None),
        ("entities/fire.yaml", Some(BURN)),
    ] {
        fs::remove_dir_all(&root).unwrap();
        write(&root, &game());
        let before = Game::read(&root).unwrap();
        let new = add(&block, &before, &origin(), &walker()).unwrap();
        assert!(!new.texts.contains_key(name));
        match text {
            Some(text) => fs::write(root.join(name), text).unwrap(),
            None => fs::remove_file(root.join(name)).unwrap(),
        }
        let now = read(&root);
        let why = before.write(&root, &new).unwrap_err().to_string();
        assert_eq!(
            why,
            format!("{name}: somebody changed it in the meantime. Try again")
        );
        assert_eq!(read(&root), now);
    }

    // What no plan depends on can change, but nothing may be in the way, also in other letters.
    fs::remove_dir_all(&root).unwrap();
    write(&root, &game());
    let before = Game::read(&root).unwrap();
    let new = add(&block, &before, &origin(), &walker()).unwrap();
    fs::write(root.join("entities/icon.png"), [0xff]).unwrap();
    fs::create_dir(root.join("entities/Burn.yaml")).unwrap();
    let why = before.write(&root, &new).unwrap_err().to_string();
    assert!(
        why.starts_with("entities/burn.yaml is already there as entities/Burn.yaml"),
        "{why}"
    );
    fs::remove_dir(root.join("entities/Burn.yaml")).unwrap();
    before.write(&root, &new).unwrap();
}

#[cfg(unix)]
mod links {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_block_with_a_link_is_refused() {
        for (from, link) in [
            ("/etc/passwd", "entities/burn.yaml"),
            ("../../acid", "playtests/deep"),
            ("nowhere", "KB.md"),
        ] {
            let root = folder("add-link");
            write(&root, &acid());
            let _ = fs::remove_file(root.join(link));
            symlink(from, root.join(link)).unwrap();
            let why = Block::read(&root).unwrap_err().to_string();
            assert_eq!(why, format!("{link:?} is a link or a device, not a file"));
        }
        let root = folder("add-link-to-block");
        write(&root.join("real"), &acid());
        symlink("real", root.join("acid")).unwrap();
        let why = Block::read(&root.join("acid")).unwrap_err().to_string();
        assert_eq!(why, "this isn't a folder");
    }

    #[test]
    fn nothing_is_written_through_a_link_of_the_game() {
        let root = folder("add-game-link");
        fs::create_dir(root.join("outside")).unwrap();
        write(&root.join("game"), &game());
        symlink(
            "../../outside/burn.yaml",
            root.join("game/entities/burn.yaml"),
        )
        .unwrap();
        let game = Game::read(&root.join("game")).unwrap();
        let block = Block::from_files(acid()).unwrap();
        let why = add(&block, &game, &origin(), &walker())
            .unwrap_err()
            .to_string();
        assert_eq!(why, "entities/burn.yaml is already there");

        // One that comes after the look at the game.
        fs::remove_file(root.join("game/entities/burn.yaml")).unwrap();
        let game = Game::read(&root.join("game")).unwrap();
        let new = add(&block, &game, &origin(), &walker()).unwrap();
        symlink("../outside", root.join("game/playtests")).unwrap();
        let why = game
            .write(&root.join("game"), &new)
            .unwrap_err()
            .to_string();
        assert_eq!(why, "`playtests` isn't a folder");
        assert!(read(&root.join("outside")).is_empty());

        let why = Game::read(&root.join("game")).unwrap_err().to_string();
        assert_eq!(why, "`playtests` isn't a folder");
    }

    #[test]
    fn a_disk_that_fails_gets_its_files_back() {
        use std::os::unix::fs::PermissionsExt;
        let root = folder("add-failed");
        write(&root, &game());
        fs::create_dir(root.join("playtests")).unwrap();
        let before = Game::read(&root).unwrap();
        let new = plan(acid(), game(), &walker()).unwrap();
        // The files of `entities/` come before those of `playtests/`.
        let allow = |mode| {
            let mode = fs::Permissions::from_mode(mode);
            fs::set_permissions(root.join("playtests"), mode).unwrap();
        };
        allow(0o500);
        let result = as_anybody(|| before.write(&root, &new));
        allow(0o700);
        let why = result.unwrap_err().to_string();
        assert!(why.starts_with("playtests/walk.json: "), "{why}");
        assert_eq!(read(&root), game());
    }
}

/// Runs `f` without the right of root to write in any folder, so that root, too, finds a folder that
/// it may only read. The nightly gate runs as root.
#[cfg(target_os = "linux")]
fn as_anybody<T>(f: impl FnOnce() -> T) -> T {
    use rustix::thread::{CapabilitySet, capabilities, set_capabilities};
    // Only this thread, and only its effective set: the right comes back below.
    let all = capabilities(None).unwrap();
    let mut fewer = all;
    fewer.effective.remove(CapabilitySet::DAC_OVERRIDE);
    set_capabilities(None, fewer).unwrap();
    let result = f();
    set_capabilities(None, all).unwrap();
    result
}

#[cfg(all(unix, not(target_os = "linux")))]
fn as_anybody<T>(f: impl FnOnce() -> T) -> T {
    f()
}

/// A hub that writes a mark at the top of each YAML document, and JSON on one line. Twice is the same
/// as once.
fn marked(name: &str, text: &str) -> Option<String> {
    const MARK: &str = "# hub\n";
    if name.ends_with(".json") {
        return serde_json::from_str::<serde_json::Value>(text)
            .ok()
            .map(|v| v.to_string());
    }
    (!text.contains("# broken")).then(|| match text.starts_with(MARK) {
        true => text.into(),
        false => format!("{MARK}{text}"),
    })
}

#[test]
fn a_game_in_a_hub_gets_documents_in_its_form_and_a_copy_it_can_keep() {
    let block = Block::from_files(acid()).unwrap();
    let in_hub = Game::through_hub(game(), marked);
    let plan = add(&block, &in_hub, &origin(), &walker()).unwrap();
    let texts = texts(&plan);
    assert!(texts["entities/burn.yaml"].starts_with("# hub\nkind: GameplayEffect"));
    assert_eq!(
        texts["playtests/walk.json"],
        r#"{"steps":[{"advance":1.0}]}"#
    );
    // A hub keeps text files as they are, and the rest of the copy in `origin.json`.
    let copy: Vec<_> = texts.keys().filter(|f| f.starts_with("blocks/")).collect();
    assert_eq!(copy, ["blocks/acid/KB.md", "blocks/acid/origin.json"]);
    assert!(texts["blocks/acid/origin.json"].contains("\"block.toml\": "));

    let mut after = game();
    after.extend(texts);
    let kept = Game::through_hub(after.clone(), marked)
        .kept("acid")
        .unwrap();
    assert_eq!(kept.origin, origin());
    let done = kepler_blocks::update(
        &block,
        &Game::through_hub(after, marked),
        &origin(),
        &BTreeMap::new(),
    );
    assert!(done.unwrap().plan.edits.is_empty());

    let mut broken = acid();
    broken.insert("entities/hot.yaml".into(), format!("# broken\n{HOT}"));
    let why = add(
        &Block::from_files(broken).unwrap(),
        &in_hub,
        &origin(),
        &walker(),
    )
    .unwrap_err();
    assert_eq!(why.to_string(), "entities/hot.yaml: the hub can't read it");
}
