//! What a GLB file shows: the nodes of its scene, and their normals.

use kepler_anim::Model;
use kepler_math::Vec3;
use serde_json::{Value, json};

/// Two triangles that share an edge and fold along it, with indices, on two nodes that use the
/// same mesh. Node 1 is a child of node 0. `edit` changes the JSON.
fn glb(edit: impl FnOnce(&mut Value)) -> Vec<u8> {
    let floats = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
    let mut bin = floats(&[
        0.0, 0.0, 0.0, //
        1.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, //
        0.0, 0.0, 1.0,
    ]);
    let normals = bin.len();
    bin.extend(floats(&[1.0, 1.0, 0.0].repeat(4)));
    let indices = bin.len();
    bin.extend([0u16, 1, 2, 0, 2, 3].iter().flat_map(|i| i.to_le_bytes()));
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let mut json = json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }, { "nodes": [2] }],
        "nodes": [
            { "mesh": 0, "children": [1] },
            { "mesh": 0, "translation": [5.0, 0.0, 0.0] },
            { "mesh": 0, "translation": [9.0, 0.0, 0.0] },
        ],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "indices": 2 }] }],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3" },
            { "bufferView": 0, "byteOffset": normals, "componentType": 5126, "count": 4, "type": "VEC3" },
            { "bufferView": 0, "byteOffset": indices, "componentType": 5123, "count": 6, "type": "SCALAR" },
        ],
        "bufferViews": [{ "buffer": 0, "byteLength": bin.len() }],
        "buffers": [{ "byteLength": bin.len() }],
    });
    edit(&mut json);
    let mut text = serde_json::to_vec(&json).unwrap();
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    let word = |n: usize| u32::try_from(n).unwrap().to_le_bytes();
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(word(28 + text.len() + bin.len()));
    out.extend(word(text.len()));
    out.extend(b"JSON");
    out.extend(text);
    out.extend(word(bin.len()));
    out.extend(b"BIN\0");
    out.extend(bin);
    out
}

fn shown_nodes(model: &Model) -> Vec<usize> {
    model.parts.iter().map(|p| p.node).collect()
}

#[test]
fn only_the_nodes_of_the_scene_are_shown() {
    let model = Model::from_glb(&glb(|_| {})).unwrap();
    assert_eq!(shown_nodes(&model), [0, 1]);
    // Every node is still there, for skins and clips.
    assert_eq!(model.nodes.len(), 3);
    let other = Model::from_glb(&glb(|j| j["scene"] = json!(1))).unwrap();
    assert_eq!(shown_nodes(&other), [2]);
    // Without `scene`, the first one.
    let first = Model::from_glb(&glb(|j| j["scene"] = Value::Null)).unwrap();
    assert_eq!(shown_nodes(&first), [0, 1]);
    // Without scenes, all of them.
    let all = Model::from_glb(&glb(|j| {
        let j = j.as_object_mut().unwrap();
        j.remove("scene");
        j.remove("scenes");
    }))
    .unwrap();
    assert_eq!(shown_nodes(&all), [0, 1, 2]);
}

#[test]
fn a_scene_that_isnt_there_is_refused() {
    let broken = |edit: fn(&mut Value)| Model::from_glb(&glb(edit)).unwrap_err().to_string();
    assert_eq!(broken(|j| j["scene"] = json!(4)), "no scene 4");
    assert_eq!(
        broken(|j| j["scenes"][0]["nodes"] = json!([7])),
        "the scene has no node 7"
    );
}

#[test]
fn without_normals_each_triangle_is_flat() {
    let model = Model::from_glb(&glb(|_| {})).unwrap();
    let part = &model.parts[0];
    // The shared edge is split, so the fold stays sharp.
    assert_eq!(part.positions.len(), 6);
    assert_eq!(&*part.indices, [0, 1, 2, 3, 4, 5]);
    assert_eq!(part.normals[..3], [Vec3::Z; 3]);
    assert_eq!(part.normals[3..], [Vec3::X; 3]);
    assert_eq!(part.positions[4], Vec3::Y);
}

#[test]
fn normals_stay_square_to_a_surface_scaled_unevenly() {
    let model = Model::from_glb(&glb(|j| {
        j["meshes"][0]["primitives"][0]["attributes"]["NORMAL"] = json!(1);
        j["nodes"][0]["scale"] = json!([1.0, 3.0, 1.0]);
    }))
    .unwrap();
    let skinned = model.skin(&model.rest());
    // The normal (1, 1, 0) is square to the edge from X to Y. Scaled, the edge goes from (1, 0, 0)
    // to (0, 3, 0), so the normal leans towards X: (3, 1, 0), made length one.
    let n = skinned[0].normals[0];
    let edge = skinned[0].positions[2] - skinned[0].positions[1];
    assert!(n.dot(edge).abs() < 1e-6, "{n:?}");
    assert!((n - Vec3::new(3.0, 1.0, 0.0).normalized().unwrap()).length() < 1e-6);
}
