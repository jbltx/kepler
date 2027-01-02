//! Updates a block in a game that changed it, and gets blocks from git repositories.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use kepler_blocks::{
    Block, Conflict, Edit, Game, NotUpdated, Origin, Registry, Side, Targets, Update, Version, add,
    update,
};

use kepler_content::MAX_TEXT;

type Files = BTreeMap<String, String>;

const VITALS: &str = "kind: AttributeSet\nname: Vitals\nattributes:\n  - name: Health\n    \
                      defaultBaseValue: 100\n";
const SCENE: &str = "kind: Scene\nname: Cave\nplacements: []\n";
const BURN: &str = "# Hot
kind: GameplayEffect
name: Burn
durationPolicy: Infinite
period:
  period: 1
modifiers:
  - attribute: Health
    operation: Add
    magnitude:
      type: ScalableFloat
      value: -5
";
const CURVE: &str = "kind: Curve\nname: Heat\npoints:\n  - { in: 1, out: 1 }\n";
const WALK: &str = r#"{ "steps": [{ "advance": 1.0 }] }"#;
const ACID: &str = r#"
name = "acid"
version = "1.0.0"
about = "Ground that burns."
license = "MIT"
adds = ["entities/burn.yaml", "entities/heat.yaml", "playtests/walk.json"]

[[insert]]
into = "scene"
list = "regions"
value = { name = "Pit", shape = "Sphere", origin = [0, 0, 9], radius = 4, appliedEffects = ["Burn"] }
"#;

fn files(list: &[(&str, &str)]) -> Files {
    let list = list.iter();
    list.map(|(name, text)| ((*name).into(), (*text).into()))
        .collect()
}

fn acid() -> Files {
    files(&[
        ("block.toml", ACID),
        ("KB.md", "# Acid\n"),
        ("entities/burn.yaml", BURN),
        ("entities/heat.yaml", CURVE),
        ("playtests/walk.json", WALK),
    ])
}

fn origin(from: &str) -> Origin {
    Origin {
        from: from.into(),
        commit: None,
    }
}

/// The next version, with parts of its files changed. The version changes too.
fn next(changes: &[(&str, &str, &str)]) -> Files {
    let mut files = acid();
    for (name, from, to) in [("block.toml", "1.0.0", "1.1.0")].iter().chain(changes) {
        change(&mut files, name, from, to);
    }
    files
}

fn change(files: &mut Files, name: &str, from: &str, to: &str) {
    let text = files.get_mut(name).unwrap();
    assert!(text.contains(from), "{name} has no {from:?}");
    *text = text.replacen(from, to, 1);
}

/// What a plan makes of the files of a game.
fn after(mut game: Files, texts: &BTreeMap<String, Option<String>>) -> Files {
    for (name, text) in texts {
        match text {
            Some(text) => game.insert(name.clone(), text.clone()),
            None => game.remove(name),
        };
    }
    game
}

/// A game with the first version.
fn game() -> Files {
    game_with(acid())
}

fn game_with(block: Files) -> Files {
    let game = files(&[
        ("entities/vitals.yaml", VITALS),
        ("entities/scene.yaml", SCENE),
    ]);
    let block = Block::from_files(block).unwrap();
    let old = Game::new(game.clone());
    let plan = add(&block, &old, &origin("old"), &Targets::default()).unwrap();
    after(game, &plan.texts)
}

fn try_update(block: Files, game: &Files, sides: &[(&str, Side)]) -> Result<Update, NotUpdated> {
    let sides = sides.iter().map(|(file, side)| ((*file).into(), *side));
    let block = Block::from_files(block).unwrap();
    update(
        &block,
        &Game::new(game.clone()),
        &origin("new"),
        &sides.collect(),
    )
}

fn conflicts(block: Files, game: &Files) -> Vec<Conflict> {
    match try_update(block, game, &[]) {
        Err(NotUpdated::Conflicts(all)) => all,
        other => panic!("{other:?}"),
    }
}

fn refused(block: Files, game: &Files) -> String {
    match try_update(block, game, &[]) {
        Err(NotUpdated::Refused(why)) => why.to_string(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_update_keeps_what_the_game_changed() {
    let mut game = game();
    change(&mut game, "entities/burn.yaml", "value: -5", "value: -9");
    change(&mut game, "entities/scene.yaml", "radius: 4", "radius: 6");
    let new = next(&[
        ("entities/burn.yaml", "# Hot\n", "# Very hot\n"),
        ("entities/heat.yaml", "out: 1", "out: 2"),
        ("block.toml", "radius = 4", "radius = 5"),
    ]);
    let done = try_update(new.clone(), &game, &[]).unwrap();
    assert_eq!(
        (done.from, done.to),
        (Version([1, 0, 0]), Version([1, 1, 0]))
    );
    assert_eq!(done.kept, ["entities/burn.yaml"]);
    // The region is the game's by now, so somebody has to look at it.
    let inserts: Vec<_> = done.inserts.iter().map(|insert| &insert.list[..]).collect();
    assert_eq!(inserts, ["regions"]);

    let mut updated = after(game.clone(), &done.plan.texts);
    let burn = BURN.replace("# Hot", "# Very hot").replace("-5", "-9");
    assert_eq!(updated["entities/burn.yaml"], burn);
    assert!(updated["entities/heat.yaml"].contains("out: 2"));
    assert_eq!(updated["entities/scene.yaml"], game["entities/scene.yaml"]);
    let kept = Game::new(updated.clone()).kept("acid").unwrap();
    assert_eq!(
        (kept.block, kept.origin),
        (Block::from_files(new.clone()).unwrap(), origin("new"))
    );

    // Again, there is nothing to do.
    assert!(
        try_update(new, &updated, &[])
            .unwrap()
            .plan
            .texts
            .is_empty()
    );
    // And the next one compares with this version, not with the first.
    let mut third = next(&[("entities/burn.yaml", "# Hot\n", "# Very hot\n")]);
    change(&mut third, "block.toml", "1.1.0", "2.0.0");
    let done = try_update(third, &updated, &[]).unwrap();
    updated = after(updated, &done.plan.texts);
    assert_eq!(updated["entities/burn.yaml"], burn);
    assert_eq!(updated["entities/heat.yaml"], CURVE);
}

#[test]
fn a_conflict_changes_nothing_until_somebody_picks_a_side() {
    let mut game = game();
    change(&mut game, "entities/burn.yaml", "value: -5", "value: -9");
    change(&mut game, "entities/burn.yaml", "# Hot", "# Mine");
    let new = next(&[("entities/burn.yaml", "value: -5", "value: -7")]);
    let conflict = Conflict {
        bytes: false,
        file: "entities/burn.yaml".into(),
        line: Some(12),
        mine: Some("      value: -9\n".into()),
        theirs: Some("      value: -7\n".into()),
    };
    assert_eq!(conflicts(new.clone(), &game), [conflict]);
    for (side, kept) in [(Side::Mine, true), (Side::Theirs, false)] {
        let done = try_update(new.clone(), &game, &[("entities/burn.yaml", side)]).unwrap();
        let updated = after(game.clone(), &done.plan.texts);
        let from = if kept { &game } else { &new };
        assert_eq!(updated["entities/burn.yaml"], from["entities/burn.yaml"]);
        assert_eq!(done.kept.is_empty(), !kept);
    }
    let result = try_update(new, &game, &[("entities/bun.yaml", Side::Mine)]);
    let why = result.unwrap_err().to_string();
    assert_eq!(why, "`acid` has no file \"entities/bun.yaml\"");
}

#[test]
fn files_come_and_go() {
    // The new version has no curve, and another one under a name that differs only in case.
    let mut new = next(&[("block.toml", "entities/heat.yaml", "entities/Heat.yaml")]);
    let curve = new.remove("entities/heat.yaml").unwrap();
    new.insert("entities/Heat.yaml".into(), curve.clone());
    let done = try_update(new.clone(), &game(), &[]).unwrap();
    let place = |wanted: &str| {
        let mut edits = done.plan.edits.iter();
        edits.position(|edit| match edit {
            Edit::File { path, .. } | Edit::Bytes { path, .. } | Edit::Remove { path } => {
                path.doc() == wanted
            }
            Edit::Value(_) => false,
        })
    };
    assert!(place("entities/heat.yaml").unwrap() < place("entities/Heat.yaml").unwrap());
    let root = folder("update-case");
    write(&root, &game());
    Game::read(&root).unwrap().write(&root, &done.plan).unwrap();
    assert!(Game::read(&root).unwrap().kept("acid").is_ok());
    let names = fs::read_dir(root.join("entities")).unwrap();
    let names: Vec<_> = names.map(|e| e.unwrap().file_name()).collect();
    assert!(
        names.iter().any(|name| name == "Heat.yaml") && names.len() == 4,
        "{names:?}"
    );

    // The game changed the one that goes away.
    let mut changed = game();
    change(&mut changed, "entities/heat.yaml", "out: 1", "out: 3");
    let all = conflicts(new, &changed);
    assert_eq!(all.len(), 1);
    assert_eq!((all[0].line, &all[0].theirs), (None, &None));

    // The game removed one that changes, or that stays as it is.
    let mut less = game();
    less.remove("entities/heat.yaml");
    let new = next(&[("entities/heat.yaml", "out: 1", "out: 2")]);
    assert_eq!(conflicts(new, &less)[0].mine, None);
    let done = try_update(next(&[]), &less, &[]).unwrap();
    assert!(!after(less, &done.plan.texts).contains_key("entities/heat.yaml"));

    // A new file has the name of one that the game has.
    let mut more = game();
    more.insert("playtests/run.json".into(), WALK.into());
    let mut new = next(&[("block.toml", "adds = [", "adds = [\"playtests/run.json\", ")]);
    new.insert("playtests/run.json".into(), "{ \"steps\": [] }".into());
    assert_eq!(conflicts(new, &more)[0].file, "playtests/run.json");
}

#[test]
fn an_update_leaves_a_file_alone_that_the_game_did_not_take() {
    let file = "entities/heat.yaml";
    // The second one has the text of the block, so only `origin.json` tells whose file it is.
    let other = CURVE.replace("out: 1", "out: 7");
    for own in [Some(other.as_str()), Some(CURVE), None] {
        let mut game = files(&[
            ("entities/vitals.yaml", VITALS),
            ("entities/scene.yaml", SCENE),
        ]);
        game.extend(own.map(|text| (file.into(), text.into())));
        let into = Targets {
            without: [file.to_owned()].into(),
            ..Targets::default()
        };
        let block = Block::from_files(acid()).unwrap();
        let plan = add(&block, &Game::new(game.clone()), &origin("old"), &into).unwrap();
        let mut game = after(game, &plan.texts);

        let changed = next(&[(file, "out: 1", "out: 2")]);
        let mut gone = next(&[
            ("block.toml", "1.1.0", "1.2.0"),
            ("block.toml", "\"entities/heat.yaml\", ", ""),
        ]);
        gone.remove(file);
        let back = next(&[("block.toml", "1.1.0", "1.3.0"), (file, "out: 1", "out: 3")]);
        for version in [changed, gone, back] {
            let update = try_update(version.clone(), &game, &[]).unwrap();
            assert!(!update.plan.texts.contains_key(file), "{own:?}");
            game = after(game, &update.plan.texts);
            assert_eq!(game.get(file).map(String::as_str), own);
            let kept = Game::new(game.clone()).kept("acid").unwrap();
            assert_eq!(kept.without, into.without);
            assert_eq!(kept.block, Block::from_files(version).unwrap());
        }

        let newest = next(&[("block.toml", "1.1.0", "1.4.0")]);
        for side in [Side::Mine, Side::Theirs] {
            let why = try_update(newest.clone(), &game, &[(file, side)]).unwrap_err();
            assert!(why.to_string().contains("left out"), "{why}");
        }
    }
}

#[test]
fn a_new_file_that_the_game_already_has_stays_the_games() {
    let file = "playtests/run.json";
    let with = |version: &str, text: &str| {
        let mut new = next(&[
            ("block.toml", "1.1.0", version),
            ("block.toml", "adds = [", "adds = [\"playtests/run.json\", "),
        ]);
        new.insert(file.into(), text.into());
        new
    };
    let other = WALK.replace("1.0", "2.0");
    let newer = WALK.replace("1.0", "3.0");
    // The text of the game, the side, and whether the file is the block's afterwards.
    for (own, sides, given) in [
        (WALK, vec![], false),
        (WALK, vec![(file, Side::Mine)], false),
        (other.as_str(), vec![(file, Side::Mine)], false),
        (WALK, vec![(file, Side::Theirs)], true),
        (other.as_str(), vec![(file, Side::Theirs)], true),
    ] {
        let mut game = game();
        game.insert(file.into(), own.into());
        let update = try_update(with("1.1.0", WALK), &game, &sides).unwrap();
        assert_eq!(update.kept.contains(&file.to_owned()), !given);
        let game = after(game, &update.plan.texts);
        let expected = if given { WALK } else { own };
        assert_eq!(game[file], expected);
        let kept = Game::new(game.clone()).kept("acid").unwrap();
        assert_eq!(kept.without.contains(file), !given);

        let changed = try_update(with("1.2.0", &newer), &game, &[]).unwrap();
        let changed = after(game.clone(), &changed.plan.texts);
        assert_eq!(changed[file], if given { &newer } else { own });
        let gone = next(&[("block.toml", "1.1.0", "1.3.0")]);
        let gone = try_update(gone, &game, &[]).unwrap();
        let gone = after(game, &gone.plan.texts);
        assert_eq!(gone.get(file).map(String::as_str), (!given).then_some(own));
    }
}

#[test]
fn an_origin_from_before_the_list_of_left_out_files_still_works() {
    let mut game = game();
    let file = "blocks/acid/origin.json";
    let written: serde_json::Value = serde_json::from_str(&game[file]).unwrap();
    let old = serde_json::json!({ "from": "old", "sha256": written["sha256"] });
    game.insert(file.into(), old.to_string());
    let kept = Game::new(game.clone()).kept("acid").unwrap();
    assert_eq!((kept.origin, kept.without), (origin("old"), [].into()));

    let new = next(&[("entities/heat.yaml", "out: 1", "out: 2")]);
    let update = try_update(new.clone(), &game, &[]).unwrap();
    let game = after(game, &update.plan.texts);
    assert_eq!(game["entities/heat.yaml"], new["entities/heat.yaml"]);
}

#[test]
fn an_update_that_can_not_work_is_refused() {
    let new = next(&[]);
    let mut changed = game();
    change(&mut changed, "blocks/acid/KB.md", "Acid", "Water");
    let why = refused(new.clone(), &changed);
    assert!(
        why.starts_with("somebody changed a file in blocks/acid/"),
        "{why}"
    );

    let mut none = game();
    none.remove("blocks/acid/origin.json");
    assert_eq!(refused(new.clone(), &none), "the game has no `acid`");

    let done = try_update(new, &game(), &[]).unwrap();
    let newer = after(game(), &done.plan.texts);
    let why = refused(acid(), &newer);
    assert_eq!(
        why,
        "the game has 1.1.0 of `acid`, which is newer than 1.0.0"
    );

    let why = refused(
        next(&[("entities/burn.yaml", "name: Burn", "name: Fire")]),
        &game(),
    );
    assert!(
        why.starts_with("with this update: entities/scene.yaml"),
        "{why}"
    );
    let needy = next(&[(
        "block.toml",
        "[[insert]]",
        "[needs]\ntags = [\"State.Dead\"]\n[[insert]]",
    )]);
    assert!(refused(needy, &game()).contains("needs the tag \"State.Dead\""));
}

#[test]
fn an_update_never_leaves_a_game_that_can_not_be_read_again() {
    // Each side is small enough, but not both changes together.
    let walk = "{\n\"steps\": []\n}\n";
    let mut old = acid();
    old.insert("playtests/walk.json".into(), walk.into());
    let mut game = game_with(old);
    let blank = " ".repeat(MAX_TEXT - walk.len() - 1);
    game.insert("playtests/walk.json".into(), format!("{blank}\n{walk}"));
    let mut new = next(&[]);
    new.insert("playtests/walk.json".into(), format!("{walk}\n"));
    let why = refused(new, &game);
    let limit = format!("playtests/walk.json: it would have more than {MAX_TEXT} bytes");
    assert_eq!(why, limit);

    // One more file, and there are too many.
    let mut game = game_with(acid());
    let there = game.keys().filter(|name| name.starts_with("playtests/"));
    for i in there.count()..100_000 {
        game.insert(format!("playtests/{i}.json"), String::new());
    }
    let mut new = next(&[("block.toml", "adds = [", "adds = [\"playtests/run.json\", ")]);
    new.insert("playtests/run.json".into(), WALK.into());
    let why = refused(new, &game);
    assert_eq!(
        why,
        "`playtests` would have more than 100000 files and folders"
    );
    assert!(try_update(next(&[]), &game, &[]).is_ok());
}

#[test]
fn a_merged_playtest_must_still_be_one() {
    const LONG_WALK: &str = "{\n  \"steps\": [\n    { \"advance\": 1.0 },\n    { \"observe\": \"a\" },\n    { \"advance\": 1.0 }\n  ]\n}\n";
    let mut block = acid();
    block.insert("playtests/walk.json".into(), LONG_WALK.into());
    let mut game = game_with(block.clone());
    // Each side gives the playtest a seed, at another place. Together it has two.
    let mine = LONG_WALK.replacen("{\n", "{\n  \"seed\": \"0000000000000001\",\n", 1);
    game.insert("playtests/walk.json".into(), mine);
    let mut new = block.clone();
    change(&mut new, "block.toml", "1.0.0", "1.1.0");
    let theirs = LONG_WALK.replacen("  ]\n", "  ],\n  \"seed\": \"0000000000000002\"\n", 1);
    new.insert("playtests/walk.json".into(), theirs);
    let why = refused(new, &game);
    assert!(
        why.starts_with("playtests/walk.json: with this update it isn't a playtest: "),
        "{why}"
    );
}

#[test]
fn an_update_is_not_written_if_the_game_changed_since() {
    let root = folder("update-stale");
    let mut new = next(&[("block.toml", "entities/heat.yaml", "entities/Heat.yaml")]);
    let curve = new.remove("entities/heat.yaml").unwrap();
    new.insert("entities/Heat.yaml".into(), curve);
    let block = Block::from_files(new).unwrap();
    // One that the update removes, one that it only depends on, and one that it knows nothing of.
    for name in [
        "entities/heat.yaml",
        "entities/scene.yaml",
        "entities/mine.yaml",
    ] {
        fs::remove_dir_all(&root).unwrap();
        write(&root, &game());
        let before = Game::read(&root).unwrap();
        let done = update(&block, &before, &origin("new"), &BTreeMap::new()).unwrap();
        fs::write(root.join(name), "# theirs\n").unwrap();
        let why = before.write(&root, &done.plan).unwrap_err().to_string();
        assert_eq!(
            why,
            format!("{name}: somebody changed it in the meantime. Try again")
        );
        assert_eq!(fs::read_to_string(root.join(name)).unwrap(), "# theirs\n");
        let kept = Game::read(&root).unwrap().kept("acid").unwrap();
        assert_eq!(kept.origin, origin("old"));
    }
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

fn git(folder: &Path, args: &[&str]) -> String {
    let mut command = Command::new("git");
    // Without the settings of whoever runs the test.
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(["-c", "init.defaultBranch=main"])
        .arg("-C")
        .arg(folder)
        .args(args);
    let output = command.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap().trim().into()
}

/// A repository with the acid in `blocks/`, and its address.
fn repository(name: &str) -> (PathBuf, String) {
    let root = folder(name);
    write(&root.join("blocks/acid"), &acid());
    git(&root, &["init", "--quiet"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "--quiet", "-m", "acid"]);
    let address = format!("file://{}", root.display());
    (root, address)
}

#[test]
fn a_repository_is_a_registry() {
    let (root, address) = repository("update-git");
    // Nothing that comes with it runs.
    let ran = root.join("ran");
    let hook = root.join(".git/hooks/post-checkout");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, format!("#!/bin/sh\ntouch '{}'\n", ran.display())).unwrap();

    let registry = Registry::open(&address).unwrap();
    let first = git(&root, &["rev-parse", "HEAD"]);
    assert_eq!(registry.origin().commit.as_ref(), Some(&first));
    assert_eq!(registry.origin().from, address);
    assert_eq!(registry.names().unwrap(), ["acid"]);
    assert_eq!(
        registry.read("acid").unwrap(),
        Block::from_files(acid()).unwrap()
    );

    // The newest commit counts.
    let new = next(&[]);
    write(&root.join("blocks/acid"), &new);
    git(&root, &["commit", "--quiet", "-am", "more"]);
    let registry = Registry::open(&address).unwrap();
    assert_ne!(registry.origin().commit, Some(first));
    assert_eq!(
        registry.read("acid").unwrap(),
        Block::from_files(new).unwrap()
    );
    assert!(!ran.exists());
}

#[test]
fn a_registry_that_can_not_be_used_says_why() {
    let root = folder("update-registry");
    let missing = format!("file://{}", root.join("none").display());
    let why = Registry::open(&missing).err().unwrap().to_string();
    assert!(why.starts_with("git can't read the registry"), "{why}");
    let missing = root.join("none").display().to_string();
    let why = Registry::open(&missing).err().unwrap().to_string();
    assert_eq!(why, "there is no such folder");

    // Without `blocks`, the folder itself is the registry.
    write(&root.join("fire"), &acid());
    write(&root.join("acid"), &acid());
    fs::create_dir(root.join("empty")).unwrap();
    fs::write(root.join("README.md"), "").unwrap();
    let registry = Registry::open(root.to_str().unwrap()).unwrap();
    assert_eq!(registry.names().unwrap(), ["acid", "fire"]);
    let why = |name: &str| registry.read(name).unwrap_err().to_string();
    assert_eq!(
        why("fire"),
        "the block in the folder `fire` says that it is `acid`"
    );
    assert_eq!(why("water"), "there is no block `water`");
    for name in ["../acid", "acid/../acid", "", ".", "/acid", "Acid"] {
        assert!(
            why(name).ends_with("can't be the name of a block"),
            "{name}"
        );
    }
}

#[cfg(unix)]
#[test]
fn links_in_a_repository_lead_nowhere() {
    use std::os::unix::fs::symlink;
    let (root, address) = repository("update-git-links");
    let burn = root.join("blocks/acid/entities/burn.yaml");
    fs::remove_file(&burn).unwrap();
    symlink("/etc/passwd", &burn).unwrap();
    symlink("acid", root.join("blocks/fire")).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "--quiet", "-m", "links"]);
    let registry = Registry::open(&address).unwrap();
    assert_eq!(registry.names().unwrap(), ["acid"]);
    let why = registry.read("acid").unwrap_err().to_string();
    assert_eq!(
        why,
        "\"entities/burn.yaml\" is a link or a device, not a file"
    );
    let why = registry.read("fire").unwrap_err().to_string();
    assert_eq!(why, "this isn't a folder");

    fs::remove_dir_all(root.join("blocks")).unwrap();
    symlink("/etc", root.join("blocks")).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "--quiet", "-m", "a link"]);
    let why = Registry::open(&address).err().unwrap().to_string();
    assert_eq!(why, "its `blocks` isn't a folder");
}
