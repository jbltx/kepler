//! What glTF draws besides triangles with one UV set: lines and points, sparse accessors, vertex
//! colors, a second UV set, the rest of a material, samplers, `KHR_texture_transform`, morph
//! targets, cameras and `KHR_lights_punctual`.

use kepler_anim::{
    Alpha, Filter, Interpolation, LightKind, Map, Mode, Model, Projection, Sampler, Wrap,
};
use kepler_math::Vec3;
use serde_json::{Value, json};

/// A `.gltf` whose numbers are in one `data:` buffer, added accessor by accessor.
struct Gltf {
    json: Value,
    bin: Vec<u8>,
}

impl Gltf {
    /// One triangle, (0, 0, 0), (2, 0, 0) and (0, 3, 0), without normals, on node 0 of the scene.
    fn new() -> Self {
        let mut gltf = Self {
            json: json!({
                "asset": { "version": "2.0" },
                "scene": 0,
                "scenes": [{ "nodes": [0] }],
                "nodes": [{ "mesh": 0 }],
                "meshes": [{ "primitives": [{ "attributes": {} }] }],
                "accessors": [],
                "bufferViews": [],
            }),
            bin: vec![],
        };
        let positions = gltf.floats(&[0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 3.0, 0.0], "VEC3");
        gltf.primitive()["attributes"]["POSITION"] = json!(positions);
        gltf
    }

    fn primitive(&mut self) -> &mut Value {
        &mut self.json["meshes"][0]["primitives"][0]
    }

    /// A buffer view of these bytes, on a multiple of four.
    fn view(&mut self, bytes: &[u8]) -> usize {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        let views = self.json["bufferViews"].as_array_mut().unwrap();
        views.push(json!({ "buffer": 0, "byteOffset": self.bin.len(), "byteLength": bytes.len() }));
        self.bin.extend(bytes);
        views.len() - 1
    }

    fn accessor(&mut self, accessor: Value) -> usize {
        let accessors = self.json["accessors"].as_array_mut().unwrap();
        accessors.push(accessor);
        accessors.len() - 1
    }

    fn floats(&mut self, values: &[f32], kind: &str) -> usize {
        let bytes: Vec<u8> = values.iter().flat_map(|f| f.to_le_bytes()).collect();
        let view = self.view(&bytes);
        let width = width(kind);
        self.accessor(json!({
            "bufferView": view, "componentType": 5126, "count": values.len() / width, "type": kind,
        }))
    }

    fn bytes(&mut self, values: &[u8], kind: &str, normalized: bool) -> usize {
        let view = self.view(values);
        self.accessor(json!({
            "bufferView": view, "componentType": 5121, "normalized": normalized,
            "count": values.len() / width(kind), "type": kind,
        }))
    }

    fn indices(&mut self, indices: &[u8]) {
        let accessor = self.bytes(indices, "SCALAR", false);
        self.primitive()["indices"] = json!(accessor);
    }

    fn read(mut self) -> Result<Model, String> {
        self.json["buffers"] = json!([{
            "uri": format!("data:;base64,{}", base64(&self.bin)),
            "byteLength": self.bin.len(),
        }]);
        let text = serde_json::to_vec(&self.json).unwrap();
        Model::from_gltf(&text, |_| Err("no files".into())).map_err(|e| e.to_string())
    }
}

fn width(kind: &str) -> usize {
    match kind {
        "SCALAR" => 1,
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" => 4,
        _ => panic!("{kind}"),
    }
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in bytes.chunks(3) {
        let word = chunk
            .iter()
            .enumerate()
            .fold(0u32, |w, (i, &b)| w | u32::from(b) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            text.push(char::from(ALPHABET[(word >> (18 - 6 * i) & 63) as usize]));
        }
    }
    text
}

/// A PNG of one pixel.
fn png(rgba: [u8; 4]) -> Vec<u8> {
    let mut out = vec![];
    let mut encoder = png::Encoder::new(&mut out, 1, 1);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&rgba).unwrap();
    writer.finish().unwrap();
    out
}

const P0: Vec3 = Vec3::ZERO;
const P1: Vec3 = Vec3::new(2.0, 0.0, 0.0);
const P2: Vec3 = Vec3::new(0.0, 3.0, 0.0);

fn with_mode(mode: u32, indices: &[u8]) -> Result<Model, String> {
    let mut gltf = Gltf::new();
    gltf.primitive()["mode"] = json!(mode);
    gltf.indices(indices);
    gltf.read()
}

#[test]
fn strips_fans_and_loops_become_lists() {
    let part = |mode, indices: &[u8]| with_mode(mode, indices).unwrap().parts.remove(0);
    let points = part(0, &[2, 0]);
    assert_eq!((points.mode, &*points.indices), (Mode::Points, &[2, 0][..]));
    // Without normals they aren't lit, and stay as they are.
    assert_eq!(points.normals, [Vec3::ZERO; 3]);
    let lines = part(1, &[0, 1, 1, 2]);
    assert_eq!(
        (lines.mode, &*lines.indices),
        (Mode::Lines, &[0, 1, 1, 2][..])
    );
    assert_eq!(&*part(2, &[0, 1, 2]).indices, [0, 1, 1, 2, 2, 0]);
    assert_eq!(&*part(3, &[0, 1, 2]).indices, [0, 1, 1, 2]);
    // A loop of one vertex and a strip of one make no line.
    assert!(part(2, &[1]).indices.is_empty());
    assert!(part(3, &[1]).indices.is_empty());
    // Triangles without normals get three vertices each, in their order.
    let strip = part(5, &[0, 1, 2, 0]);
    assert_eq!(strip.mode, Mode::Triangles);
    assert_eq!(strip.positions, [P0, P1, P2, P1, P0, P2]);
    assert_eq!(part(6, &[0, 1, 2]).positions, [P1, P2, P0]);
    assert!(part(5, &[0, 1]).indices.is_empty());
    assert_eq!(
        with_mode(1, &[0, 1, 2]).unwrap_err(),
        "node 0: indices that make no lines"
    );
    assert_eq!(
        with_mode(4, &[0, 1]).unwrap_err(),
        "node 0: indices that make no triangles"
    );
    assert_eq!(
        with_mode(7, &[0]).unwrap_err(),
        "node 0: no primitive mode 7"
    );
    assert_eq!(
        with_mode(0, &[3]).unwrap_err(),
        "node 0: an index past the last vertex"
    );
}

#[test]
fn a_sparse_accessor_replaces_some_elements() {
    let sparse = |gltf: &mut Gltf, indices: &[u8], kind: u32| {
        let indices = gltf.view(indices);
        let values: Vec<u8> = [5.0f32, 5.0, 5.0]
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .collect();
        let values = gltf.view(&values);
        json!({
            "count": 1,
            "indices": { "bufferView": indices, "componentType": kind },
            "values": { "bufferView": values },
        })
    };
    let mut gltf = Gltf::new();
    let replaced = sparse(&mut gltf, &[1], 5121);
    gltf.json["accessors"][0]["sparse"] = replaced;
    let part = &gltf.read().unwrap().parts[0];
    assert_eq!(part.positions[..3], [P0, Vec3::new(5.0, 5.0, 5.0), P2]);
    // Without a view, zeros are replaced.
    let mut gltf = Gltf::new();
    let replaced = sparse(&mut gltf, &[2], 5121);
    gltf.json["accessors"][0]["sparse"] = replaced;
    gltf.json["accessors"][0]
        .as_object_mut()
        .unwrap()
        .remove("bufferView");
    let part = &gltf.read().unwrap().parts[0];
    assert_eq!(part.positions[..3], [P0, P0, Vec3::new(5.0, 5.0, 5.0)]);
    for (indices, kind, why) in [
        (&[3][..], 5121, "a sparse index past the last element"),
        (
            &[1][..],
            5126,
            "sparse indices that aren't unsigned whole numbers",
        ),
    ] {
        let mut gltf = Gltf::new();
        let replaced = sparse(&mut gltf, indices, kind);
        gltf.json["accessors"][0]["sparse"] = replaced;
        assert_eq!(gltf.read().unwrap_err(), format!("accessor 0: {why}"));
    }
    let mut gltf = Gltf::new();
    let mut replaced = sparse(&mut gltf, &[1, 0], 5121);
    replaced["count"] = json!(2);
    gltf.json["accessors"][0]["sparse"] = replaced;
    // Two indices, but values for only one.
    assert_eq!(
        gltf.read().unwrap_err(),
        "accessor 0: sparse values: it goes past its buffer view"
    );
    let mut gltf = Gltf::new();
    let values: Vec<u8> = [5.0f32; 6].iter().flat_map(|f| f.to_le_bytes()).collect();
    let (indices, values) = (gltf.view(&[1, 0]), gltf.view(&values));
    gltf.json["accessors"][0]["sparse"] = json!({
        "count": 2,
        "indices": { "bufferView": indices, "componentType": 5121 },
        "values": { "bufferView": values },
    });
    assert_eq!(
        gltf.read().unwrap_err(),
        "accessor 0: sparse indices that don't rise"
    );
}

#[test]
fn vertex_colors_and_a_second_uv_set_are_read() {
    let mut gltf = Gltf::new();
    let colors = gltf.floats(&[1.0, 0.5, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], "VEC3");
    let uvs = gltf.floats(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0], "VEC2");
    gltf.primitive()["attributes"]["COLOR_0"] = json!(colors);
    gltf.primitive()["attributes"]["TEXCOORD_1"] = json!(uvs);
    let part = &gltf.read().unwrap().parts[0];
    // Without an alpha of their own they are opaque. Unwelded, as the triangle has no normals.
    assert_eq!(part.colors[0], [1.0, 0.5, 0.0, 1.0]);
    assert_eq!(part.colors.len(), 3);
    assert_eq!(&*part.uvs1, [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]);
    assert!(part.uvs.is_empty());
    // Bytes from 0 to 1, with alpha.
    let mut gltf = Gltf::new();
    let colors = gltf.bytes(
        &[255, 0, 0, 51, 0, 255, 0, 255, 0, 0, 255, 255],
        "VEC4",
        true,
    );
    gltf.primitive()["attributes"]["COLOR_0"] = json!(colors);
    let part = &gltf.read().unwrap().parts[0];
    assert_eq!(part.colors[0], [1.0, 0.0, 0.0, 0.2]);
    let mut gltf = Gltf::new();
    let colors = gltf.floats(&[1.0, 0.5], "VEC2");
    gltf.primitive()["attributes"]["COLOR_0"] = json!(colors);
    assert_eq!(
        gltf.read().unwrap_err(),
        "node 0: not one COLOR_0 for each POSITION"
    );
}

/// The triangle with a material of `material`, every texture of which is a white pixel.
fn material(material: Value) -> Gltf {
    let mut gltf = Gltf::new();
    let uvs = gltf.floats(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0], "VEC2");
    gltf.primitive()["attributes"]["TEXCOORD_0"] = json!(uvs);
    gltf.primitive()["attributes"]["TEXCOORD_1"] = json!(uvs);
    gltf.primitive()["material"] = json!(0);
    gltf.json["materials"] = json!([material]);
    let picture = png([255; 4]);
    gltf.json["images"] = json!([{
        "uri": format!("data:image/png;base64,{}", base64(&picture)),
    }]);
    gltf.json["textures"] = json!([{ "source": 0 }, { "source": 0, "sampler": 0 }]);
    gltf.json["samplers"] = json!([{
        "magFilter": 9728, "minFilter": 9986, "wrapS": 33071, "wrapT": 33648,
    }]);
    gltf
}

#[test]
fn the_rest_of_a_material_is_read() {
    let model = material(json!({
        "pbrMetallicRoughness": { "baseColorFactor": [1.0, 1.0, 1.0, 0.25] },
        "normalTexture": { "index": 0, "scale": 0.5 },
        "occlusionTexture": { "index": 1, "texCoord": 1, "strength": 0.75 },
        "emissiveTexture": { "index": 0 },
        "emissiveFactor": [1.0, 0.5, 0.25],
        "alphaMode": "MASK",
        "doubleSided": true,
    }))
    .read()
    .unwrap();
    let part = &model.parts[0];
    assert_eq!(part.opacity, 0.25);
    assert_eq!(part.alpha, Alpha::Mask { cutoff: 0.5 });
    assert!(part.double_sided);
    assert_eq!(part.emissive, [1.0, 0.5, 0.25]);
    let t = &part.textures;
    let normal = t.normal.as_ref().unwrap();
    assert_eq!((normal.set, normal.strength), (0, 0.5));
    assert_eq!(normal.sampler, Sampler::default());
    let occlusion = t.occlusion.as_ref().unwrap();
    assert_eq!((occlusion.set, occlusion.strength), (1, 0.75));
    assert_eq!(
        occlusion.sampler,
        Sampler {
            wrap: [Wrap::Clamp, Wrap::Mirror],
            magnify: Filter::Nearest,
            minify: Filter::Nearest,
            mipmaps: Some(Filter::Linear),
        }
    );
    assert_eq!(occlusion.transform, Map::IDENTITY);
    assert_eq!(&*t.emissive.as_ref().unwrap().image.rgba, [255; 4]);
    let blend = material(json!({ "alphaMode": "BLEND", "alphaCutoff": 0.2 }))
        .read()
        .unwrap();
    assert_eq!(blend.parts[0].alpha, Alpha::Blend);
    assert!(!blend.parts[0].double_sided);
    let cut = material(json!({ "alphaMode": "MASK", "alphaCutoff": 0.2 }))
        .read()
        .unwrap();
    assert_eq!(cut.parts[0].alpha, Alpha::Mask { cutoff: 0.2 });
    let plain = material(json!({})).read().unwrap();
    assert_eq!(plain.parts[0].alpha, Alpha::Opaque);
    assert_eq!(plain.parts[0].emissive, [0.0; 3]);
    assert_eq!(
        material(json!({ "alphaMode": "SOME" })).read().unwrap_err(),
        "node 0: no alpha mode SOME"
    );
    assert_eq!(
        material(json!({ "alphaMode": "MASK", "alphaCutoff": -1.0 }))
            .read()
            .unwrap_err(),
        "node 0: an alpha cutoff below zero"
    );
}

#[test]
fn every_filter_and_wrap_of_a_sampler_is_read() {
    let read = |sampler: Value| {
        let mut gltf = material(json!({
            "pbrMetallicRoughness": { "baseColorTexture": { "index": 1 } },
        }));
        gltf.json["samplers"] = json!([sampler]);
        gltf.read()
            .map(|m| m.parts[0].textures.base_color.clone().unwrap().sampler)
    };
    let min = |filter: u32| read(json!({ "minFilter": filter })).unwrap();
    let pairs = [
        (9728, Filter::Nearest, None),
        (9729, Filter::Linear, None),
        (9984, Filter::Nearest, Some(Filter::Nearest)),
        (9985, Filter::Linear, Some(Filter::Nearest)),
        (9986, Filter::Nearest, Some(Filter::Linear)),
        (9987, Filter::Linear, Some(Filter::Linear)),
    ];
    for (filter, minify, mipmaps) in pairs {
        let got = min(filter);
        assert_eq!((got.minify, got.mipmaps), (minify, mipmaps), "{filter}");
    }
    let got = read(json!({ "magFilter": 9729, "wrapS": 10497, "wrapT": 33071 })).unwrap();
    assert_eq!(
        (got.magnify, got.wrap),
        (Filter::Linear, [Wrap::Repeat, Wrap::Clamp])
    );
    assert_eq!(read(json!({})).unwrap(), Sampler::default());
    for (sampler, why) in [
        (json!({ "wrapS": 1 }), "no wrap mode 1"),
        (json!({ "magFilter": 9984 }), "no magnification filter 9984"),
        (json!({ "minFilter": 1 }), "no minification filter 1"),
    ] {
        assert_eq!(
            read(sampler).unwrap_err(),
            format!("texture 1: sampler 0: {why}")
        );
    }
    let mut gltf = material(json!({
        "pbrMetallicRoughness": { "baseColorTexture": { "index": 1 } },
    }));
    gltf.json["samplers"] = json!([]);
    assert_eq!(gltf.read().unwrap_err(), "texture 1: no sampler 0");
}

#[test]
fn a_texture_transform_moves_turns_and_scales_the_uvs_in_that_order() {
    let model = material(json!({
        "pbrMetallicRoughness": { "baseColorTexture": {
            "index": 0,
            "extensions": { "KHR_texture_transform": {
                "offset": [0.5, 0.25],
                "rotation": std::f32::consts::FRAC_PI_2,
                "scale": [2.0, 3.0],
                "texCoord": 1,
            } },
        } },
    }))
    .read()
    .unwrap();
    let map = model.parts[0].textures.base_color.clone().unwrap();
    assert_eq!(map.set, 1, "its texCoord wins");
    let [a, b, c, d, e, f] = map.transform;
    // A quarter turn: U becomes -V, V becomes U, after scaling.
    let (u, v) = (1.0, 0.0);
    let (x, y) = (a * u + b * v + c, d * u + e * v + f);
    assert!(
        (x - 0.5).abs() < 1e-6 && (y - -1.75).abs() < 1e-6,
        "{x} {y}"
    );
    let (u, v) = (0.0, 1.0);
    let (x, y) = (a * u + b * v + c, d * u + e * v + f);
    assert!((x - 3.5).abs() < 1e-6 && (y - 0.25).abs() < 1e-6, "{x} {y}");
    // Required, it is still read.
    let mut gltf = material(json!({}));
    gltf.json["extensionsRequired"] = json!(["KHR_texture_transform", "KHR_lights_punctual"]);
    assert!(gltf.read().is_ok());
    let mut gltf = material(json!({}));
    gltf.json["extensionsRequired"] = json!(["KHR_texture_transform", "KHR_materials_sheen"]);
    assert_eq!(
        gltf.read().unwrap_err(),
        "needs the extension KHR_materials_sheen, which isn't supported"
    );
    assert_eq!(
        material(json!({ "emissiveTexture": { "index": 0, "texCoord": 2 } }))
            .read()
            .unwrap_err(),
        "texture 0: only TEXCOORD_0 and TEXCOORD_1 are supported"
    );
}

#[test]
fn a_texture_of_the_second_set_needs_its_uvs() {
    let mut gltf = material(json!({ "occlusionTexture": { "index": 0, "texCoord": 1 } }));
    gltf.primitive()["attributes"]
        .as_object_mut()
        .unwrap()
        .remove("TEXCOORD_1");
    assert_eq!(
        gltf.read().unwrap_err(),
        "node 0: a texture needs TEXCOORD_1"
    );
}

/// The triangle with two morph targets: one moves vertex 1 out of its plane along Z, one moves
/// vertex 2 along X.
fn morphing(edit: impl FnOnce(&mut Gltf)) -> Result<Model, String> {
    let mut gltf = Gltf::new();
    let up = gltf.floats(&[0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0], "VEC3");
    let along = gltf.floats(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0], "VEC3");
    gltf.primitive()["targets"] = json!([{ "POSITION": up }, { "POSITION": along }]);
    gltf.json["meshes"][0]["weights"] = json!([0.5, 0.0]);
    edit(&mut gltf);
    gltf.read()
}

/// The animation of the weights of node 0: two keys, a second apart.
fn weights_clip(gltf: &mut Gltf, interpolation: &str, values: &[f32]) {
    let times = gltf.floats(&[0.0, 1.0], "SCALAR");
    let output = gltf.floats(values, "SCALAR");
    gltf.json["animations"] = json!([{
        "channels": [{ "sampler": 0, "target": { "node": 0, "path": "weights" } }],
        "samplers": [{ "input": times, "output": output, "interpolation": interpolation }],
    }]);
}

#[test]
fn morph_targets_move_the_vertices_by_their_weights() {
    let model = morphing(|_| {}).unwrap();
    assert_eq!(model.nodes[0].weights, [0.5, 0.0]);
    let part = &model.parts[0];
    assert_eq!(part.targets.len(), 2);
    // Unwelded, as the triangle has no normals.
    assert_eq!(part.targets[0].positions[1], Vec3::Z);
    // The normals are made flat, and a pose makes them again from the morphed faces.
    assert!(part.flat);
    assert!(part.targets.iter().all(|t| t.normals.is_empty()));
    let rest = &model.skin(&model.rest())[0];
    assert_eq!(rest.positions[1], Vec3::new(2.0, 0.0, 0.5));
    assert!(rest.normals.iter().all(|n| (n.length() - 1.0).abs() < 1e-5));
    // The node's own weights win over those of the mesh.
    let model = morphing(|g| g.json["nodes"][0]["weights"] = json!([0.0, 2.0])).unwrap();
    let rest = &model.skin(&model.rest())[0];
    assert_eq!(rest.positions[1..3], [P1, Vec3::new(2.0, 3.0, 0.0)]);
    // Both targets at once turn the face otherwise than the sum of what each turns it.
    let model = morphing(|g| g.json["nodes"][0]["weights"] = json!([1.0, 1.0])).unwrap();
    let rest = &model.skin(&model.rest())[0];
    let [a, b, c] = [P0, P1 + Vec3::Z, P2 + Vec3::X];
    let face = (b - a).cross(c - a).normalized().unwrap();
    for n in &rest.normals {
        assert!((*n - face).length() < 1e-5, "{n:?} isn't {face:?}");
    }
    // Without weights, none of each.
    let model = morphing(|g| {
        g.json["meshes"][0]
            .as_object_mut()
            .unwrap()
            .remove("weights");
    })
    .unwrap();
    assert_eq!(model.nodes[0].weights, [0.0, 0.0]);
    assert_eq!(
        model.skin(&model.rest())[0].positions,
        model.parts[0].positions
    );
    assert_eq!(
        morphing(|g| g.json["nodes"][0]["weights"] = json!([1.0])).unwrap_err(),
        "node 0: not one weight for each morph target"
    );
}

#[test]
fn a_morph_target_may_move_normals_and_a_clip_may_change_the_weights() {
    let model = morphing(|g| {
        let normals = g.floats(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0], "VEC3");
        let tilt = g.floats(&[1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0], "VEC3");
        g.primitive()["attributes"]["NORMAL"] = json!(normals);
        g.primitive()["targets"][1]["NORMAL"] = json!(tilt);
        weights_clip(g, "LINEAR", &[0.0, 0.0, 1.0, 1.0]);
    })
    .unwrap();
    let clip = &model.clips[0];
    assert_eq!(clip.seconds, 1.0);
    assert_eq!(clip.morphs[0].interpolation, Interpolation::Linear);
    let half = model.pose(Some(0), 0.5);
    assert_eq!(half.weights[0], [0.5, 0.5]);
    let posed = &model.skin(&half)[0];
    assert_eq!(posed.positions[2], Vec3::new(0.5, 3.0, 0.0));
    // Half of the tilt added, then of length one.
    let n = posed.normals[0];
    let want = Vec3::new(1.0, 0.0, 2.0) * (1.0 / 5.0_f32.sqrt());
    assert!((n - want).length() < 1e-5, "{n:?}");
    // Steps hold, and cubic splines meet their values.
    let step = morphing(|g| weights_clip(g, "STEP", &[0.0, 0.0, 1.0, 1.0])).unwrap();
    assert_eq!(step.pose(Some(0), 0.9).weights[0], [0.0, 0.0]);
    assert_eq!(step.pose(Some(0), 1.0).weights[0], [1.0, 1.0]);
    // In-tangents, values and out-tangents of both targets, at each key.
    let cubic = [0.0, 0.0, 0.2, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
    let cubic = morphing(|g| weights_clip(g, "CUBICSPLINE", &cubic)).unwrap();
    assert_eq!(cubic.pose(Some(0), 0.0).weights[0], [0.2, 0.0]);
    assert_eq!(cubic.pose(Some(0), 1.0).weights[0], [1.0, 0.0]);
    assert_eq!(cubic.pose(Some(0), 0.5).weights[0], [0.6, 0.0]);
    assert_eq!(cubic.pose(Some(0), -1.0).weights[0], [0.2, 0.0]);
    // A clip of another model with the node takes its morphs too.
    let mut other = morphing(|g| g.json["nodes"][0]["name"] = json!("box")).unwrap();
    let named = morphing(|g| {
        g.json["nodes"][0]["name"] = json!("box");
        weights_clip(g, "LINEAR", &[0.0, 0.0, 1.0, 1.0]);
    })
    .unwrap();
    let added = other.add_clip(&named, 0, "morph").unwrap();
    assert_eq!(other.clips[added].morphs.len(), 1);
    assert_eq!(other.clips[added].seconds, 1.0);
}

#[test]
fn broken_morphs_are_refused_with_a_reason() {
    assert_eq!(
        morphing(|g| weights_clip(g, "LINEAR", &[0.0, 1.0])).unwrap_err(),
        "clip clip 0: not one weight for each morph target and time"
    );
    assert_eq!(
        morphing(|g| {
            let wrong = g.floats(&[0.0; 6], "VEC3");
            g.primitive()["targets"][0]["POSITION"] = json!(wrong);
        })
        .unwrap_err(),
        "node 0: morph target 0: not one POSITION for each vertex"
    );
    let mut gltf = Gltf::new();
    weights_clip(&mut gltf, "LINEAR", &[0.0, 1.0]);
    assert_eq!(
        gltf.read().unwrap_err(),
        "clip clip 0: a channel of weights for a node without morph targets"
    );
    let two = morphing(|g| {
        let first = g.json["meshes"][0]["primitives"][0].clone();
        let mut second = first.clone();
        second["targets"] = json!([]);
        g.json["meshes"][0]["primitives"] = json!([first, second]);
    });
    assert_eq!(
        two.unwrap_err(),
        "node 0: primitives with different numbers of morph targets"
    );
    // A target without positions moves none.
    let model = morphing(|g| g.primitive()["targets"][1] = json!({})).unwrap();
    assert_eq!(model.parts[0].targets[1].positions, [Vec3::ZERO; 3]);
}

#[test]
fn cameras_and_lights_of_the_scene_are_read() {
    let mut gltf = Gltf::new();
    gltf.json["nodes"] = json!([
        { "mesh": 0, "children": [1, 2, 3, 4] },
        { "camera": 0 },
        { "camera": 1 },
        { "extensions": { "KHR_lights_punctual": { "light": 0 } } },
        { "extensions": { "KHR_lights_punctual": { "light": 1 } } },
        // Not in the scene.
        { "camera": 0, "extensions": { "KHR_lights_punctual": { "light": 2 } } },
    ]);
    gltf.json["cameras"] = json!([
        { "type": "perspective", "perspective": { "yfov": 0.8, "znear": 0.1 } },
        {
            "type": "orthographic",
            "orthographic": { "xmag": 2.0, "ymag": 1.0, "znear": 0.0, "zfar": 10.0 },
        },
    ]);
    gltf.json["extensions"] = json!({ "KHR_lights_punctual": { "lights": [
        { "type": "spot", "color": [1.0, 0.5, 0.0], "intensity": 20.0, "range": 5.0,
          "spot": { "innerConeAngle": 0.2, "outerConeAngle": 0.4 } },
        { "type": "directional", "range": 3.0 },
        { "type": "point" },
    ] } });
    let model = gltf.read().unwrap();
    assert_eq!(model.cameras.len(), 2);
    assert_eq!(model.cameras[0].node, 1);
    assert_eq!(
        model.cameras[0].projection,
        Projection::Perspective {
            y_fov: 0.8,
            aspect: None,
            near: 0.1,
            far: None
        }
    );
    assert_eq!(
        model.cameras[1].projection,
        Projection::Orthographic {
            x_mag: 2.0,
            y_mag: 1.0,
            near: 0.0,
            far: 10.0
        }
    );
    assert_eq!(model.lights.len(), 2);
    let spot = model.lights[0];
    assert_eq!(spot.node, 3);
    assert_eq!(
        spot.kind,
        LightKind::Spot {
            inner: 0.2,
            outer: 0.4
        }
    );
    assert_eq!(
        (spot.color, spot.intensity, spot.range),
        ([1.0, 0.5, 0.0], 20.0, Some(5.0))
    );
    // A directional light reaches without end, whatever its range says.
    let sun = model.lights[1];
    assert_eq!(
        (sun.kind, sun.color, sun.intensity, sun.range),
        (LightKind::Directional, [1.0; 3], 1.0, None)
    );
}

#[test]
fn broken_cameras_and_lights_are_refused_with_a_reason() {
    let camera = |camera: Value| {
        let mut gltf = Gltf::new();
        gltf.json["nodes"][0]["camera"] = json!(0);
        gltf.json["cameras"] = json!([camera]);
        gltf.read().unwrap_err()
    };
    let at = |why: &str| format!("node 0: camera 0: {why}");
    let bad = at("a field of view, an aspect or a near and far that can't be");
    for perspective in [
        json!({ "yfov": 0.0, "znear": 0.1 }),
        json!({ "yfov": 4.0, "znear": 0.1 }),
        json!({ "yfov": 1.0, "znear": 0.0 }),
        json!({ "yfov": 1.0, "znear": 1.0, "zfar": 0.5 }),
        json!({ "yfov": 1.0, "znear": 1.0, "aspectRatio": 0.0 }),
    ] {
        let got = camera(json!({ "type": "perspective", "perspective": perspective }));
        assert_eq!(got, bad);
    }
    let got = camera(json!({
        "type": "orthographic",
        "orthographic": { "xmag": 0.0, "ymag": 1.0, "znear": 0.0, "zfar": 1.0 },
    }));
    assert_eq!(got, at("a size or a near and far that can't be"));
    assert_eq!(
        camera(json!({ "type": "fisheye" })),
        at("no fisheye projection")
    );
    assert_eq!(
        camera(json!({ "type": "perspective" })),
        at("no perspective projection")
    );
    let mut gltf = Gltf::new();
    gltf.json["nodes"][0]["camera"] = json!(3);
    assert_eq!(gltf.read().unwrap_err(), "node 0: camera 3: there is none");

    let light = |light: Value| {
        let mut gltf = Gltf::new();
        gltf.json["nodes"][0]["extensions"] = json!({ "KHR_lights_punctual": { "light": 0 } });
        gltf.json["extensions"] = json!({ "KHR_lights_punctual": { "lights": [light] } });
        gltf.read()
    };
    let at = |why: &str| format!("node 0: light 0: {why}");
    assert_eq!(
        light(json!({ "type": "laser" })).unwrap_err(),
        at("no laser light")
    );
    for spot in [
        json!({ "innerConeAngle": 0.5, "outerConeAngle": 0.4 }),
        json!({ "outerConeAngle": 2.0 }),
    ] {
        assert_eq!(
            light(json!({ "type": "spot", "spot": spot })).unwrap_err(),
            at("cone angles that can't be")
        );
    }
    for wrong in [
        json!({ "type": "point", "intensity": -1.0 }),
        json!({ "type": "point", "range": 0.0 }),
    ] {
        assert_eq!(
            light(wrong).unwrap_err(),
            at("an intensity or a range that can't be")
        );
    }
    // A spot without angles has those of glTF.
    let spot = light(json!({ "type": "spot" })).unwrap().lights[0];
    assert_eq!(
        spot.kind,
        LightKind::Spot {
            inner: 0.0,
            outer: std::f32::consts::FRAC_PI_4
        }
    );
    let mut gltf = Gltf::new();
    gltf.json["nodes"][0]["extensions"] = json!({ "KHR_lights_punctual": { "light": 0 } });
    assert_eq!(gltf.read().unwrap_err(), "node 0: light 0: there is none");
}
