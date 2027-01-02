//! The neutral example project loads, and each broken copy of it is refused with its file and field.

use kepler_project::{
    Axis, Body, Control, Drawn, Extra, Faces, Figure, Frame, MAX_BODIES, Motion, Problem, Project,
    Role, Shape, Step, SystemRef, Turns, figure_of, load,
};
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
fn changed(name: &str, change: impl FnOnce(&Path)) -> Result<Project, Vec<Problem>> {
    let root = std::env::temp_dir().join(format!("kepler-project-{}-{name}", std::process::id()));
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    copy(&example(), &root);
    change(&root);
    let result = load(&root);
    fs::remove_dir_all(&root).unwrap();
    result
}

/// What is wrong with a [`changed`] copy.
fn broken(name: &str, change: impl FnOnce(&Path)) -> Vec<Problem> {
    match changed(name, change) {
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
            camera: None,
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

#[test]
fn the_example_names_a_figure_and_a_camera() {
    let project = loaded();
    let [figure] = project.figures.as_slice() else {
        panic!("{:?}", project.figures);
    };
    assert_eq!(figure.draws, Drawn::Controller("Mover".into()));
    assert_eq!(figure.model, Path::new("models/mover.gltf"));
    assert!((figure.scale - 0.5).abs() < f32::EPSILON);
    assert_eq!(figure.clips["moving"], ["Armature|Move", "move"]);
    let [camera] = project.cameras.as_slice() else {
        panic!("{:?}", project.cameras);
    };
    assert_eq!(camera.name, "along");
    assert_eq!(camera.follow.as_deref(), Some("mover-1"));
    assert_eq!(camera.position, [0.0, 2.0, -6.0]);
    assert_eq!(camera.rotation, [0.0, -10.0, 0.0]);
    assert!((camera.zoom - 1.0).abs() < f32::EPSILON);
    assert_eq!(camera.turns, Turns::All, "by default");
    assert_eq!(
        camera.controls[1],
        Control {
            axis: Axis::Zoom,
            action: "Zoom".into(),
            rate: 0.5,
            min: Some(0.5),
            max: Some(2.0),
            smoothing: 0.0,
        }
    );
    assert_eq!(camera.controls[0].axis, Axis::Yaw);
    assert_eq!(camera.controls[0].min, None);
}

#[test]
fn the_most_precise_figure_draws_an_entity() {
    let root = std::env::temp_dir().join(format!(
        "kepler-project-{}-figure-overlap",
        std::process::id()
    ));
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    copy(&example(), &root);
    // The instance mover-1 has the controller Mover: both figures match it.
    let more = "[[figure]]\ninstance = \"mover-1\"\nmodel = \"models/mover.gltf\"\nscale = 2\n";
    let path = root.join("figures.toml");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{text}\n{more}")).unwrap();
    let result = load(&root);
    fs::remove_dir_all(&root).unwrap();
    let project = result.unwrap_or_else(|problems| panic!("{:#?}", shown(&problems)));
    let figures = &project.figures;
    assert_eq!(figures.len(), 2);
    let of = |instance, controller| figure_of(figures, instance, controller, &[]);
    let instance = Drawn::Instance("mover-1".into());
    let controller = Drawn::Controller("Mover".into());
    assert_eq!(of(Some("mover-1"), Some("Mover")).unwrap().draws, instance);
    assert_eq!(
        of(Some("mover-2"), Some("Mover")).unwrap().draws,
        controller
    );
    assert_eq!(of(None, Some("Mover")).unwrap().draws, controller);
    assert_eq!(of(Some("mover-2"), Some("Other")), None);
    // A tag comes last, and of two tags the first figure of the file wins.
    let tag = |name: &str| Figure {
        draws: Drawn::Tag(name.into()),
        ..figures[0].clone()
    };
    let tagged = [tag("B"), figures[0].clone(), tag("A")];
    let drawn = |controller, tags: &[&str]| {
        figure_of(&tagged, None, controller, tags).map(|f| f.draws.clone())
    };
    assert_eq!(drawn(None, &["A", "B"]), Some(Drawn::Tag("B".into())));
    assert_eq!(drawn(None, &["A"]), Some(Drawn::Tag("A".into())));
    assert_eq!(drawn(Some("Mover"), &["A", "B"]), Some(controller));
}

/// Replaces a text of the file at `path` in the project, which must be there.
fn edit_file(root: &Path, path: &str, old: &str, new: &str) {
    let path = root.join(path);
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains(old), "{old:?} isn't in {}", path.display());
    fs::write(path, text.replacen(old, new, 1)).unwrap();
}

fn refused_in(name: &str, file: &str, old: &str, new: &str) -> Vec<String> {
    shown(&broken(name, |root| edit_file(root, file, old, new)))
}

/// A figure can take clips and markers from other files, stand off its body and face its way.
#[test]
fn a_figure_can_take_clips_from_other_files() {
    let project = changed("figure-extra", |root| {
        fs::write(root.join("models/push.glb"), "push").unwrap();
        fs::write(root.join("models/push.json"), "{}").unwrap();
        let path = root.join("figures.toml");
        let text = fs::read_to_string(&path).unwrap().replace(
            "scale = 0.5\n",
            "scale = 0.5\nmarkers = \"models/push.json\"\noffset = [0, -0.5, 0]\nturns = \"way\"\n\
             [[figure.extra]]\nclip = \"push\"\nmodel = \"models/push.glb\"\n\
             in_place = true\nmarkers = \"models/push.json\"\n\
             [[figure.extra]]\nclip = \"pull\"\nmodel = \"models/push.glb\"\n",
        );
        fs::write(path, text).unwrap();
    });
    let project = project.unwrap_or_else(|p| panic!("{p:#?}"));
    let figure = &project.figures[0];
    assert_eq!(
        figure.markers.as_deref(),
        Some(Path::new("models/push.json"))
    );
    assert_eq!(figure.offset, [0.0, -0.5, 0.0]);
    assert_eq!(figure.turns, Faces::Way);
    let push = Extra {
        clip: "push".into(),
        model: "models/push.glb".into(),
        in_place: true,
        markers: Some("models/push.json".into()),
    };
    let pull = Extra {
        clip: "pull".into(),
        in_place: false,
        markers: None,
        ..push.clone()
    };
    assert_eq!(figure.extra, [push, pull]);
}

#[test]
fn a_figure_without_the_new_fields_is_as_before() {
    let project = load(&example()).unwrap();
    let figure = &project.figures[0];
    assert_eq!(
        (&figure.markers, figure.offset, figure.turns),
        (&None, [0.0; 3], Faces::Body)
    );
    assert!(figure.extra.is_empty());
}

/// What is wrong with an extra clip names the figure and the clip's place.
#[test]
fn an_extra_clip_names_real_files() {
    let with = |name, more: &str| {
        refused_in(
            name,
            "figures.toml",
            "scale = 0.5\n",
            &format!("scale = 0.5\n{more}"),
        )
    };
    let clip = "[[figure.extra]]\nclip = \"push\"\nmodel = \"models/mover.gltf\"\n";
    assert_eq!(
        with("extra-file", &clip.replace("mover.gltf", "push.glb")),
        ["figures.toml: figure[0].extra[0].model: models/push.glb isn't there"]
    );
    assert_eq!(
        with(
            "extra-outside",
            &clip.replace("models/mover.gltf", "sounds.toml")
        ),
        ["figures.toml: figure[0].extra[0].model: sounds.toml isn't one of presentation.models"]
    );
    assert_eq!(
        with(
            "extra-markers",
            &format!("{clip}markers = \"models/push.json\"\n")
        ),
        ["figures.toml: figure[0].extra[0].markers: models/push.json isn't there"]
    );
    assert_eq!(
        with("extra-own-markers", "markers = \"models/push.json\"\n"),
        ["figures.toml: figure[0].markers: models/push.json isn't there"]
    );
    assert_eq!(
        with(
            "extra-twice",
            &format!("{clip}{}", clip.replace("push", "Push"))
        ),
        ["figures.toml: figure[0].extra[1].clip: another extra clip is named Push"]
    );
    assert_eq!(
        with("extra-empty", &clip.replace("push", " ")),
        ["figures.toml: figure[0].extra[0].clip: is empty"]
    );
    assert_eq!(
        with("extra-offset", "offset = [0, nan, 0]\n"),
        ["figures.toml: figure[0].offset: must hold finite numbers"]
    );
}

/// A state asks only for tags, abilities and attributes that the documents have.
#[test]
fn a_state_asks_for_real_tags_abilities_and_attributes() {
    let when = |name, when: &str| {
        refused_in(
            name,
            "states.toml",
            "\"moving\"\nclips",
            &format!("{when}\nclips"),
        )
    };
    assert_eq!(
        when("when-tag", "{ tags = [\"State.Flying\"] }"),
        ["states.toml: state[0].when.tags[0]: no tag is named State.Flying"]
    );
    assert_eq!(
        when("when-ability", "{ runs = \"Fly\" }"),
        ["states.toml: state[0].when.runs: no ability is named Fly"]
    );
    assert_eq!(
        when("when-attribute", "{ loses = \"Fuel\", seconds = 1 }"),
        ["states.toml: state[0].when.loses: no attribute is named Fuel"]
    );
    let loaded = changed("when-known", |root| {
        edit_file(
            root,
            "states.toml",
            "\"moving\"\nclips",
            "{ loses = \"Speed\", seconds = 1 }\nclips",
        );
    });
    assert!(loaded.is_ok(), "{loaded:?}");
}

#[test]
fn a_figure_names_a_real_entity_model_and_state() {
    let figure = |name, old, new| refused_in(name, "figures.toml", old, new);
    assert_eq!(
        figure("figure-model", "models/mover.gltf", "models/other.gltf"),
        ["figures.toml: figure[0].model: models/other.gltf isn't there"]
    );
    assert_eq!(
        figure("figure-outside-models", "models/mover.gltf", "sounds.toml"),
        ["figures.toml: figure[0].model: sounds.toml isn't one of presentation.models"]
    );
    assert_eq!(
        figure("figure-state", "moving = ", "flying = "),
        ["figures.toml: figure[0].clips.flying: no animation state is named flying"]
    );
    assert_eq!(
        figure("figure-no-clip", "[\"Armature|Move\", \"move\"]", "[]"),
        ["figures.toml: figure[0].clips.moving: names no clip"]
    );
    assert_eq!(
        figure("figure-controller", "\"Mover\"", "\"Flyer\""),
        ["figures.toml: figure[0].controller: no controller is named Flyer"]
    );
    assert_eq!(
        figure(
            "figure-instance",
            "controller = \"Mover\"",
            "instance = \"mover-2\""
        ),
        ["figures.toml: figure[0].instance: no placement instance is named mover-2"]
    );
    assert_eq!(
        figure(
            "figure-tag",
            "controller = \"Mover\"",
            "tag = \"State.Flying\""
        ),
        ["figures.toml: figure[0].tag: no tag is named State.Flying"]
    );
    assert_eq!(
        figure(
            "figure-region",
            "controller = \"Mover\"",
            "region = \"Swamp\""
        ),
        ["figures.toml: figure[0].region: no region is named Swamp"]
    );
    assert_eq!(
        figure(
            "figure-two-picks",
            "controller = \"Mover\"",
            "controller = \"Mover\"\ninstance = \"mover-1\""
        ),
        [
            "figures.toml: figure[0]: names what it draws with exactly one of instance, controller, tag or region"
        ]
    );
    assert_eq!(
        figure("figure-scale", "scale = 0.5", "scale = 0"),
        ["figures.toml: figure[0].scale: is 0, but must be more than 0"]
    );
    assert_eq!(
        figure("figure-field", "scale = 0.5", "size = 0.5"),
        [
            "figures.toml: figure[0].size: line 6: unknown field `size`, expected one of \
          `instance`, `controller`, `tag`, `region`, `model`, `markers`, `scale`, `offset`, \
          `turns`, `extra`, `clips`"
        ]
    );
    let twice = "[[figure]]\ncontroller = \"Mover\"\nmodel = \"models/mover.gltf\"\n";
    assert_eq!(
        shown(&broken("figure-twice", |root| {
            let path = root.join("figures.toml");
            let text = fs::read_to_string(&path).unwrap();
            fs::write(path, format!("{text}\n{twice}")).unwrap();
        })),
        ["figures.toml: figure[1].controller: another figure draws the controller Mover"]
    );
    let mark = |name: &str, entry: &str| {
        shown(&broken(name, |root| {
            let path = root.join("figures.toml");
            let text = fs::read_to_string(&path).unwrap();
            fs::write(path, format!("{text}\n[[mark]]\n{entry}\n")).unwrap();
        }))
    };
    for (i, (entry, why)) in [
        (
            "screen = \"project.toml\"",
            "mark[0]: says what it goes with, with exactly one of instance, controller or tag",
        ),
        (
            "controller = \"Mover\"",
            "mark[0]: says what it shows with exactly one of model or screen",
        ),
        (
            "controller = \"Nobody\"\nscreen = \"project.toml\"",
            "mark[0].controller: no controller is named Nobody",
        ),
        (
            "controller = \"Mover\"\nscreen = \"project.toml\"\nscale = 2",
            "mark[0].scale: is only for a model",
        ),
        (
            "controller = \"Mover\"\nmodel = \"models/mover.gltf\"\nscale = 0",
            "mark[0].scale: is 0, but must be more than 0",
        ),
        (
            "controller = \"Mover\"\nmodel = \"project.toml\"",
            "mark[0].model: project.toml isn't one of presentation.models",
        ),
        (
            "controller = \"Mover\"\nscreen = \"project.toml\"\noffset = [0, inf, 0]",
            "mark[0].offset: must hold finite numbers",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let found = mark(&format!("mark-{i}"), entry);
        assert_eq!(found, [format!("figures.toml: {why}")]);
    }
    let missing = mark(
        "mark-missing",
        "controller = \"Mover\"\nscreen = \"ui/no.json\"",
    );
    assert!(
        missing.len() == 1 && missing[0].starts_with("figures.toml: mark[0].screen: "),
        "{missing:?}"
    );
    // Without states, a figure can't pick clips for them.
    assert_eq!(
        refused("figure-without-states", "states = \"states.toml\"\n", ""),
        ["figures.toml: figure[0].clips.moving: names a state, but presentation.states names none"]
    );
    // A tag of a document is known.
    let tagged = broken("figure-tag-known", |root| {
        edit_file(
            root,
            "figures.toml",
            "controller = \"Mover\"",
            "tag = \"State.Flying\"",
        );
        fs::write(
            root.join("entities/tags.yaml"),
            "kind: TagRegistry\ntags:\n  - tag: State.Flying\n",
        )
        .unwrap();
        // Keeps the project broken, so that `broken` has problems to give back.
        edit(root, "name = \"example\"", "name = \"\"");
    });
    assert_eq!(shown(&tagged), ["project.toml: name: is empty"]);
}

/// A role may name its camera, and a camera may follow the entity of the seat.
#[test]
fn a_role_names_its_camera_which_may_follow_the_seat() {
    let project = changed("role-camera", |root| {
        edit(
            root,
            "controls = [\"mover-1\"]",
            "controls = [\"mover-1\"]\ncamera = \"mine\"",
        );
        let path = root.join("cameras.toml");
        let mut text = fs::read_to_string(&path).unwrap();
        text.push_str("\n[[camera]]\nname = \"mine\"\nfollow = \"own\"\nturns = \"heading\"\n");
        fs::write(path, text).unwrap();
    });
    let project = project.unwrap_or_else(|p| panic!("{p:#?}"));
    assert_eq!(project.roles[0].camera.as_deref(), Some("mine"));
    assert_eq!(project.roles[1].camera, None, "the first camera");
    assert!(project.cameras[1].follows_own());
    assert!(!project.cameras[0].follows_own());
}

/// A placement named `own` would change what `follow = "own"` means without a word.
#[test]
fn a_camera_that_follows_own_refuses_a_placement_named_own() {
    let refused = shown(&broken("own-named", |root| {
        edit_file(
            root,
            "cameras.toml",
            "follow = \"mover-1\"",
            "follow = \"own\"",
        );
        edit_file(
            root,
            "entities/mover.yaml",
            "instanceId: mover-1",
            "instanceId: own",
        );
    }));
    assert!(
        refused.contains(
            &"cameras.toml: camera[0].follow: \"own\" is the entity of the seat, but a placement \
              instance or controller is named own too: rename it"
                .to_owned()
        ),
        "{refused:#?}"
    );
}

#[test]
fn a_role_names_a_camera_of_the_project() {
    assert_eq!(
        refused(
            "role-camera-unknown",
            "controls = [\"mover-1\"]",
            "controls = [\"mover-1\"]\ncamera = \"behind\""
        ),
        [
            "project.toml: roles[0].camera: no camera is named behind: name one of \
             presentation.cameras or of a block's cameras.toml, or leave it out for the first"
        ]
    );
}

/// A camera can keep several entities in the picture: a controller counts each that it drives.
#[test]
fn a_camera_frames_several_entities() {
    let project = changed("camera-frame", |root| {
        let path = root.join("cameras.toml");
        let mut text = fs::read_to_string(&path).unwrap();
        text.push_str(
            "\n[[camera]]\nname = \"all\"\nframe = [\"mover-1\", \"Mover\"]\nposition = [0, 5, -8]\n\
             distance = [3, 40]\nmargin = 0.5\n\n[[camera]]\nname = \"plain\"\nframe = [\"Mover\"]\n\
             position = [0, 0, -1]\n",
        );
        fs::write(path, text).unwrap();
    })
    .unwrap();
    assert_eq!(project.cameras[0].frame, None, "it follows one");
    let frame = |i: usize| project.cameras[i].frame.clone().unwrap();
    assert_eq!(
        frame(1),
        Frame {
            names: vec!["mover-1".into(), "Mover".into()],
            distance: [3.0, 40.0],
            margin: 0.5,
        }
    );
    assert_eq!(
        (frame(2).distance, frame(2).margin),
        ([2.0, 50.0], 1.0),
        "by default"
    );
}

#[test]
fn a_framing_camera_names_real_entities_and_a_way() {
    let camera = |name, new| refused_in(name, "cameras.toml", "follow = \"mover-1\"", new);
    assert_eq!(
        camera("frame-unknown", "frame = [\"mover-1\", \"mover-2\"]"),
        [
            "cameras.toml: camera[0].frame[1]: no placement instance or controller is named \
             mover-2: name one"
        ]
    );
    assert_eq!(
        camera("frame-follow", "follow = \"mover-1\"\nframe = [\"Mover\"]"),
        [
            "cameras.toml: camera[0].frame: a camera follows one entity or frames several, not \
             both: leave out follow or frame"
        ]
    );
    assert_eq!(
        camera("frame-alone", "distance = [1, 2]\nmargin = 1"),
        [
            "cameras.toml: camera[0].distance: only a camera that frames something has one: add \
             frame, or leave it out",
            "cameras.toml: camera[0].margin: only a camera that frames something has one: add \
             frame, or leave it out",
        ]
    );
    assert_eq!(
        camera(
            "frame-numbers",
            "frame = [\"Mover\"]\ndistance = [5, 2]\nmargin = -1"
        ),
        [
            "cameras.toml: camera[0].distance: is [5, 2], but must be the nearest and the farthest: \
             finite, more than 0, the nearest first",
            "cameras.toml: camera[0].margin: is -1, but must be 0 or more",
        ]
    );
    assert_eq!(
        refused_in(
            "frame-way",
            "cameras.toml",
            "follow = \"mover-1\"\nposition = [0, 2, -6]",
            "frame = [\"Mover\"]\ndistance = [0, inf]"
        ),
        [
            "cameras.toml: camera[0].position: is the way the camera looks at what it frames \
             from, so it can't be [0, 0, 0]",
            "cameras.toml: camera[0].distance: is [0, inf], but must be the nearest and the \
             farthest: finite, more than 0, the nearest first",
        ]
    );
}

#[test]
fn a_camera_names_a_real_target_and_actions() {
    let camera = |name, old, new| refused_in(name, "cameras.toml", old, new);
    assert_eq!(
        camera("camera-action", "action = \"Look\"", "action = \"Peek\""),
        ["cameras.toml: camera[0].control[0].action: no InputAction is named Peek"]
    );
    assert_eq!(
        camera(
            "camera-follow",
            "follow = \"mover-1\"",
            "follow = \"mover-2\""
        ),
        [
            "cameras.toml: camera[0].follow: no placement instance or controller is named mover-2: \
             name one, or \"own\" for the entity of the seat"
        ]
    );
    assert_eq!(
        camera("camera-axis", "axis = \"yaw\"", "axis = \"spin\""),
        [
            "cameras.toml: camera[0].control[0].axis: line 10: unknown variant `spin`, expected one of \
          `x`, `y`, `z`, `yaw`, `pitch`, `roll`, `zoom`"
        ]
    );
    assert_eq!(
        camera(
            "camera-turns",
            "follow = \"mover-1\"",
            "turns = \"heading\""
        ),
        ["cameras.toml: camera[0].turns: only a camera that follows something turns with it"]
    );
    assert_eq!(
        camera(
            "camera-turns-how",
            "follow = \"mover-1\"",
            "follow = \"mover-1\"\nturns = \"sideways\""
        ),
        [
            "cameras.toml: camera[0].turns: line 6: unknown variant `sideways`, expected one of \
          `all`, `heading`, `none`"
        ]
    );
    assert_eq!(
        camera("camera-axis-twice", "axis = \"yaw\"", "axis = \"zoom\""),
        ["cameras.toml: camera[0].control[1].axis: another control drives zoom"]
    );
    assert_eq!(
        camera("camera-range", "min = 0.5\nmax = 2", "min = 2\nmax = 0.5"),
        [
            "cameras.toml: camera[0].control[1].max: is 0.5, below min 2",
            "cameras.toml: camera[0].control[1].axis: zoom starts at 1, outside of min and max",
        ]
    );
    assert_eq!(
        camera(
            "camera-start",
            "max = 2",
            "max = 2\n\n[[camera.control]]\naxis = \"pitch\"\naction = \"Look\"\nrate = 1\nmin = 0"
        ),
        ["cameras.toml: camera[0].control[2].axis: pitch starts at -10, outside of min and max"]
    );
    assert_eq!(
        camera("camera-smoothing", "smoothing = 0.1", "smoothing = -1"),
        ["cameras.toml: camera[0].control[0].smoothing: is -1, but must be 0 or more"]
    );
    assert_eq!(
        camera("camera-rate", "rate = 90", "rate = nan"),
        ["cameras.toml: camera[0].control[0].rate: must be a finite number"]
    );
    assert_eq!(
        camera("camera-bound", "min = 0.5", "min = -inf"),
        ["cameras.toml: camera[0].control[1].min: must be a finite number"]
    );
    assert_eq!(
        camera(
            "camera-zoom",
            "rotation = [0, -10, 0]",
            "rotation = [0, -10, 0]\nzoom = 0"
        ),
        [
            "cameras.toml: camera[0].zoom: is 0, but must be more than 0",
            "cameras.toml: camera[0].control[1].axis: zoom starts at 0, outside of min and max",
        ]
    );
    assert_eq!(
        camera(
            "camera-position",
            "position = [0, 2, -6]",
            "position = [0, inf, -6]"
        ),
        ["cameras.toml: camera[0].position: must hold finite numbers"]
    );
    assert_eq!(
        camera("camera-name", "name = \"along\"", "name = \"a long\""),
        [
            "cameras.toml: camera[0].name: \"a long\" isn't a name: 1 to 64 ASCII letters, digits, - or _"
        ]
    );
    let twice = "\n[[camera]]\nname = \"along\"\n";
    assert_eq!(
        shown(&broken("camera-twice", |root| {
            let path = root.join("cameras.toml");
            let text = fs::read_to_string(&path).unwrap();
            fs::write(path, format!("{text}{twice}")).unwrap();
        })),
        ["cameras.toml: camera[1].name: another camera is named along"]
    );
    assert_eq!(
        refused(
            "camera-file",
            "cameras = \"cameras.toml\"",
            "cameras = \"rigs.toml\""
        ),
        ["project.toml: presentation.cameras: rigs.toml isn't there"]
    );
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
        problems[0].starts_with("project.toml: roles[0].seats: line 24: invalid type"),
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
        problems[0].starts_with("project.toml: roles[1].takers[0]: line 30: "),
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

/// A body needs one placement to start from: one with a position, in one scene.
#[test]
fn a_body_names_one_placement_with_a_position() {
    let in_scene = |name: &str, change: &dyn Fn(String) -> String| {
        shown(&broken(name, |root| {
            let path = root.join("entities/mover.yaml");
            let text = fs::read_to_string(&path).unwrap();
            fs::write(path, change(text)).unwrap();
        }))
    };
    assert_eq!(
        in_scene("body-no-position", &|text| {
            assert!(text.contains("    position: [0, 0, 0]\n"));
            text.replace("    position: [0, 0, 0]\n", "")
        }),
        ["project.toml: bodies[0].placement: mover-1 has no position"]
    );
    assert_eq!(
        in_scene("body-two-scenes", &|text| {
            let scene = text[text.find("kind: Scene").unwrap()..].replace("Field", "Other");
            format!("{text}\n---\n{scene}")
        }),
        ["project.toml: bodies[0].placement: mover-1 is in more than one scene"]
    );
}

#[test]
fn a_project_has_at_most_so_many_bodies() {
    let problems = broken("body-many", |root| {
        let path = root.join("project.toml");
        let body = "[[bodies]]\nplacement=\"mover-1\"\nshape=\"sphere\"\nmotion=\"static\"\n";
        let text = fs::read_to_string(&path).unwrap() + "\n" + &body.repeat(MAX_BODIES);
        fs::write(path, text).unwrap();
    });
    assert_eq!(
        shown(&problems),
        [format!(
            "project.toml: bodies: has more than {MAX_BODIES} bodies"
        )]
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

/// A project keeps the filter of a region, which the runtime honours.
#[test]
fn a_region_keeps_its_filter() {
    let root = std::env::temp_dir().join(format!("kepler-project-{}-region", std::process::id()));
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    copy(&example(), &root);
    with_region(
        &root,
        "    filter: {requireTags: [Zone.In], excludeTags: [Zone.Kept]}\n",
    );
    let result = load(&root);
    fs::remove_dir_all(&root).unwrap();
    let project = result.unwrap_or_else(|problems| panic!("{:#?}", shown(&problems)));
    let [region] = project.game.scenes[0].regions.as_slice() else {
        panic!("{:?}", project.game.scenes[0].regions);
    };
    assert_eq!(
        (region.require_tags.len(), region.exclude_tags.len()),
        (1, 1)
    );
}

/// Each file under `folder`, by its path from `root` with `/` in between.
fn files_of(root: &Path, folder: &Path, into: &mut std::collections::BTreeMap<String, Vec<u8>>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files_of(root, &path, into);
        } else {
            let name = path.strip_prefix(root).unwrap().to_string_lossy();
            into.insert(name.replace('\\', "/"), fs::read(&path).unwrap());
        }
    }
}

/// The example with one entry of `starts`.
fn started(name: &str, entry: &str) -> Vec<String> {
    shown(&broken(name, |root| add_start(root, entry)))
}

fn add_start(root: &Path, entry: &str) {
    let path = root.join("project.toml");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(path, format!("{text}\n[[starts]]\n{entry}\n")).unwrap();
}

#[test]
fn a_placement_has_the_components_it_starts_with() {
    let project = loaded();
    let [start] = project.starts.as_slice() else {
        panic!("{:?}", project.starts);
    };
    assert_eq!(start.scene, "Field");
    assert_eq!(start.placement, "mover-1");
    assert_eq!(start.components["motion_pace"], [2.5]);
}

#[test]
fn a_start_names_a_real_placement_once_and_holds_finite_numbers() {
    // The example has `starts[0]`, of mover-1.
    let pace = "components = { motion_pace = [1] }";
    assert_eq!(
        started(
            "start-scene",
            &format!("scene = \"Hill\"\nplacement = \"mover-1\"\n{pace}")
        ),
        ["project.toml: starts[1].scene: no scene is named Hill"]
    );
    assert_eq!(
        started(
            "start-placement",
            &format!("scene = \"Field\"\nplacement = \"mover-2\"\n{pace}")
        ),
        ["project.toml: starts[1].placement: no placement instance of Field is named mover-2"]
    );
    assert_eq!(
        started(
            "start-twice",
            &format!("scene = \"Field\"\nplacement = \"mover-1\"\n{pace}")
        ),
        ["project.toml: starts[1].placement: mover-1 of Field has its components already"]
    );
    assert_eq!(
        refused("start-nan", "[2.5]", "[2.5, nan, -inf]"),
        [
            "project.toml: starts[0].components.motion_pace[1]: must be a finite number, for \
             mover-1 of Field",
            "project.toml: starts[0].components.motion_pace[2]: must be a finite number, for \
             mover-1 of Field",
        ]
    );
    let problems = refused("start-number", "[2.5]", "2.5");
    assert!(
        problems[0].starts_with("project.toml: starts[0].components.motion_pace: line "),
        "{problems:?}"
    );
    let problems = refused("start-text", "[2.5]", "[\"fast\"]");
    assert!(
        problems[0].starts_with("project.toml: starts[0].components.motion_pace[0]: line "),
        "{problems:?}"
    );
    let problems = started(
        "start-field",
        "scene = \"Field\"\nplacement = \"mover-1\"\nmotion_pace = [1]",
    );
    assert!(
        problems[0].starts_with("project.toml: starts[1].motion_pace: line ")
            && problems[0].contains("unknown field `motion_pace`"),
        "{problems:?}"
    );
}

/// A project in memory, such as one that a web page fetched, loads as it does from its folder.
#[test]
fn a_project_in_memory_loads_as_from_its_folder() {
    let mut files = std::collections::BTreeMap::new();
    files_of(&example(), &example(), &mut files);
    let memory = kepler_content::Memory::new(files.clone()).unwrap();
    let project = kepler_project::load_in(&memory, Path::new("")).unwrap();
    assert_eq!(format!("{project:?}"), format!("{:?}", loaded()));
    // And a missing document is a problem, as on disk.
    files.retain(|name, _| !name.starts_with("entities/"));
    let memory = kepler_content::Memory::new(files).unwrap();
    assert!(kepler_project::load_in(&memory, Path::new("")).is_err());
}
