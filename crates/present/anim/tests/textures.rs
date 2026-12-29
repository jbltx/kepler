//! The pictures of materials: a GLB with a PNG base color and a JPEG normal map.
//!
//! `fixtures/halves.jpg` is 16 by 16 pixels, red on the left half and blue on the right, made with
//! `magick -size 8x16 xc:'#ff0000' -size 8x16 xc:'#0000ff' +append -strip -sampling-factor 1x1
//! -quality 100 halves.jpg`.

use kepler_anim::Model;
use serde_json::{Value, json};

const JPEG: &[u8] = include_bytes!("../fixtures/halves.jpg");

/// A PNG of two pixels: green, then half transparent white.
fn png() -> Vec<u8> {
    let mut out = vec![];
    let mut encoder = png::Encoder::new(&mut out, 2, 1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer
        .write_image_data(&[0, 255, 0, 255, 255, 255, 255, 128])
        .unwrap();
    writer.finish().unwrap();
    out
}

/// One triangle in two parts that share the material. `edit` changes the JSON.
fn glb(edit: impl FnOnce(&mut Value)) -> Vec<u8> {
    let mut bin = vec![];
    let mut views = vec![];
    let mut add = |bytes: &[u8]| {
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        views.push(json!({ "buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len() }));
        bin.extend(bytes);
        views.len() - 1
    };
    let floats = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
    let positions = add(&floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]));
    let uvs = add(&floats(&[0.0, 1.0, 1.0, 1.0, 0.0, 0.0]));
    let png = add(&png());
    let jpeg = add(JPEG);
    let primitive = json!({
        "attributes": { "POSITION": 0, "TEXCOORD_0": 1 },
        "material": 0,
    });
    let mut json = json!({
        "asset": { "version": "2.0" },
        "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [primitive, primitive] }],
        "materials": [{
            "pbrMetallicRoughness": {
                "baseColorFactor": [1.0, 1.0, 1.0, 1.0],
                "baseColorTexture": { "index": 0 },
                "roughnessFactor": 0.25,
                "metallicFactor": 0.75,
                "metallicRoughnessTexture": { "index": 0 },
            },
            "normalTexture": { "index": 1 },
        }],
        "textures": [{ "source": 0, "sampler": 0 }, { "source": 1 }],
        "samplers": [{ "magFilter": 9729 }],
        "images": [
            { "bufferView": png, "mimeType": "image/png" },
            { "bufferView": jpeg, "mimeType": "image/jpeg" },
        ],
        "accessors": [
            { "bufferView": positions, "componentType": 5126, "count": 3, "type": "VEC3" },
            { "bufferView": uvs, "componentType": 5126, "count": 3, "type": "VEC2" },
        ],
        "bufferViews": views,
        "buffers": [{ "byteLength": bin.len() }],
    });
    edit(&mut json);
    let mut text = serde_json::to_vec(&json).unwrap();
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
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

#[test]
fn a_png_base_color_is_read_pixel_for_pixel() {
    let model = Model::from_glb(&glb(|_| {})).unwrap();
    let part = &model.parts[0];
    assert_eq!(&*part.uvs, [[0.0, 1.0], [1.0, 1.0], [0.0, 0.0]]);
    let color = &part.textures.base_color.as_ref().unwrap().image;
    assert_eq!((color.width, color.height), (2, 1));
    assert_eq!(&*color.rgba, [0, 255, 0, 255, 255, 255, 255, 128]);
}

#[test]
fn a_jpeg_normal_map_is_read_with_its_colors() {
    let model = Model::from_glb(&glb(|_| {})).unwrap();
    let normal = &model.parts[0].textures.normal.as_ref().unwrap().image;
    assert_eq!((normal.width, normal.height), (16, 16));
    assert_eq!(normal.rgba.len(), 16 * 16 * 4);
    let pixel = |x: usize, y: usize| {
        let at = 4 * (y * 16 + x);
        <[u8; 4]>::try_from(&normal.rgba[at..at + 4]).unwrap()
    };
    // JPEG loses a little.
    let near = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(&a, b)| a.abs_diff(b) <= 8);
    assert!(near(pixel(2, 3), [255, 0, 0, 255]), "{:?}", pixel(2, 3));
    assert!(near(pixel(13, 12), [0, 0, 255, 255]), "{:?}", pixel(13, 12));
}

#[test]
fn the_metallic_roughness_picture_and_factors_are_read() {
    let model = Model::from_glb(&glb(|_| {})).unwrap();
    let part = &model.parts[0];
    assert_eq!((part.roughness, part.metalness), (0.25, 0.75));
    let picture = &part.textures.metallic_roughness.as_ref().unwrap().image;
    assert_eq!(&*picture.rgba, [0, 255, 0, 255, 255, 255, 255, 128]);
}

#[test]
fn without_factors_a_part_is_rough_metal_as_gltf_says() {
    let model = Model::from_glb(&glb(|j| {
        j["materials"] = json!([{}]);
        j["meshes"][0]["primitives"][0]["attributes"] = json!({ "POSITION": 0 });
    }))
    .unwrap();
    let part = &model.parts[0];
    assert_eq!((part.roughness, part.metalness), (1.0, 1.0));
    assert_eq!(part.textures.metallic_roughness, None);
}

#[test]
fn parts_that_share_a_picture_share_its_bytes() {
    let model = Model::from_glb(&glb(|_| {})).unwrap();
    let [a, b] = [0, 1].map(|i| model.parts[i].textures.base_color.clone().unwrap().image);
    assert!(std::sync::Arc::ptr_eq(&a.rgba, &b.rgba));
}

#[test]
fn a_part_without_textures_needs_no_uvs() {
    let model = Model::from_glb(&glb(|j| {
        j["materials"] = json!([{}]);
        j["meshes"][0]["primitives"][0]["attributes"] = json!({ "POSITION": 0 });
    }))
    .unwrap();
    let part = &model.parts[0];
    assert!(part.uvs.is_empty());
    assert_eq!(part.textures, kepler_anim::Textures::default());
}

#[test]
fn broken_pictures_are_refused_with_a_reason() {
    let broken = |edit: fn(&mut Value)| Model::from_glb(&glb(edit)).unwrap_err().to_string();
    assert_eq!(
        broken(|j| j["meshes"][0]["primitives"][0]["attributes"] = json!({ "POSITION": 0 })),
        "node 0: a texture needs TEXCOORD_0"
    );
    assert_eq!(
        broken(|j| j["materials"][0]["normalTexture"]["texCoord"] = json!(1)),
        "node 0: a texture needs TEXCOORD_1"
    );
    assert_eq!(
        broken(|j| j["materials"][0]["normalTexture"]["texCoord"] = json!(2)),
        "texture 1: only TEXCOORD_0 and TEXCOORD_1 are supported"
    );
    assert_eq!(
        broken(|j| {
            j["materials"][0]["pbrMetallicRoughness"]["metallicRoughnessTexture"]["index"] =
                json!(5);
        }),
        "texture 5: no such texture"
    );
    assert_eq!(
        broken(|j| j["textures"][1]["source"] = json!(7)),
        "texture 1: no picture 7"
    );
    assert_eq!(
        broken(|j| j["images"][0] = json!({ "uri": "color.png" })),
        "picture 0: color.png: another file needs Model::from_gltf"
    );
    assert_eq!(
        broken(|j| j["images"][0]["bufferView"] = json!(0)),
        "picture 0: only PNG and JPEG pictures are supported"
    );
    assert_eq!(
        broken(|j| j["accessors"][1]["count"] = json!(2)),
        "node 0: not one TEXCOORD_0 for each POSITION"
    );
    assert_eq!(
        broken(|j| j["meshes"][0]["primitives"][0]["material"] = json!(3)),
        "node 0: no material 3"
    );
}
