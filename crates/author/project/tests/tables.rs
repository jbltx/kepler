//! A block's own sound and animation tables, figure map and camera rigs join those of the project.

use kepler_project::{Drawn, Problem, Project, load};
use std::fs;
use std::path::{Path, PathBuf};

fn example() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/example")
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

const BLOCK: &str = "blocks/motion";

const SOUNDS: &str = r#"
[[sound]]
tag = "GameplayCue.Motion.Start"
file = "sounds/start.wav"
placeholder = "knock"
"#;
const STATES: &str = r#"
[[state]]
name = "pushed"
clips = ["push"]
"#;
const FIGURES: &str = r#"
[[figure]]
instance = "mover-1"
model = "models/pushed.gltf"

[figure.clips]
pushed = ["push"]
"#;
const CAMERAS: &str = r#"
[[camera]]
name = "close"
follow = "mover-1"
position = [0, 1, -2]
"#;
const OWN_SOUNDS: &str = r#"
[[sound]]
tag = "GameplayCue.Motion.Stop"
file = "stop.wav"
placeholder = "knock"
"#;

/// The example, with the tables of `block` in the folder of its block, changed by `change`.
fn project(
    name: &str,
    block: &[(&str, &str)],
    change: impl FnOnce(&Path),
) -> Result<Project, Vec<String>> {
    // Each test names its own, so that tests running at once never share a folder.
    let name: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
    let root = std::env::temp_dir().join(format!("kepler-tables-{}-{name}", std::process::id()));
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    copy(&example(), &root);
    fs::write(root.join("sounds.toml"), OWN_SOUNDS).unwrap();
    let models = root.join(BLOCK).join("models");
    fs::create_dir_all(&models).unwrap();
    fs::copy(root.join("models/mover.gltf"), models.join("pushed.gltf")).unwrap();
    for (file, text) in block {
        fs::write(root.join(BLOCK).join(file), text).unwrap();
    }
    change(&root);
    let result = load(&root);
    fs::remove_dir_all(&root).unwrap();
    result.map_err(|problems| problems.iter().map(Problem::to_string).collect())
}

fn all() -> [(&'static str, &'static str); 4] {
    [
        ("sounds.toml", SOUNDS),
        ("states.toml", STATES),
        ("figures.toml", FIGURES),
        ("cameras.toml", CAMERAS),
    ]
}

#[test]
fn the_tables_of_a_block_join_those_of_the_project() {
    let project = project("joined", &all(), |_| {}).unwrap_or_else(|p| panic!("{p:#?}"));
    let sounds: toml::Table = toml::from_str(project.sound_table.as_deref().unwrap()).unwrap();
    let files: Vec<_> = sounds["sound"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["file"].as_str().unwrap())
        .collect();
    // Each file is relative to the project now, as the player reads it.
    assert_eq!(files, ["stop.wav", "blocks/motion/sounds/start.wav"]);

    let states: toml::Table = toml::from_str(project.state_table.as_deref().unwrap()).unwrap();
    assert_eq!(states["rest"].as_str(), Some("still"));
    let names: Vec<_> = states["state"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["moving", "still", "pushed"]);

    assert_eq!(project.figures.len(), 2);
    assert_eq!(project.figures[1].draws, Drawn::Instance("mover-1".into()));
    assert_eq!(
        project.figures[1].model,
        Path::new("blocks/motion/models/pushed.gltf")
    );
    let cameras: Vec<_> = project.cameras.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(cameras, ["along", "close"]);
}

#[test]
fn a_block_needs_no_tables_and_a_project_none_of_its_own() {
    let none = project("none", &[], |_| {}).unwrap();
    assert_eq!(none.figures.len(), 1);
    let only = project("only-block", &all(), |root| {
        let text = fs::read_to_string(root.join("project.toml")).unwrap();
        let text = text.replace("sounds = \"sounds.toml\"\n", "");
        fs::write(root.join("project.toml"), text).unwrap();
    });
    let only = only.unwrap_or_else(|p| panic!("{p:#?}"));
    assert!(
        only.sound_table
            .unwrap()
            .contains("blocks/motion/sounds/start.wav")
    );
}

/// A name that both define is a problem that names both files.
#[test]
fn a_name_that_both_define_is_refused() {
    let with = |file: &str, old: &str, new: &str| {
        let mut tables = all();
        let at = tables.iter().position(|(name, _)| *name == file).unwrap();
        let text = tables[at].1.replace(old, new);
        assert_ne!(text, tables[at].1, "{old}");
        tables[at].1 = Box::leak(text.into_boxed_str());
        project(&format!("twice-{file}-{old}"), &tables, |_| {}).unwrap_err()
    };
    assert_eq!(
        with("sounds.toml", "Motion.Start", "Motion.Stop"),
        [
            "blocks/motion/sounds.toml: sound[0]: the sound of GameplayCue.Motion.Stop is also in \
             sounds.toml: rename one of them"
        ]
    );
    assert_eq!(
        with("states.toml", "name = \"pushed\"", "name = \"still\""),
        [
            "blocks/motion/states.toml: state[0]: the state still is also in states.toml: \
             rename one of them",
            "blocks/motion/figures.toml: figure[0].clips.pushed: no animation state is named pushed"
        ]
    );
    assert_eq!(
        with("states.toml", "[[state]]", "rest = \"pushed\"\n[[state]]"),
        ["blocks/motion/states.toml: rest: `rest` is also in states.toml: rename one of them"]
    );
    assert_eq!(
        with(
            "figures.toml",
            "instance = \"mover-1\"",
            "controller = \"Mover\""
        ),
        [
            "blocks/motion/figures.toml: figure[0].controller: a figure of the controller Mover \
             is also in figures.toml: rename one of them"
        ]
    );
    assert_eq!(
        with("cameras.toml", "\"close\"", "\"along\""),
        [
            "blocks/motion/cameras.toml: camera[0].name: the camera along is also in \
             cameras.toml: rename one of them"
        ]
    );
}

#[test]
fn a_block_table_names_only_files_in_its_folder() {
    let with = |file: &str, old: &str, new: &str| {
        let mut tables = all();
        let at = tables.iter().position(|(name, _)| *name == file).unwrap();
        tables[at].1 = Box::leak(tables[at].1.replace(old, new).into_boxed_str());
        project(&format!("outside-{file}-{new}"), &tables, |_| {}).unwrap_err()
    };
    assert_eq!(
        with(
            "figures.toml",
            "models/pushed.gltf",
            "../../models/mover.gltf"
        ),
        [
            "blocks/motion/figures.toml: figure[0].model: \"../../models/mover.gltf\" must be a \
             path inside the block's folder, relative, with / and without . or .."
        ]
    );
    let extra = "model = \"models/pushed.gltf\"\n[[figure.extra]]\nclip = \"push\"\n\
                 model = \"models/push.glb\"\n";
    assert_eq!(
        with("figures.toml", "model = \"models/pushed.gltf\"\n", extra),
        ["blocks/motion/figures.toml: figure[0].extra[0].model: \
             blocks/motion/models/push.glb isn't there"]
    );
    let when = "clips = [\"push\"]\nwhen = { tags = [\"State.Pushed\"] }";
    assert_eq!(
        with("states.toml", "clips = [\"push\"]", when),
        ["blocks/motion/states.toml: state[0].when.tags[0]: no tag is named State.Pushed"]
    );
    assert_eq!(
        with("sounds.toml", "sounds/start.wav", "../start.wav"),
        [
            "blocks/motion/sounds.toml: sound[0].file: \"../start.wav\" must be a path beside \
             the table, relative, with / and without . or .."
        ]
    );
    assert_eq!(
        with("figures.toml", "models/pushed.gltf", "models/other.gltf"),
        [
            "blocks/motion/figures.toml: figure[0].model: blocks/motion/models/other.gltf isn't there"
        ]
    );
}

/// A list of the wrong type is its own file's problem, also if another table has the list.
#[test]
fn a_list_of_the_wrong_type_is_refused_in_its_own_file() {
    let wrong = "sound = \"invalid\"\n";
    let own = project("wrong-own", &all(), |root| {
        fs::write(root.join("sounds.toml"), wrong).unwrap();
    });
    assert_eq!(
        own.unwrap_err(),
        ["sounds.toml: sound: is a string, but must be a list: [[sound]]"]
    );
    let mut tables = all();
    tables[0].1 = wrong;
    assert_eq!(
        project("wrong-block", &tables, |_| {}).unwrap_err(),
        ["blocks/motion/sounds.toml: sound: is a string, but must be a list: [[sound]]"]
    );
}
