//! The neutral example project loads, and each broken copy of it is refused with its file and field.

use kepler_project::{Body, Motion, Problem, Project, Role, Shape, Step, SystemRef, load};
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

/// A copy of the example, changed by `change`, in a folder of its own.
fn broken(name: &str, change: impl FnOnce(&Path)) -> Vec<Problem> {
    let root = std::env::temp_dir().join(format!("kepler-project-{}-{name}", std::process::id()));
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    copy(&example(), &root);
    change(&root);
    let result = load(&root);
    fs::remove_dir_all(&root).unwrap();
    match result {
        Ok(_) => panic!("{name}: the broken project was loaded"),
        Err(problems) => problems,
    }
}

/// Replaces a text of `project.toml`, which must be there.
fn edit(root: &Path, old: &str, new: &str) {
    let path = root.join("project.toml");
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains(old), "{old:?} isn't in project.toml");
    fs::write(path, text.replacen(old, new, 1)).unwrap();
}

fn shown(problems: &[Problem]) -> Vec<String> {
    problems.iter().map(ToString::to_string).collect()
}

fn loaded() -> Project {
    match load(&example()) {
        Ok(project) => project,
        Err(problems) => panic!("{:#?}", shown(&problems)),
    }
}

#[test]
fn the_example_loads() {
    let project = loaded();
    assert_eq!(project.name, "example");
    assert_eq!(project.blocks.len(), 1);
    assert_eq!(project.blocks[0].path, Path::new("blocks/motion"));
    assert_eq!(
        project.blocks[0].code.as_deref(),
        Some(Path::new("blocks/motion/motion.wasm"))
    );
    let system = |s: &str| SystemRef {
        block: "motion".into(),
        system: s.into(),
    };
    assert_eq!(project.tick, [system("Move"), system("Stop")]);
    assert_eq!(
        project.order,
        [
            Step::Ugas,
            Step::Physics,
            Step::Regions,
            Step::System(0),
            Step::System(1)
        ]
    );
    assert_eq!(
        project.bodies,
        [Body {
            placement: "mover-1".into(),
            shape: Shape::Capsule {
                length: 1.0,
                radius: 0.4
            },
            motion: Motion::Dynamic,
            velocity: [0.0, 0.0, 2.0],
        }]
    );
    assert_eq!(project.presentation.screens, [Path::new("ui/hud.toml")]);
    assert_eq!(
        project.presentation.sounds.as_deref(),
        Some(Path::new("sounds.toml"))
    );
    assert_eq!(project.presentation.render, None);
    assert_eq!(
        project.roles[0],
        Role {
            name: "pilot".into(),
            seats: Some(1),
            people: true,
            agents: true,
            sets: vec!["Moving".into()],
            actions: vec![],
            controls: vec!["mover-1".into()],
        }
    );
    assert!(!project.roles[1].people && project.roles[1].agents);
    assert_eq!(project.roles[1].controls, ["Mover"]);
    assert_eq!(project.roles[2].seats, None);
    // The documents of both folders are one game, by kepler-content.
    assert_eq!(project.game.scenes[0].name, "Field");
    let sources: Vec<_> = project
        .game
        .documents
        .iter()
        .map(|d| d.source.as_str())
        .collect();
    assert!(sources.contains(&"entities/mover.yaml"), "{sources:?}");
    assert!(sources.contains(&"input/actions.yaml"), "{sources:?}");
}

fn refused(name: &str, old: &str, new: &str) -> Vec<String> {
    shown(&broken(name, |root| edit(root, old, new)))
}

#[test]
fn it_refuses_a_project_without_its_file() {
    let problems = broken("no-file", |root| {
        fs::remove_file(root.join("project.toml")).unwrap()
    });
    assert_eq!(problems.len(), 1);
    assert!(
        problems[0]
            .to_string()
            .starts_with("project.toml: can't be read: ")
    );
}

#[test]
fn it_refuses_a_file_that_isnt_toml_or_has_an_unknown_field() {
    let problems = refused("syntax", "name = \"example\"", "name = ");
    assert!(
        problems[0].starts_with("project.toml: line 2: "),
        "{problems:?}"
    );
    // The key starts its line, which is line 3: the comment, the name, then the key.
    let problems = refused(
        "unknown",
        "name = \"example\"",
        "name = \"example\"\ngenre = \"x\"",
    );
    assert!(
        problems[0].starts_with("project.toml: genre: line 3: unknown field `genre`"),
        "{problems:?}"
    );
    let problems = refused("seats-type", "seats = 1", "seats = \"one\"");
    assert!(
        problems[0].starts_with("project.toml: roles[0].seats: line 20: invalid type"),
        "{problems:?}"
    );
}

#[test]
fn it_refuses_an_empty_name() {
    assert_eq!(
        refused("name", "name = \"example\"", "name = \" \""),
        ["project.toml: name: is empty"]
    );
}

#[test]
fn it_refuses_a_path_that_leaves_the_project_or_isnt_there() {
    assert_eq!(
        refused(
            "dotdot",
            "documents = [\"entities\"]",
            "documents = [\"../entities\"]"
        )[0],
        "project.toml: documents[0]: \"../entities\" must be a path inside the project, relative, \
         with / and without . or .."
    );
    assert_eq!(
        refused(
            "dot",
            "screens = [\"ui/hud.toml\"]",
            "screens = [\"ui/./hud.toml\"]"
        ),
        [
            "project.toml: presentation.screens[0]: \"ui/./hud.toml\" must be a path inside the \
          project, relative, with / and without . or .."
        ]
    );
    assert_eq!(
        refused("dot-end", "input = [\"input\"]", "input = [\"input/.\"]"),
        [
            "project.toml: input[0]: \"input/.\" must be a path inside the project, relative, with \
          / and without . or .."
        ]
    );
    assert!(
        refused("absolute", "input = [\"input\"]", "input = [\"/input\"]")[0]
            .starts_with("project.toml: input[0]: \"/input\" must be a path inside")
    );
    let problems = refused(
        "missing",
        "sounds = \"sounds.toml\"",
        "sounds = \"noise.toml\"",
    );
    assert_eq!(
        problems,
        ["project.toml: presentation.sounds: noise.toml isn't there"]
    );
    let problems = refused(
        "folder",
        "screens = [\"ui/hud.toml\"]",
        "screens = [\"ui\"]",
    );
    assert_eq!(
        problems,
        ["project.toml: presentation.screens[0]: ui is a folder, not a file"]
    );
    let problems = refused(
        "slash-end",
        "screens = [\"ui/hud.toml\"]",
        "screens = [\"ui/hud.toml/\"]",
    );
    assert_eq!(
        problems,
        ["project.toml: presentation.screens[0]: ui/hud.toml/ ends with /, but is a file"]
    );
    let problems = refused(
        "code-slash-end",
        "code = \"blocks/motion/motion.wasm\"",
        "code = \"blocks/motion/motion.wasm/\"",
    );
    assert_eq!(
        problems,
        ["project.toml: blocks[0].code: blocks/motion/motion.wasm/ ends with /, but is a file"]
    );
    let problems = refused(
        "file",
        "documents = [\"entities\"]",
        "documents = [\"sounds.toml\"]",
    );
    assert_eq!(
        problems,
        ["project.toml: documents[0]: sounds.toml is a file, not a folder"]
    );
}

#[cfg(unix)]
#[test]
fn it_refuses_a_path_through_a_symbolic_link() {
    let problems = broken("link", |root| {
        std::os::unix::fs::symlink(root.join("ui"), root.join("screens")).unwrap();
        edit(root, "\"ui/hud.toml\"", "\"screens/hud.toml\"");
    });
    assert_eq!(
        shown(&problems),
        ["project.toml: presentation.screens[0]: screens/hud.toml goes through a symbolic link"]
    );
}

#[cfg(unix)]
#[test]
fn it_refuses_a_project_file_that_is_a_symbolic_link() {
    let problems = broken("project-link", |root| {
        fs::rename(root.join("project.toml"), root.join("elsewhere.toml")).unwrap();
        std::os::unix::fs::symlink(root.join("elsewhere.toml"), root.join("project.toml")).unwrap();
    });
    assert_eq!(
        shown(&problems),
        ["project.toml: is a symbolic link, which could lead out of the project"]
    );
}

#[cfg(unix)]
#[test]
fn it_refuses_a_path_that_is_neither_a_file_nor_a_folder() {
    let problems = broken("socket", |root| {
        // Bound only while the folder is changed: the file of the socket stays.
        let socket = std::os::unix::net::UnixListener::bind(root.join("ui/pipe.toml")).unwrap();
        drop(socket);
        edit(root, "\"ui/hud.toml\"", "\"ui/pipe.toml\"");
    });
    assert_eq!(
        shown(&problems),
        ["project.toml: presentation.screens[0]: ui/pipe.toml is neither a file nor a folder"]
    );
}

#[test]
fn it_refuses_a_broken_block_manifest() {
    let manifest = |root: &Path, old: &str, new: &str| {
        let path = root.join("blocks/motion/block.toml");
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(old), "{old:?} isn't in block.toml");
        fs::write(path, text.replacen(old, new, 1)).unwrap();
    };
    let problems = broken("manifest-empty", |root| {
        fs::write(root.join("blocks/motion/block.toml"), "").unwrap();
    });
    assert!(
        shown(&problems)[0].starts_with("blocks/motion/block.toml: "),
        "{problems:?}"
    );
    let problems = broken("manifest-other", |root| {
        manifest(root, "name = \"motion\"", "name = \"other\"");
    });
    assert_eq!(
        shown(&problems),
        ["blocks/motion/block.toml: name: is other, but project.toml names the block motion"]
    );
    let problems = broken("manifest-version", |root| {
        manifest(root, "version = \"1.0.0\"", "version = \"one\"");
    });
    assert_eq!(
        shown(&problems),
        ["blocks/motion/block.toml: version: is three numbers, such as 1.0.0"]
    );
}

#[test]
fn it_refuses_a_broken_document_with_its_file_and_place() {
    let problems = broken("document", |root| {
        let path = root.join("entities/mover.yaml");
        let text = fs::read_to_string(&path).unwrap();
        fs::write(
            path,
            text.replace("controller: Mover", "controller: Nobody"),
        )
        .unwrap();
    });
    let problems = shown(&problems);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with("entities/mover.yaml: document 3 /placements/0/controller: "),
        "{problems:?}"
    );
}

#[test]
fn an_input_folder_takes_only_input_documents() {
    let problems = broken("input", |root| {
        fs::rename(
            root.join("entities/mover.yaml"),
            root.join("input/mover.yaml"),
        )
        .unwrap();
    });
    assert_eq!(
        shown(&problems),
        [
            "input/mover.yaml: AttributeSet isn't an input document: an input folder only takes \
             InputAction, InputActionSet, InputMapping and InputModifier",
            "input/mover.yaml: document 2: GameplayController isn't an input document: an input \
             folder only takes InputAction, InputActionSet, InputMapping and InputModifier",
            "input/mover.yaml: document 3: Scene isn't an input document: an input folder only \
             takes InputAction, InputActionSet, InputMapping and InputModifier",
        ]
    );
}

#[test]
fn it_refuses_a_broken_block() {
    assert_eq!(
        refused("block-name", "name = \"motion\"", "name = \"mo tion\""),
        [
            "project.toml: blocks[0].name: \"mo tion\" isn't a name: 1 to 64 ASCII letters, \
             digits, - or _",
            "project.toml: tick[0]: no block is named motion",
            "project.toml: tick[1]: no block is named motion",
            "project.toml: tick: mo tion/Move is missing: each system must have its place",
            "project.toml: tick: mo tion/Stop is missing: each system must have its place",
        ]
    );
    let problems = broken("manifest", |root| {
        fs::remove_file(root.join("blocks/motion/block.toml")).unwrap();
    });
    assert_eq!(
        shown(&problems),
        ["project.toml: blocks[0].path: blocks/motion/block.toml isn't there"]
    );
    assert_eq!(
        refused("code", "code = \"blocks/motion/motion.wasm\"\n", ""),
        ["project.toml: blocks[0].code: is needed for its systems"]
    );
    assert_eq!(
        refused("code-missing", "motion.wasm\"", "gone.wasm\""),
        ["project.toml: blocks[0].code: blocks/motion/gone.wasm isn't there"]
    );
    assert_eq!(
        refused(
            "system-twice",
            "systems = [\"Move\", \"Stop\"]",
            "systems = [\"Move\", \"Stop\", \"Move\"]"
        ),
        ["project.toml: blocks[0].systems[2]: Move is there twice"]
    );
    let twice = "[presentation]";
    let second = "[[blocks]]\nname = \"motion\"\npath = \"blocks/motion\"\n\n[presentation]";
    assert_eq!(
        refused("block-twice", twice, second),
        ["project.toml: blocks[1].name: another block is named motion"]
    );
}

#[test]
fn the_tick_order_names_each_system_once() {
    assert_eq!(
        refused(
            "tick-missing",
            "\"motion/Move\", \"motion/Stop\"",
            "\"motion/Move\""
        ),
        ["project.toml: tick: motion/Stop is missing: each system must have its place"]
    );
    assert_eq!(
        refused(
            "tick-twice",
            "\"motion/Stop\"]",
            "\"motion/Stop\", \"motion/Move\"]"
        ),
        ["project.toml: tick[2]: motion/Move runs once in a tick, but is there twice"]
    );
    assert_eq!(
        refused(
            "tick-unknown",
            "\"motion/Stop\"]",
            "\"motion/Stop\", \"motion/Jump\"]"
        ),
        ["project.toml: tick[2]: block motion has no system Jump"]
    );
    assert_eq!(
        refused(
            "tick-form",
            "\"motion/Stop\"]",
            "\"motion/Stop\", \"Stop\"]"
        ),
        ["project.toml: tick[2]: Stop isn't <block>/<system>, ugas, physics or regions"]
    );
}

#[test]
fn roles_name_real_actions_and_entities() {
    assert_eq!(
        refused("role-set", "sets = [\"Moving\"]", "sets = [\"Flying\"]"),
        ["project.toml: roles[0].sets[0]: no InputActionSet is named Flying"]
    );
    assert_eq!(
        refused(
            "role-action",
            "actions = [\"Push\"]",
            "actions = [\"Push\", \"Moving\"]"
        ),
        ["project.toml: roles[1].actions[1]: no InputAction is named Moving"]
    );
    assert_eq!(
        refused(
            "role-entity",
            "controls = [\"mover-1\"]",
            "controls = [\"mover-2\"]"
        ),
        [
            "project.toml: roles[0].controls[0]: no placement instance or controller is named mover-2"
        ]
    );
    assert_eq!(
        refused("role-seats", "seats = 1", "seats = 0"),
        ["project.toml: roles[0].seats: is 0, so nobody could hold the role"]
    );
    assert_eq!(
        refused("role-takers", "takers = [\"agent\"]", "takers = []"),
        ["project.toml: roles[1].takers: is empty, so nobody could hold the role"]
    );
    assert_eq!(
        refused("role-twice", "name = \"watcher\"", "name = \"pilot\""),
        ["project.toml: roles[2].name: another role is named pilot"]
    );
    assert_eq!(
        refused("role-name", "name = \"watcher\"", "name = \"\""),
        ["project.toml: roles[2].name: \"\" isn't a name: 1 to 64 ASCII letters, digits, - or _"]
    );
    let problems = refused("role-taker", "takers = [\"agent\"]", "takers = [\"robot\"]");
    assert!(
        problems[0].starts_with("project.toml: roles[1].takers[0]: line 26: "),
        "{problems:?}"
    );
}

#[test]
fn it_refuses_a_file_that_isnt_utf8_or_is_too_long() {
    let problems = broken("utf8", |root| {
        fs::write(root.join("project.toml"), [0xff, 0xfe]).unwrap()
    });
    assert!(
        problems[0]
            .to_string()
            .starts_with("project.toml: isn't UTF-8: "),
        "{problems:?}"
    );
    let problems = broken("long", |root| {
        let long = "#".repeat(usize::try_from(kepler_project::MAX_PROJECT_FILE).unwrap() + 1);
        fs::write(root.join("project.toml"), long).unwrap();
    });
    assert_eq!(
        shown(&problems),
        ["project.toml: has more than 1048576 bytes"]
    );
}

#[test]
fn the_tick_can_name_the_engine_steps_each_once() {
    let mut named = example();
    let root = std::env::temp_dir().join(format!("kepler-project-{}-steps", std::process::id()));
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    copy(&named, &root);
    edit(
        &root,
        "\"motion/Move\", \"motion/Stop\"",
        "\"motion/Move\", \"regions\", \"motion/Stop\", \"ugas\"",
    );
    named = root.clone();
    let project = load(&named).unwrap_or_else(|p| panic!("{:#?}", shown(&p)));
    fs::remove_dir_all(&root).unwrap();
    // What the tick leaves out comes first.
    assert_eq!(
        project.order,
        [
            Step::Physics,
            Step::System(0),
            Step::Regions,
            Step::System(1),
            Step::Ugas
        ]
    );
    assert_eq!(
        refused(
            "steps-twice",
            "\"motion/Stop\"]",
            "\"motion/Stop\", \"physics\", \"physics\"]"
        ),
        ["project.toml: tick[3]: physics runs once in a tick, but is there twice"]
    );
}

#[test]
fn bodies_name_a_placement_and_sizes_of_their_shape() {
    let body = "placement = \"mover-1\"";
    assert_eq!(
        refused("body-unknown", body, "placement = \"mover-9\""),
        ["project.toml: bodies[0].placement: no placement instance is named mover-9"]
    );
    assert_eq!(
        refused(
            "body-shape",
            "length = 1.0",
            "length = -1.0\nhalf = [1, 1, 1]"
        ),
        [
            "project.toml: bodies[0].length: must be a finite number above zero",
            "project.toml: bodies[0].half: isn't a size of this shape",
        ]
    );
    assert_eq!(
        refused("body-radius", "radius = 0.4\n", ""),
        ["project.toml: bodies[0].radius: is missing for this shape"]
    );
    assert_eq!(
        refused("body-static", "motion = \"dynamic\"", "motion = \"static\""),
        ["project.toml: bodies[0].velocity: a static body never moves"]
    );
    assert_eq!(
        refused(
            "body-fast",
            "velocity = [0, 0, 2]",
            "velocity = [0, 0, inf]"
        ),
        ["project.toml: bodies[0].velocity: must be finite"]
    );
    let more = |name: &str, body: &str| {
        let body = format!("\n[[bodies]]\nplacement = \"mover-1\"\n{body}\n");
        shown(&broken(name, |root| {
            let path = root.join("project.toml");
            let text = fs::read_to_string(&path).unwrap();
            fs::write(path, text + &body).unwrap();
        }))
    };
    assert_eq!(
        more(
            "body-twice",
            "shape = \"sphere\"\nradius = 1\nmotion = \"static\""
        ),
        ["project.toml: bodies[1].placement: mover-1 has a body already"]
    );
    assert_eq!(
        more(
            "body-box",
            "shape = \"box\"\nradius = 1\nmotion = \"static\""
        ),
        [
            "project.toml: bodies[1].placement: mover-1 has a body already",
            "project.toml: bodies[1].half: is missing for this shape",
            "project.toml: bodies[1].radius: isn't a size of this shape",
        ]
    );
}

/// Adds a region to the scene of the example.
fn with_region(root: &Path, region: &str) {
    let path = root.join("entities/mover.yaml");
    let text = fs::read_to_string(&path).unwrap();
    let region = format!(
        "regions:\n  - name: Zone\n    shape: Sphere\n    radius: 2\n    origin: [0, 0, 0]\n    grantedTags: [Zone.In]\n{region}"
    );
    let tags = "kind: TagRegistry\ntags:\n  - tag: Zone.In\n  - tag: Zone.Kept";
    fs::write(path, format!("{text}\n{region}---\n{tags}\n")).unwrap();
}

/// The runtime doesn't read a region's filter yet (#954). A project with one must not load, or its
/// region would apply its effects to whoever is inside, even one that the filter leaves out.
#[test]
fn a_region_with_a_filter_is_refused() {
    let root = std::env::temp_dir().join(format!("kepler-project-{}-region", std::process::id()));
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    copy(&example(), &root);
    with_region(&root, "");
    let result = load(&root);
    fs::remove_dir_all(&root).unwrap();
    let project = result.unwrap_or_else(|problems| panic!("{:#?}", shown(&problems)));
    assert_eq!(project.game.scenes[0].regions.len(), 1);

    for filter in ["requireTags", "excludeTags"] {
        let problems = broken(filter, |root| {
            with_region(root, &format!("    filter: {{{filter}: [Zone.Kept]}}\n"));
        });
        let problems = shown(&problems);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].starts_with("entities/mover.yaml: document 3 /regions/0/filter: "),
            "{problems:?}"
        );
    }
}
