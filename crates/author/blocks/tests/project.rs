//! Blocks in a project: each one in `blocks/<name>/`, with its entry in `project.toml`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use kepler_blocks::{
    Block, Conflict, Game, NotUpdated, Origin, Plan, Side, Targets, Update, add, update,
};

type Files = BTreeMap<String, String>;

const PROJECT: &str = "# A cave.
name = \"cave\"
documents = [
    \"entities\", # the cave itself
]
tick = [\"walk/Walk\"]

[[blocks]]
name = \"walk\"
path = \"blocks/walk\"

[presentation]
sounds = \"sounds.toml\"

# Who plays.
[[roles]]
name = \"watcher\"
";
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
const ACID: &str = r#"name = "acid"
version = "1.0.0"
about = "Ground that burns."
license = "MIT"
adds = ["entities/burn.yaml", "systems/heat/Cargo.toml", "systems/heat/src/lib.rs"]

[needs]
attributes = ["Health"]

[[insert]]
into = "scene"
list = "regions"
value = { name = "Pit", shape = "Sphere", origin = [0, 0, 9], radius = 4, appliedEffects = ["Burn"] }

[[system]]
name = "Heat"
crate = "heat"
"#;
const CARGO: &str = "[package]\nname = \"heat\"\nversion = \"1.0.0\"\nedition = \"2024\"\n\n\
                     [dependencies]\nkepler-sdk = { workspace = true }\n";
const LIB: &str = "//! Heat.\n";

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
        ("systems/heat/Cargo.toml", CARGO),
        ("systems/heat/src/lib.rs", LIB),
    ])
}

fn project() -> Files {
    files(&[
        ("project.toml", PROJECT),
        ("entities/vitals.yaml", VITALS),
        ("entities/cave.yaml", SCENE),
    ])
}

fn origin() -> Origin {
    Origin {
        from: "registry".into(),
        commit: None,
    }
}

fn block(files: Files) -> Block {
    Block::from_files(files).unwrap()
}

/// The texts of a project after a plan.
fn after(mut before: Files, plan: &Plan) -> Files {
    for (name, text) in &plan.texts {
        match text {
            Some(text) => drop(before.insert(name.clone(), text.clone())),
            None => drop(before.remove(name)),
        }
    }
    before
}

fn added() -> Files {
    let plan = add(
        &block(acid()),
        &Game::new(project()),
        &origin(),
        &Targets::default(),
    );
    after(project(), &plan.unwrap())
}

#[test]
fn the_block_goes_to_its_folder_and_into_project_toml() {
    let files = added();
    for (name, text) in acid() {
        assert_eq!(
            files.get(&format!("blocks/acid/{name}")),
            Some(&text),
            "{name}"
        );
        let came = files.get(&format!("blocks/.origin/acid/{name}"));
        assert_eq!(came, Some(&text), "{name}");
    }
    assert!(files.contains_key("blocks/.origin/acid/origin.json"));
    // Nothing of it in the project's own folders.
    assert!(!files.contains_key("entities/burn.yaml"));
    assert!(!files.contains_key("systems/heat/Cargo.toml"));
    // Its entry goes after the other blocks, and the comments stay.
    let expected = PROJECT
        .replace(
            "    \"entities\", # the cave itself\n",
            "    \"entities\", # the cave itself\n    \"blocks/acid/entities\",\n",
        )
        .replace(
            "tick = [\"walk/Walk\"]",
            "tick = [\"walk/Walk\", \"acid/Heat\"]",
        )
        .replace(
            "path = \"blocks/walk\"\n",
            "path = \"blocks/walk\"\n\n[[blocks]]\nname = \"acid\"\npath = \"blocks/acid\"\n\
             code = \"blocks/acid/systems/heat/Cargo.toml\"\nsystems = [\"Heat\"]\n",
        );
    assert_eq!(files["project.toml"], expected);
    // The entry of the scene goes where it did before.
    assert!(files["entities/cave.yaml"].contains("name: Pit"));
}

#[test]
fn a_block_that_is_there_is_refused_with_what_to_do() {
    let game = Game::new(added());
    let why = add(&block(acid()), &game, &origin(), &Targets::default());
    let why = why.unwrap_err().to_string();
    assert_eq!(
        why,
        "the game already has `acid`. Use `kepler block update acid`"
    );

    // Also one that project.toml names, with no copy yet.
    let mut files = project();
    let text = PROJECT.replace("\"walk\"", "\"acid\"");
    files.insert("project.toml".into(), text);
    let why = add(
        &block(acid()),
        &Game::new(files),
        &origin(),
        &Targets::default(),
    );
    let why = why.unwrap_err().to_string();
    assert!(
        why.starts_with("project.toml: blocks: the project already has a block `acid`"),
        "{why}"
    );
}

#[test]
fn what_the_block_needs_comes_from_any_folder_of_documents() {
    // The attribute is in a block of the project, not in its own folder.
    let mut files = project();
    let vitals = files.remove("entities/vitals.yaml").unwrap();
    files.insert("blocks/walk/entities/vitals.yaml".into(), vitals);
    let text = PROJECT.replace(
        "    \"entities\", # the cave itself\n",
        "    \"entities\", # the cave itself\n    \"blocks/walk/entities\",\n",
    );
    files.insert("project.toml".into(), text);
    let plan = add(
        &block(acid()),
        &Game::new(files.clone()),
        &origin(),
        &Targets::default(),
    );
    assert!(plan.is_ok(), "{plan:?}");

    files.remove("blocks/walk/entities/vitals.yaml");
    let why = add(
        &block(acid()),
        &Game::new(files),
        &origin(),
        &Targets::default(),
    );
    assert_eq!(
        why.unwrap_err().to_string(),
        "the block needs the attribute \"Health\", and the game has none"
    );
}

/// The next version: another burn, and a second system in its crate.
fn next() -> Files {
    let mut files = acid();
    let manifest =
        ACID.replace("1.0.0", "1.1.0") + "\n[[system]]\nname = \"Cool\"\ncrate = \"heat\"\n";
    files.insert("block.toml".into(), manifest);
    files.insert("entities/burn.yaml".into(), BURN.replace("-5", "-7"));
    files
}

fn updated(game: Files, sides: &[(&str, Side)]) -> Result<(Files, Update), NotUpdated> {
    let sides = sides.iter().map(|(file, side)| ((*file).to_owned(), *side));
    let game_of = Game::new(game.clone());
    let done = update(&block(next()), &game_of, &origin(), &sides.collect())?;
    Ok((after(game, &done.plan), done))
}

#[test]
fn an_update_keeps_what_the_project_changed_in_its_copy() {
    let mut game = added();
    let changed = BURN.replace("# Hot", "# Very hot");
    game.insert("blocks/acid/entities/burn.yaml".into(), changed);
    let (files, done) = updated(game, &[]).unwrap();
    let burn = &files["blocks/acid/entities/burn.yaml"];
    assert_eq!(
        *burn,
        BURN.replace("# Hot", "# Very hot").replace("-5", "-7")
    );
    assert_eq!(done.kept, ["blocks/acid/entities/burn.yaml"]);
    assert_eq!(
        files["blocks/.origin/acid/block.toml"],
        next()["block.toml"]
    );
    assert_eq!(files["blocks/acid/block.toml"], next()["block.toml"]);
    // The new system gets its place at the end of the tick.
    let project = &files["project.toml"];
    assert!(
        project.contains("tick = [\"walk/Walk\", \"acid/Heat\", \"acid/Cool\"]"),
        "{project}"
    );
    assert!(
        project.contains("systems = [\"Heat\", \"Cool\"]"),
        "{project}"
    );
    assert!(project.starts_with("# A cave.\n"), "{project}");

    // Once more changes nothing.
    let again = Game::new(files);
    let done = update(&block(next()), &again, &origin(), &BTreeMap::new()).unwrap();
    assert!(done.plan.edits.is_empty());
}

#[test]
fn a_clash_in_the_copy_is_reported_by_its_path_in_the_block() {
    let mut game = added();
    let changed = BURN.replace("-5", "-6");
    game.insert("blocks/acid/entities/burn.yaml".into(), changed);
    let Err(NotUpdated::Conflicts(all)) = updated(game.clone(), &[]) else {
        panic!("no conflict");
    };
    assert_eq!(
        all,
        [Conflict {
            file: "entities/burn.yaml".into(),
            line: Some(12),
            mine: Some("      value: -6\n".into()),
            theirs: Some("      value: -7\n".into()),
            bytes: false,
        }]
    );
    let (files, _) = updated(game.clone(), &[("entities/burn.yaml", Side::Mine)]).unwrap();
    let burn = &files["blocks/acid/entities/burn.yaml"];
    assert_eq!(*burn, BURN.replace("-5", "-6"));
    let (files, _) = updated(game, &[("entities/burn.yaml", Side::Theirs)]).unwrap();
    let burn = &files["blocks/acid/entities/burn.yaml"];
    assert_eq!(*burn, BURN.replace("-5", "-7"));
}

#[test]
fn only_a_block_that_came_through_add_is_updated() {
    let mut game = added();
    game.retain(|file, _| !file.starts_with("blocks/.origin/"));
    let Err(NotUpdated::Refused(why)) = updated(game, &[]) else {
        panic!("not refused");
    };
    assert_eq!(
        why.to_string(),
        "the project has no blocks/.origin/acid/origin.json, the block `acid` as it came. Only a \
         block that `kepler block add` brought can be updated"
    );
}

#[test]
fn an_update_refuses_a_copy_of_a_block_that_project_toml_lacks() {
    let mut game = added();
    game.insert("project.toml".into(), PROJECT.into());
    let Err(NotUpdated::Refused(why)) = updated(game, &[]) else {
        panic!("not refused");
    };
    assert!(
        why.to_string()
            .starts_with("project.toml: blocks: the project has no block `acid`"),
        "{why}"
    );
}

/// A new folder that goes away at the end.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let name = format!("kepler-blocks-project-{name}-{}", std::process::id());
        let root = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_project_on_disk_takes_a_block_and_its_update() {
    let folder = Folder::new("disk");
    let (root, registry) = (folder.0.join("cave"), folder.0.join("registry"));
    put(&root, &project());
    put(&registry.join("acid"), &acid());

    let game = Game::read(&root).unwrap();
    let acid = Block::read(&registry.join("acid")).unwrap();
    let plan = add(&acid, &game, &origin(), &Targets::default()).unwrap();
    game.write(&root, &plan).unwrap();
    // The copy is a block as it is.
    assert_eq!(Block::read(&root.join("blocks/acid")).unwrap(), acid);

    let game = Game::read(&root).unwrap();
    assert_eq!(game.blocks(), ["acid"]);
    assert_eq!(game.kept("acid").unwrap().block, acid);
    let done = update(&block(next()), &game, &origin(), &BTreeMap::new()).unwrap();
    game.write(&root, &done.plan).unwrap();
    let burn = fs::read_to_string(root.join("blocks/acid/entities/burn.yaml")).unwrap();
    assert_eq!(burn, BURN.replace("-5", "-7"));
}

fn put(root: &Path, files: &Files) {
    for (name, text) in files {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

/// The next version of acid, with its system in the crate `fire` in place of `heat`.
fn moved() -> Files {
    let mut files = acid();
    files.remove("systems/heat/Cargo.toml");
    files.remove("systems/heat/src/lib.rs");
    let manifest = ACID
        .replace("1.0.0", "1.1.0")
        .replace("systems/heat/", "systems/fire/")
        .replace("crate = \"heat\"", "crate = \"fire\"");
    files.insert("block.toml".into(), manifest);
    files.insert(
        "systems/fire/Cargo.toml".into(),
        CARGO.replace("heat", "fire"),
    );
    files.insert("systems/fire/src/lib.rs".into(), LIB.into());
    files
}

fn update_to(new: Files, game: &Files) -> Result<Files, NotUpdated> {
    let done = update(
        &block(new),
        &Game::new(game.clone()),
        &origin(),
        &BTreeMap::new(),
    )?;
    Ok(after(game.clone(), &done.plan))
}

#[test]
fn the_code_that_add_wrote_follows_the_crate_of_the_new_version() {
    let files = update_to(moved(), &added()).unwrap();
    let project = &files["project.toml"];
    assert!(
        project.contains("code = \"blocks/acid/systems/fire/Cargo.toml\"\n"),
        "{project}"
    );
    assert!(!project.contains("systems/heat"), "{project}");
    assert!(!files.contains_key("blocks/acid/systems/heat/Cargo.toml"));
    assert!(files.contains_key("blocks/acid/systems/fire/Cargo.toml"));
}

#[test]
fn a_code_that_the_project_changed_is_a_clash_with_another_crate() {
    let mut game = added();
    let project = game["project.toml"].replace("systems/heat/", "systems/warm/");
    game.insert("project.toml".into(), project.clone());
    let Err(NotUpdated::Conflicts(all)) = update_to(moved(), &game) else {
        panic!("no conflict");
    };
    let line = project.lines().position(|line| line.starts_with("code = "));
    assert_eq!(
        all,
        [Conflict {
            file: "project.toml".into(),
            line: line.map(|line| line + 1),
            mine: Some("code = \"blocks/acid/systems/warm/Cargo.toml\"\n".into()),
            theirs: Some("code = \"blocks/acid/systems/fire/Cargo.toml\"\n".into()),
            bytes: false,
        }]
    );

    // It agrees once the project names the new crate, and that stays.
    let agreed = project.replace("systems/warm/", "systems/fire/");
    game.insert("project.toml".into(), agreed.clone());
    let files = update_to(moved(), &game).unwrap();
    assert_eq!(files["project.toml"], agreed);
}

const MIST: &str = r#"name = "mist"
version = "1.0.0"
about = "Hot ground."
license = "MIT"
adds = ["entities/heat.yaml", "systems/heat/Cargo.toml", "systems/heat/src/lib.rs"]

[[system]]
name = "Heat"
crate = "heat"
"#;

fn mist(version: &str, tags: bool) -> Files {
    let mut manifest = MIST.replace("1.0.0", version);
    let mut files = files(&[
        ("KB.md", "# Mist\n"),
        ("systems/heat/Cargo.toml", CARGO),
        ("systems/heat/src/lib.rs", LIB),
    ]);
    if tags {
        let tags = "kind: TagRegistry\ntags:\n  - tag: Zone.Hot\n";
        files.insert("entities/heat.yaml".into(), tags.into());
    } else {
        manifest = manifest.replace("\"entities/heat.yaml\", ", "");
    }
    files.insert("block.toml".into(), manifest);
    files
}

#[test]
fn a_folder_of_documents_that_the_copy_lost_leaves_project_toml() {
    let plan = add(
        &block(mist("1.0.0", true)),
        &Game::new(project()),
        &origin(),
        &Targets::default(),
    );
    let game = after(project(), &plan.unwrap());
    assert!(game["project.toml"].contains("\"blocks/mist/entities\""));
    let files = update_to(mist("1.1.0", false), &game).unwrap();
    assert!(!files.contains_key("blocks/mist/entities/heat.yaml"));
    // Only that path goes: the project's own folder and its comment stay.
    let project = &files["project.toml"];
    assert!(
        project.contains("documents = [\n    \"entities\", # the cave itself\n]\n"),
        "{project}"
    );
}

#[test]
fn a_copy_without_the_crate_that_code_names_is_refused() {
    let without = Targets {
        without: ["systems/heat/Cargo.toml".to_owned()].into(),
        ..Targets::default()
    };
    let why = add(&block(acid()), &Game::new(project()), &origin(), &without);
    let why = why.unwrap_err().to_string();
    assert!(
        why.contains("blocks/acid/systems/heat/Cargo.toml: project.toml names it as the code"),
        "{why}"
    );
    assert!(why.contains("don't leave it out with --without"), "{why}");

    // Nor does an update leave project.toml naming a file that the copy lost.
    let mut game = added();
    game.remove("blocks/acid/systems/heat/Cargo.toml");
    let Err(NotUpdated::Refused(why)) = updated(game, &[]) else {
        panic!("not refused");
    };
    let why = why.to_string();
    assert!(
        why.contains("blocks/acid/systems/heat/Cargo.toml: project.toml names it"),
        "{why}"
    );
}

#[test]
fn a_comment_beside_the_code_stays() {
    let mut game = added();
    let code = "code = \"blocks/acid/systems/heat/Cargo.toml\"";
    let commented = game["project.toml"].replace(code, &format!("{code} # the heat"));
    game.insert("project.toml".into(), commented);
    // The same crate: the line stays as it is.
    let (files, _) = updated(game.clone(), &[]).unwrap();
    assert!(
        files["project.toml"].contains(&format!("{code} # the heat\n")),
        "{}",
        files["project.toml"]
    );
    // Another crate: the path changes, and the comment stays beside it.
    let files = update_to(moved(), &game).unwrap();
    let project = &files["project.toml"];
    assert!(
        project.contains("code = \"blocks/acid/systems/fire/Cargo.toml\" # the heat\n"),
        "{project}"
    );
}

#[test]
fn a_new_line_in_a_list_takes_no_comment_of_the_one_before() {
    let mut game = project();
    let project = PROJECT.replace(
        "    \"entities\", # the cave itself\n",
        "    # Ours.\n    \"entities\",\n",
    );
    game.insert("project.toml".into(), project.clone());
    let plan = add(
        &block(acid()),
        &Game::new(game.clone()),
        &origin(),
        &Targets::default(),
    );
    let files = after(game, &plan.unwrap());
    let project = &files["project.toml"];
    assert!(
        project.contains(
            "documents = [\n    # Ours.\n    \"entities\",\n    \"blocks/acid/entities\",\n]\n"
        ),
        "{project}"
    );
}

/// A comment that ends a list written from its first line doesn't take in what comes after it.
#[test]
fn a_comment_at_the_end_of_a_list_takes_in_no_folder() {
    let documents = |files: &Files| -> Vec<String> {
        let project: toml_edit::DocumentMut = files["project.toml"].parse().unwrap();
        let list = project["documents"].as_array().unwrap();
        list.iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect()
    };
    let list = "documents = [\n    \"entities\", # the cave itself\n]";
    assert!(PROJECT.contains(list));
    for ours in [
        "\"entities\", # ours\n",
        "\"entities\" # ours\n",
        " # none yet\n",
    ] {
        let mut game = project();
        let text = PROJECT.replace(list, &format!("documents = [{ours}]"));
        game.insert("project.toml".into(), text);
        let before = documents(&game);
        let plan = add(
            &block(mist("1.0.0", true)),
            &Game::new(game.clone()),
            &origin(),
            &Targets::default(),
        );
        let game = after(game, &plan.unwrap());
        let mut with = before.clone();
        with.push("blocks/mist/entities".into());
        assert_eq!(documents(&game), with, "{}", game["project.toml"]);

        // And out again, also with another folder after it on the same line.
        let files = update_to(mist("1.1.0", false), &game).unwrap();
        assert_eq!(documents(&files), before, "{}", files["project.toml"]);
        let mut more = game.clone();
        let text = game["project.toml"].replace(
            "\"blocks/mist/entities\"",
            "\"blocks/mist/entities\", \"more\"",
        );
        more.insert("project.toml".into(), text);
        let files = update_to(mist("1.1.0", false), &more).unwrap();
        let mut left = before;
        left.push("more".into());
        assert_eq!(documents(&files), left, "{}", files["project.toml"]);
        assert!(files["project.toml"].contains("# "), "the comment stays");
    }
}

/// The project plays the block with its own crate. A version with the same crate as before has
/// nothing against that.
#[test]
fn a_code_that_the_project_changed_stays_if_the_block_kept_its_crate() {
    let mut game = added();
    let own = game["project.toml"].replace("blocks/acid/systems/heat/Cargo.toml", "own/Cargo.toml");
    game.insert("project.toml".into(), own);
    let (files, _) = updated(game, &[]).unwrap();
    let project = &files["project.toml"];
    assert!(project.contains("code = \"own/Cargo.toml\"\n"), "{project}");
}

#[test]
fn a_copy_under_another_name_is_refused() {
    let mut game = added();
    let text = game["blocks/acid/block.toml"].replace("name = \"acid\"", "name = \"tar\"");
    game.insert("blocks/acid/block.toml".into(), text);
    // The name is beside the version, which the update changes, so the project says whose it wants.
    let Err(NotUpdated::Refused(why)) = updated(game, &[("block.toml", Side::Mine)]) else {
        panic!("not refused");
    };
    let why = why.to_string();
    assert!(
        why.contains("blocks/acid/block.toml: name: the copy says `tar`"),
        "{why}"
    );
}

/// What `kepler block add` says about a project.toml with this in place of that.
fn refused(that: &str, this: &str) -> String {
    let mut game = project();
    assert!(PROJECT.contains(that), "{that}");
    game.insert("project.toml".into(), PROJECT.replace(that, this));
    let plan = add(
        &block(acid()),
        &Game::new(game),
        &origin(),
        &Targets::default(),
    );
    plan.unwrap_err().to_string()
}

/// And what an update says about it, once the block is there.
fn not_updated(that: &str, this: &str) -> String {
    let mut game = added();
    let text = game["project.toml"].clone();
    assert!(text.contains(that), "{that} in {text}");
    game.insert("project.toml".into(), text.replace(that, this));
    let Err(NotUpdated::Refused(why)) = updated(game, &[("block.toml", Side::Theirs)]) else {
        panic!("not refused");
    };
    why.to_string()
}

#[test]
fn a_project_toml_of_another_form_is_refused_and_says_where() {
    let why = refused("tick = [\"walk/Walk\"]", "tick = \"walk/Walk\"");
    assert!(why.contains("`tick` has to be a list"), "{why}");
    let why = refused(
        "documents = [\n    \"entities\", # the cave itself\n]",
        "documents = \"entities\"",
    );
    assert!(why.contains("`documents` has to be a list"), "{why}");

    let tick = "tick = [\"walk/Walk\", \"acid/Heat\"]";
    let why = not_updated(tick, "tick = \"walk/Walk\"");
    assert!(why.contains("`tick` has to be a list"), "{why}");
    let folders =
        "documents = [\n    \"entities\", # the cave itself\n    \"blocks/acid/entities\",\n]";
    let why = not_updated(folders, "documents = \"entities\"");
    assert!(why.contains("`documents` has to be a list"), "{why}");
}

/// The project took the crate out of its entry, and the new version has another one.
#[test]
fn a_code_that_the_project_took_out_is_a_clash_with_another_crate() {
    let mut game = added();
    let code = "code = \"blocks/acid/systems/heat/Cargo.toml\"\n";
    let text = game["project.toml"].replace(code, "");
    game.insert("project.toml".into(), text);
    let Err(NotUpdated::Conflicts(all)) = update_to(moved(), &game) else {
        panic!("no clash");
    };
    assert_eq!(all[0].file, "project.toml");
    assert_eq!(all[0].mine.as_deref(), Some("no code\n"));
}

#[test]
fn a_copy_with_no_manifest_or_a_broken_one_is_refused() {
    let update = |game: Files| match updated(game, &[("block.toml", Side::Mine)]) {
        Err(NotUpdated::Refused(why)) => why.to_string(),
        _ => panic!("not refused"),
    };
    let mut game = added();
    game.remove("blocks/acid/block.toml");
    let why = update(game);
    assert!(why.contains("with this update it isn't there"), "{why}");
    let mut game = added();
    game.insert("blocks/acid/block.toml".into(), "name = \"acid\"\n".into());
    let why = update(game);
    assert!(why.contains("blocks/acid/block.toml"), "{why}");
    assert!(why.contains("with this update"), "{why}");
}

/// A path can be fine in the block and too long in the project.
#[test]
fn a_path_that_is_too_long_in_the_project_is_refused() {
    let long = format!("entities/{}.yaml", "a".repeat(110));
    let mut block_files = mist("1.0.0", true);
    let tags = block_files.remove("entities/heat.yaml").unwrap();
    block_files.insert(long.clone(), tags);
    let manifest = block_files["block.toml"].replace("entities/heat.yaml", &long);
    block_files.insert("block.toml".into(), manifest);
    let plan = add(
        &block(block_files),
        &Game::new(project()),
        &origin(),
        &Targets::default(),
    );
    let why = plan.unwrap_err().to_string();
    assert!(why.contains("128"), "{why}");
}

#[test]
fn blocks_that_are_no_list_of_tables_are_refused() {
    let entry = "\n[[blocks]]\nname = \"walk\"\npath = \"blocks/walk\"\n";
    let why = refused(entry, "blocks = \"walk\"\n");
    assert!(
        why.contains("`blocks` has to be a list of [[blocks]]"),
        "{why}"
    );
}
