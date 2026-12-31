//! Makes `fixtures/two-bones.glb`, the model of the tests, and checks what this crate does with it.
//!
//! `KEPLER_BLESS=1 cargo test -p kepler-anim --test fixture` writes the file again after a change
//! here.

use kepler_anim::{Animator, Clips, Doing, Model, States, TEST_FIGURE};
use kepler_math::{Quat, Vec3};
use serde_json::{Value, json};
use std::f32::consts::PI;

const HALF: f32 = 0.25;

/// The states of the tests. The fixture has no clip of its own for running or for standing up.
const STATES: &str = r#"
rest = "idle"
[[state]]
name = "fall"
when = "fallen"
clips = ["death"]
[[state]]
name = "hurt"
when = "hurt"
clips = ["hit"]
[[state]]
name = "act"
when = "acting"
clips = ["cast"]
[[state]]
name = "walk"
when = "moving"
clips = ["walk"]
loops = true
[[state]]
name = "run"
clips = ["run"]
loops = true
otherwise = "walk"
[[state]]
name = "stand-up"
clips = ["stand-up"]
after = "fall"
[[state]]
name = "idle"
clips = ["idle"]
loops = true
"#;

fn states() -> States {
    States::new(STATES).unwrap()
}

/// The state of the tests with this name.
fn named(name: &str) -> Doing {
    states().get(name).unwrap()
}
const ARRAY_BUFFER: u32 = 34962;
const ELEMENT_ARRAY_BUFFER: u32 = 34963;

/// The binary chunk and the JSON that describes it.
#[derive(Default)]
struct Glb {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Glb {
    /// Adds the numbers of one accessor, and gives its index.
    fn add(&mut self, bytes: &[u8], target: Option<u32>, accessor: Value) -> usize {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        let mut view =
            json!({ "buffer": 0, "byteOffset": self.bin.len(), "byteLength": bytes.len() });
        if let Some(target) = target {
            view["target"] = json!(target);
        }
        self.bin.extend(bytes);
        let mut accessor = accessor;
        accessor["bufferView"] = json!(self.views.len());
        self.views.push(view);
        self.accessors.push(accessor);
        self.accessors.len() - 1
    }

    fn floats(&mut self, values: &[f32], kind: &str, count: usize, minmax: bool) -> usize {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let mut accessor = json!({ "componentType": 5126, "count": count, "type": kind });
        if minmax {
            let width = values.len() / count;
            let column = |i: usize| values.iter().skip(i).step_by(width).copied();
            let min: Vec<f32> = (0..width)
                .map(|i| column(i).fold(f32::INFINITY, f32::min))
                .collect();
            let max: Vec<f32> = (0..width)
                .map(|i| column(i).fold(f32::NEG_INFINITY, f32::max))
                .collect();
            accessor["min"] = json!(min);
            accessor["max"] = json!(max);
        }
        let target = (kind != "SCALAR" && kind != "MAT4" && minmax).then_some(ARRAY_BUFFER);
        self.add(&bytes, target, accessor)
    }

    fn file(self, json: &Value) -> Vec<u8> {
        let mut text = serde_json::to_vec(json).unwrap();
        while !text.len().is_multiple_of(4) {
            text.push(b' ');
        }
        let mut bin = self.bin;
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        let length = 12 + 8 + text.len() + 8 + bin.len();
        let word = |n: usize| u32::try_from(n).unwrap().to_le_bytes();
        let mut out = vec![];
        out.extend(b"glTF");
        out.extend(2u32.to_le_bytes());
        out.extend(word(length));
        out.extend(word(text.len()));
        out.extend(b"JSON");
        out.extend(text);
        out.extend(word(bin.len()));
        out.extend(b"BIN\0");
        out.extend(bin);
        out
    }
}

fn quat(axis: Vec3, degrees: f32) -> [f32; 4] {
    let q = Quat::from_axis_angle(axis, degrees * PI / 180.0);
    [q.x, q.y, q.z, q.w]
}

/// A box of 0.5 by 2 by 0.5 metres, standing on the origin. The lower joint holds its bottom, the
/// upper one, a metre up, its top, and the middle is half of each. `edit` changes the JSON, for
/// tests of broken files.
fn figure(edit: impl FnOnce(&mut Value)) -> Vec<u8> {
    let (mut positions, mut normals, mut joints, mut weights, mut indices) =
        (vec![], vec![], vec![], vec![], vec![]);
    let mut vertex = |p: [f32; 3], n: [f32; 3], lower: f32| {
        positions.extend(p);
        normals.extend(n);
        joints.extend([0u8, 1, 0, 0]);
        weights.extend([lower, 1.0 - lower, 0.0, 0.0]);
        u16::try_from(positions.len() / 3 - 1).unwrap()
    };
    // The four sides, each in two rows of two triangles.
    for [nx, nz] in [[0.0, 1.0], [1.0, 0.0], [0.0, -1.0], [-1.0, 0.0]] {
        // Along the side, so that the triangles face out.
        let (ax, az) = (nz, -nx);
        let mut row = vec![];
        for (y, lower) in [(0.0, 1.0), (1.0, 0.5), (2.0, 0.0)] {
            let at = |s: f32| [HALF * (nx + s * ax), y, HALF * (nz + s * az)];
            row.push([
                vertex(at(-1.0), [nx, 0.0, nz], lower),
                vertex(at(1.0), [nx, 0.0, nz], lower),
            ]);
        }
        for r in 0..2 {
            let ([a, b], [c, d]) = (row[r], row[r + 1]);
            indices.extend([a, b, d, a, d, c]);
        }
    }
    // The top and the bottom.
    for (y, ny, lower) in [(2.0, 1.0, 0.0), (0.0, -1.0, 1.0)] {
        let corners = [[-1.0, -1.0], [-1.0, 1.0], [1.0, 1.0], [1.0, -1.0]];
        let mut ids = corners.map(|[x, z]| vertex([HALF * x, y, HALF * z], [0.0, ny, 0.0], lower));
        if ny < 0.0 {
            ids.reverse();
        }
        indices.extend([ids[0], ids[1], ids[2], ids[0], ids[2], ids[3]]);
    }
    let count = positions.len() / 3;

    let mut glb = Glb::default();
    let position = glb.floats(&positions, "VEC3", count, true);
    let normal = glb.floats(&normals, "VEC3", count, false);
    let joint = glb.add(
        &joints,
        Some(ARRAY_BUFFER),
        json!({ "componentType": 5121, "count": count, "type": "VEC4" }),
    );
    let weight = glb.floats(&weights, "VEC4", count, false);
    let index_bytes: Vec<u8> = indices.iter().flat_map(|i| i.to_le_bytes()).collect();
    let index = glb.add(
        &index_bytes,
        Some(ELEMENT_ARRAY_BUFFER),
        json!({ "componentType": 5123, "count": indices.len(), "type": "SCALAR" }),
    );
    #[rustfmt::skip]
    let inverse_bind = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 1.0,
    ];
    let inverse_bind = glb.floats(&inverse_bind, "MAT4", 2, false);
    let times = glb.floats(&[0.0, 0.5, 1.0], "SCALAR", 3, true);

    // Node 1 is the lower joint and node 2 the upper one. Each clip lasts a second.
    let mut animations = vec![];
    for (name, keys) in [
        ("idle", vec![(2, Vec3::Z, [0.0, 5.0, 0.0])]),
        (
            "walk",
            vec![
                (2, Vec3::Z, [-20.0, 20.0, -20.0]),
                (1, Vec3::Y, [-10.0, 10.0, -10.0]),
            ],
        ),
        ("cast", vec![(2, Vec3::X, [0.0, -30.0, -30.0])]),
        ("hit", vec![(2, Vec3::X, [0.0, 25.0, 0.0])]),
        ("death", vec![(1, Vec3::X, [0.0, 45.0, 90.0])]),
    ] {
        let (mut channels, mut samplers) = (vec![], vec![]);
        for (node, axis, degrees) in keys {
            let values: Vec<f32> = degrees.iter().flat_map(|&d| quat(axis, d)).collect();
            let output = glb.floats(&values, "VEC4", 3, false);
            channels.push(json!({ "sampler": samplers.len(), "target": { "node": node, "path": "rotation" } }));
            samplers.push(json!({ "input": times, "output": output, "interpolation": "LINEAR" }));
        }
        animations.push(json!({ "name": name, "channels": channels, "samplers": samplers }));
    }

    let mut json = json!({
        "asset": { "version": "2.0", "generator": "kepler-anim tests/fixture.rs" },
        "scene": 0,
        "scenes": [{ "nodes": [0, 1] }],
        "nodes": [
            { "name": "figure", "mesh": 0, "skin": 0 },
            { "name": "lower", "children": [2] },
            { "name": "upper", "translation": [0.0, 1.0, 0.0] },
        ],
        "meshes": [{ "primitives": [{
            "attributes": { "POSITION": position, "NORMAL": normal, "JOINTS_0": joint, "WEIGHTS_0": weight },
            "indices": index,
            "material": 0,
        }] }],
        "materials": [{ "pbrMetallicRoughness": { "baseColorFactor": [0.6, 0.1, 0.05, 1.0] } }],
        "skins": [{ "joints": [1, 2], "inverseBindMatrices": inverse_bind, "skeleton": 1 }],
        "animations": animations,
        "accessors": glb.accessors,
        "bufferViews": glb.views,
        "buffers": [{ "byteLength": glb.bin.len().next_multiple_of(4) }],
    });
    edit(&mut json);
    glb.file(&json)
}

#[test]
fn the_fixture_is_the_one_this_test_makes() {
    let made = figure(|_| {});
    if std::env::var_os("KEPLER_BLESS").is_some() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/two-bones.glb");
        std::fs::write(path, &made).unwrap();
    }
    assert!(
        made == TEST_FIGURE,
        "run with KEPLER_BLESS=1 to write it again"
    );
}

fn model() -> Model {
    Model::from_glb(TEST_FIGURE).unwrap()
}

fn close(a: Vec3, b: Vec3) -> bool {
    (a - b).length() < 1e-5
}

#[test]
fn the_model_has_its_parts_joints_and_clips() {
    let model = model();
    assert_eq!(model.nodes.len(), 3);
    assert_eq!(model.order, [0, 1, 2]);
    assert_eq!(model.skins[0].joints, [1, 2]);
    assert_eq!(model.parts.len(), 1);
    assert_eq!(model.parts[0].positions.len(), 32);
    assert_eq!(model.parts[0].indices.len(), 3 * 20);
    assert_eq!(model.parts[0].color, [203, 89, 63]);
    let names: Vec<_> = model.clips.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["idle", "walk", "cast", "hit", "death"]);
    assert!(model.clips.iter().all(|c| c.seconds == 1.0));
    let (low, high) = model.bounds().unwrap();
    assert!(close(low, Vec3::new(-HALF, 0.0, -HALF)), "{low:?}");
    assert!(close(high, Vec3::new(HALF, 2.0, HALF)), "{high:?}");
}

#[test]
fn at_rest_the_skin_leaves_every_vertex_where_it_was() {
    let model = model();
    let skinned = model.skin(&model.rest());
    let part = &model.parts[0];
    for (got, want) in skinned[0].positions.iter().zip(&part.positions) {
        assert!(close(*got, *want), "{got:?} {want:?}");
    }
    assert_eq!(skinned[0].normals, part.normals);
}

/// The upper joint turns the top about its own place, one metre up. The middle gets half of that
/// move, and the bottom none.
#[test]
fn each_vertex_follows_its_joints_by_their_weights() {
    let model = model();
    let hit = model.clip("hit");
    // 25 degrees about X, at the middle of the clip.
    let pose = model.pose(hit, 0.5);
    let skinned = &model.skin(&pose)[0];
    let part = &model.parts[0];
    let turn = Quat::from_axis_angle(Vec3::X, 25.0 * PI / 180.0);
    let joint = Vec3::Y;
    for (v, (&p, w)) in part.positions.iter().zip(&part.weights).enumerate() {
        let top = joint + turn.rotate(p - joint);
        let want = p * w[0] + top * w[1];
        assert!(
            close(skinned.positions[v], want),
            "{v}: {:?} {want:?}",
            skinned.positions[v]
        );
    }
    // The normals of the top turn with it, and stay of length one.
    for (v, w) in part.weights.iter().enumerate() {
        let n = skinned.normals[v];
        assert!((n.length() - 1.0).abs() < 1e-5);
        if w[1] == 1.0 {
            assert!(close(n, turn.rotate(part.normals[v])), "{v}");
        }
    }
}

#[test]
fn a_child_joint_moves_with_its_parent() {
    let model = model();
    // The lower joint lies down by 90 degrees about X: the top, two metres up, ends at +Z.
    let pose = model.pose(model.clip("death"), 5.0);
    let globals = model.globals(&pose);
    assert!(close(globals[2].point(Vec3::ZERO), Vec3::Z));
    let skinned = &model.skin(&pose)[0];
    let top = skinned
        .positions
        .iter()
        .map(|p| p.z)
        .fold(f32::MIN, f32::max);
    assert!((top - 2.0).abs() < 1e-5);
}

#[test]
fn the_clip_follows_what_the_character_does() {
    let model = model();
    let clips = Clips::new(&model, &states());
    let name = |clip: Option<usize>| clip.map(|c| model.clips[c].name.as_str());
    for (doing, want) in [
        ("idle", "idle"),
        ("walk", "walk"),
        ("act", "cast"),
        ("hurt", "hit"),
        ("fall", "death"),
    ] {
        assert_eq!(name(clips.get(named(doing))), Some(want));
    }

    // Walks for a while, gets hurt, then falls.
    let mut animator = Animator::new(named("idle"), 0);
    let mut seen = vec![];
    for (tick, signs) in [
        (1, &["moving"][..]),
        (30, &["moving"]),
        (40, &["hurt", "moving"]),
        (200, &["fallen", "hurt"]),
        (500, &["fallen"]),
    ] {
        animator.update(states().of(signs), tick);
        let (clip, seconds) = animator.time(&model, &clips, tick, 0.5);
        seen.push((name(clip).unwrap(), seconds));
    }
    let tick = 1.0 / 60.0;
    let want = [
        ("walk", 0.5 * tick),
        // The same clip goes on.
        ("walk", 29.5 * tick),
        // A new one starts.
        ("hit", 0.5 * tick),
        ("death", 0.5 * tick),
        // Death holds its end, and walking would have looped.
        ("death", 1.0),
    ];
    for ((got, seconds), (name, want)) in seen.iter().zip(want) {
        assert_eq!(*got, name);
        assert!((seconds - want).abs() < 1e-6, "{name}: {seconds} {want}");
    }
    let mut walking = Animator::new(named("walk"), 0);
    walking.update(named("walk"), 90);
    let (_, seconds) = walking.time(&model, &clips, 90, 0.0);
    assert!((seconds - 0.5).abs() < 1e-6, "{seconds}");
}

/// A walk plays as fast as the character goes, and a new rate goes on from where the clip is.
#[test]
fn a_clip_plays_at_its_rate_without_a_jump() {
    let model = model();
    let clips = Clips::new(&model, &states());
    let mut walking = Animator::new(named("walk"), 0);
    walking.update_at_rate(named("walk"), 0, 0.5);
    let at = |a: &Animator, tick, part| a.time(&model, &clips, tick, part).1;
    // Half a second of the clip in a second of the game.
    assert!((at(&walking, 30, 0.0) - 0.25).abs() < 1e-6);
    walking.update_at_rate(named("walk"), 30, 1.5);
    assert!((at(&walking, 30, 0.0) - 0.25).abs() < 1e-6);
    // The tick before the update, and part of the way to it, at the new rate.
    let before = at(&walking, 29, 0.5);
    assert!(
        (before - (0.25 - 0.5 / 60.0 * 1.5)).abs() < 1e-6,
        "{before}"
    );
    assert!((at(&walking, 40, 0.0) - (0.25 + 10.0 / 60.0 * 1.5)).abs() < 1e-6);
    // A clip that starts again starts at rate 1, and before it began it is at its start.
    walking.update_at_rate(named("idle"), 50, 3.0);
    walking.update(named("idle"), 50);
    assert!((at(&walking, 49, 0.5) - 0.5 / 60.0).abs() < 1e-6);
    // A rate that isn't above 0 plays at 1.
    let mut stuck = Animator::new(named("walk"), 0);
    stuck.update_at_rate(named("walk"), 0, f32::NAN);
    assert!((at(&stuck, 30, 0.0) - 0.5).abs() < 1e-6);
}

#[test]
fn a_model_without_a_clip_plays_idle_or_rests() {
    let model = model();
    let only = |idle: &str| {
        let text = format!(
            "rest = \"idle\"\n[[state]]\nname = \"act\"\n[[state]]\nname = \"idle\"\nclips = [\"{idle}\"]\n"
        );
        States::new(&text).unwrap()
    };
    let states = only("IDLE");
    let clips = Clips::new(&model, &states);
    assert_eq!(clips.get(states.get("act").unwrap()), model.clip("idle"));
    let states = only("sleep");
    let none = Clips::new(&model, &states);
    assert_eq!(none.get(states.get("act").unwrap()), None);
    assert_eq!(model.pose(None, 0.3), model.rest());
}

#[test]
fn a_model_without_a_run_clip_runs_with_its_walk() {
    let model = model();
    let clips = Clips::new(&model, &states());
    assert!(!clips.has(named("run")) && clips.has(named("walk")));
    assert_eq!(clips.get(named("run")), model.clip("walk"));
    let states = States::new(&STATES.replace("clips = [\"run\"]", "clips = [\"cast\"]")).unwrap();
    let run = Clips::new(&model, &states);
    assert!(run.has(named("run")));
    assert_eq!(run.get(named("run")), model.clip("cast"));
}

/// Only the clips of looping states loop, also when another state shares their clip.
#[test]
fn the_clips_of_looping_states_loop() {
    let mut model = model();
    let clips = Clips::fit(&mut model, &states());
    let loops: Vec<_> = (model.clips.iter())
        .filter(|c| c.loops)
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(loops, ["idle", "walk"]);
    assert!(model.loops(model.clip("walk").unwrap()));
    assert!(!model.loops(model.clip("cast").unwrap()));
    assert!(!model.loops(99));
    assert_eq!(clips, Clips::new(&model, &states()));
}

#[test]
fn broken_files_are_refused_with_a_reason() {
    let broken = |edit: fn(&mut Value)| Model::from_glb(&figure(edit)).unwrap_err().to_string();
    assert_eq!(
        broken(|j| j["skins"][0]["joints"] = json!([1])),
        "skin 0: not one MAT4 per joint"
    );
    assert_eq!(
        broken(|j| j["nodes"][0]["children"] = json!([2])),
        "node 2 has two parents"
    );
    assert_eq!(
        broken(|j| j["meshes"][0]["primitives"][0]["mode"] = json!(9)),
        "node 0: no primitive mode 9"
    );
    assert_eq!(
        broken(|j| j["animations"][0]["samplers"][0]["interpolation"] = json!("SMOOTH")),
        "clip idle: no interpolation SMOOTH"
    );
    assert_eq!(
        broken(|j| j["buffers"][0]["uri"] = json!("data.bin")),
        "buffer 0: data.bin: another file needs Model::from_gltf"
    );
    assert!(broken(|j| j["accessors"][0]["count"] = json!(1000)).contains("goes past"));
}

#[test]
fn up_from_down_it_rises_until_the_clip_ends() {
    let model = model();
    // The fixture has no clip for standing up: its walk stands in, one second long.
    let standing = States::new(&STATES.replace("[\"stand-up\"]", "[\"walk\"]")).unwrap();
    let clips = Clips::new(&model, &standing);
    let (idle, fall, up) = (named("idle"), named("fall"), named("stand-up"));
    let mut animator = Animator::new(fall, 0);
    let mut seen = vec![];
    for tick in [10, 11, 40, 70, 71, 72] {
        let doing = animator.after(idle, &model, &clips, tick);
        animator.update(doing, tick);
        seen.push((tick, animator.doing()));
    }
    assert_eq!(
        seen,
        [
            (10, up),
            (11, up),
            (40, up),
            // A second after it began.
            (70, idle),
            (71, idle),
            (72, idle),
        ]
    );
    assert_eq!(animator.time(&model, &clips, 71, 0.0).0, model.clip("idle"));

    // Anything but resting ends it, and only falling leads to it.
    let mut rising = Animator::new(fall, 0);
    rising.update(up, 1);
    for doing in [named("walk"), named("hurt"), fall, named("act")] {
        assert_eq!(rising.after(doing, &model, &clips, 2), doing);
    }
    let hurt = Animator::new(named("hurt"), 0);
    assert_eq!(hurt.after(idle, &model, &clips, 1), idle);

    // A model without a clip of its own for standing up rests at once.
    let down = Animator::new(fall, 0);
    let without = Clips::new(&model, &states());
    assert_eq!(down.after(idle, &model, &without, 1), idle);
}

#[test]
fn a_state_after_one_with_an_after_plays_once_that_ends() {
    let model = model();
    // Stand-up plays the walk, one second long, then dust plays the cast.
    let chain = STATES.replace("[\"stand-up\"]", "[\"walk\"]")
        + "[[state]]\nname = \"dust\"\nclips = [\"cast\"]\nafter = \"stand-up\"\n";
    let chain = States::new(&chain).unwrap();
    let clips = Clips::new(&model, &chain);
    let named = |name| chain.get(name).unwrap();
    let (idle, up, dust) = (named("idle"), named("stand-up"), named("dust"));
    let cast = model.clips[model.clip("cast").unwrap()].seconds;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // A few seconds.
    let dust_ends = 70 + (cast * 60.0).ceil() as u64;
    let mut animator = Animator::new(named("fall"), 0);
    let mut seen = vec![];
    for tick in [10, 69, 70, dust_ends - 1, dust_ends, dust_ends + 1] {
        let doing = animator.after(idle, &model, &clips, tick);
        animator.update(doing, tick);
        seen.push(animator.doing());
    }
    assert_eq!(seen, [up, up, dust, dust, idle, idle]);
}
