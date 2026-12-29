//! A `.gltf` file: the JSON alone, with its buffers and pictures in other files or in `data:` URIs.

use kepler_anim::Model;
use kepler_math::Vec3;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// A PNG of one green pixel.
fn png() -> Vec<u8> {
    let mut out = vec![];
    let mut encoder = png::Encoder::new(&mut out, 1, 1);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&[0, 255, 0, 255]).unwrap();
    writer.finish().unwrap();
    out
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
    while !text.len().is_multiple_of(4) {
        text.push('=');
    }
    text
}

fn floats(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

/// One textured triangle. Its positions are in the file `tri.bin`, its UVs in a `data:` URI, and
/// its picture in `pictures/green dot.png`. `edit` changes the JSON.
fn gltf(edit: impl FnOnce(&mut Value)) -> (Vec<u8>, BTreeMap<String, Vec<u8>>) {
    let positions = floats(&[0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 3.0, 0.0]);
    let uvs = floats(&[0.0, 1.0, 1.0, 1.0, 0.0, 0.0]);
    let mut json = json!({
        "asset": { "version": "2.0" },
        "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{
            "attributes": { "POSITION": 0, "TEXCOORD_0": 1 },
            "material": 0,
        }] }],
        "materials": [{ "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 } } }],
        "textures": [{ "source": 0 }],
        "images": [{ "uri": "pictures/green%20dot.png" }],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" },
            { "bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC2" },
        ],
        "bufferViews": [
            { "buffer": 0, "byteLength": positions.len() },
            { "buffer": 1, "byteLength": uvs.len() },
        ],
        "buffers": [
            { "uri": "tri.bin", "byteLength": positions.len() },
            {
                "uri": format!("data:application/octet-stream;base64,{}", base64(&uvs)),
                "byteLength": uvs.len(),
            },
        ],
    });
    edit(&mut json);
    let files = BTreeMap::from([
        ("tri.bin".to_owned(), positions),
        ("pictures/green dot.png".to_owned(), png()),
    ]);
    (serde_json::to_vec(&json).unwrap(), files)
}

/// Reads the model, and says which files it asked for.
fn read(json: &[u8], files: &BTreeMap<String, Vec<u8>>) -> (Result<Model, String>, Vec<String>) {
    let mut asked = vec![];
    let model = Model::from_gltf(json, |path| {
        asked.push(path.to_owned());
        files.get(path).cloned().ok_or_else(|| "not there".into())
    });
    (model.map_err(|e| e.to_string()), asked)
}

fn broken(edit: impl FnOnce(&mut Value)) -> String {
    let (json, files) = gltf(edit);
    read(&json, &files).0.unwrap_err()
}

#[test]
fn buffers_and_pictures_come_from_files_and_data_uris() {
    let (json, files) = gltf(|_| {});
    let (model, asked) = read(&json, &files);
    let model = model.unwrap();
    assert_eq!(asked, ["tri.bin", "pictures/green dot.png"]);
    let part = &model.parts[0];
    assert_eq!(part.positions[1..3], [Vec3::X * 2.0, Vec3::Y * 3.0]);
    assert_eq!(&*part.uvs, [[0.0, 1.0], [1.0, 1.0], [0.0, 0.0]]);
    let picture = &part.textures.base_color.as_ref().unwrap().image;
    assert_eq!((picture.width, picture.height), (1, 1));
    assert_eq!(&*picture.rgba, [0, 255, 0, 255]);
}

#[test]
fn a_picture_may_be_a_data_uri_and_the_json_may_start_with_a_bom() {
    let (json, files) = gltf(|j| {
        j["images"][0]["uri"] = json!(format!("data:image/png;base64,{}", base64(&png())));
    });
    let json = [b"\xEF\xBB\xBF".as_slice(), &json].concat();
    let (model, asked) = read(&json, &files);
    assert_eq!(asked, ["tri.bin"]);
    let model = model.unwrap();
    let picture = &model.parts[0].textures.base_color.as_ref().unwrap().image;
    assert_eq!(&*picture.rgba, [0, 255, 0, 255]);
}

#[test]
fn a_glb_may_name_other_files_too() {
    let (json, files) = gltf(|_| {});
    let mut text = json;
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    let word = |n: usize| u32::try_from(n).unwrap().to_le_bytes();
    let mut glb = b"glTF".to_vec();
    glb.extend(2u32.to_le_bytes());
    glb.extend(word(20 + text.len()));
    glb.extend(word(text.len()));
    glb.extend(b"JSON");
    glb.extend(text);
    let (model, asked) = read(&glb, &files);
    assert_eq!(model.unwrap().parts.len(), 1);
    assert_eq!(asked, ["tri.bin", "pictures/green dot.png"]);
    assert_eq!(
        Model::from_glb(&glb).unwrap_err().to_string(),
        "buffer 0: tri.bin: another file needs Model::from_gltf"
    );
}

#[test]
fn base64_of_every_length_is_read() {
    let uvs = floats(&[0.0, 1.0, 1.0, 1.0, 0.0, 0.0]);
    // Each remainder of three bytes, with and without padding.
    for extra in 0..3 {
        let bytes = [&uvs[..], &[7, 8][..extra]].concat();
        for text in [
            base64(&bytes),
            base64(&bytes).trim_end_matches('=').to_owned(),
        ] {
            let (json, files) = gltf(|j| {
                j["buffers"][1]["uri"] = json!(format!("data:;base64,{text}"));
                j["buffers"][1]["byteLength"] = json!(bytes.len());
            });
            let model = read(&json, &files).0.unwrap();
            assert_eq!(&*model.parts[0].uvs, [[0.0, 1.0], [1.0, 1.0], [0.0, 0.0]]);
        }
    }
    // The alphabet for URLs too: 0xFB 0xFF is `-_8` there and `+/8` in the standard one.
    for text in ["-_8", "+/8="] {
        let (json, files) = gltf(|j| {
            j["buffers"].as_array_mut().unwrap().push(json!({
                "uri": format!("data:;base64,{text}"),
                "byteLength": 2,
            }));
            j["bufferViews"]
                .as_array_mut()
                .unwrap()
                .push(json!({ "buffer": 2, "byteLength": 2 }));
            j["accessors"].as_array_mut().unwrap().push(json!({
                "bufferView": 2, "componentType": 5121, "count": 2, "type": "SCALAR",
            }));
            j["meshes"][0]["primitives"][0]["indices"] = json!(2);
        });
        // 0xFB and 0xFF aren't vertices: the bytes were read as they are.
        assert_eq!(
            read(&json, &files).0.unwrap_err(),
            "node 0: an index past the last vertex"
        );
    }
}

#[test]
fn files_that_cant_be_read_are_refused_with_a_reason() {
    assert_eq!(
        broken(|j| j["buffers"][0]["uri"] = json!("gone.bin")),
        "buffer 0: gone.bin: not there"
    );
    assert_eq!(
        broken(|j| j["buffers"][0]["byteLength"] = json!(1000)),
        "buffer 0: 36 bytes, not 1000"
    );
    assert_eq!(
        broken(|j| j["buffers"][0] = json!({ "byteLength": 36 })),
        "buffer 0: no URI, which only the first buffer of a GLB may lack"
    );
    assert_eq!(
        broken(|j| j["buffers"][0]["uri"] = json!("https://example.com/tri.bin")),
        "buffer 0: only data: URIs and relative ones are supported, not https://example.com/tri.bin"
    );
    assert_eq!(
        broken(|j| j["buffers"][0]["uri"] = json!("../tri.bin")),
        "buffer 0: ../tri.bin is outside the folder of the model"
    );
    assert_eq!(
        broken(|j| j["buffers"][0]["uri"] = json!("/etc/tri.bin")),
        "buffer 0: /etc/tri.bin is outside the folder of the model"
    );
    assert_eq!(
        broken(|j| j["buffers"][0]["uri"] = json!("%2e%2E/tri.bin")),
        "buffer 0: %2e%2E/tri.bin is outside the folder of the model"
    );
    for bad in ["tri%2", "tri%zz.bin", "tri%+1.bin", "tri%ff.bin"] {
        assert_eq!(
            broken(|j| j["buffers"][0]["uri"] = json!(bad)),
            format!("buffer 0: a URI with a bad escape: {bad}")
        );
    }
    assert_eq!(
        broken(|j| j["buffers"][1]["uri"] = json!("data:text/plain,hello")),
        "buffer 1: only data: URIs in base 64 are supported"
    );
    assert_eq!(
        broken(|j| j["buffers"][1]["uri"] = json!("data:;base64")),
        "buffer 1: a data: URI without a comma"
    );
    for bad in ["AAAA*AAA", "AAAAA"] {
        assert_eq!(
            broken(|j| j["buffers"][1]["uri"] = json!(format!("data:;base64,{bad}"))),
            "buffer 1: a data: URI that isn't base 64"
        );
    }
    assert_eq!(
        broken(|j| j["images"][0]["uri"] = json!("gone.png")),
        "picture 0: gone.png: not there"
    );
    assert_eq!(
        broken(|j| j["images"][0] = json!({})),
        "picture 0: needs either a URI or a buffer view"
    );
    assert_eq!(
        broken(|j| j["bufferViews"][0]["buffer"] = json!(5)),
        "buffer view 0: no buffer 5"
    );
}

#[test]
fn a_decoded_path_never_names_a_drive_a_share_or_the_root() {
    for bad in [
        "C%3A%5Coutside.bin",
        "c%3a/outside.bin",
        "%5C%5Cserver%5Cshare%5Cfile.bin",
        "%5Cetc%5Ctri.bin",
        "\\\\server\\share\\tri.bin",
        "tri.bin%3Astream",
        "%2E%2E%5Ctri.bin",
    ] {
        let (json, files) = gltf(|j| j["buffers"][0]["uri"] = json!(bad));
        let (model, asked) = read(&json, &files);
        assert_eq!(
            model.unwrap_err(),
            format!("buffer 0: {bad} is outside the folder of the model")
        );
        assert_eq!(asked, Vec::<String>::new(), "{bad}");
    }
}

#[test]
fn the_asset_must_say_gltf_2() {
    assert_eq!(
        broken(|j| {
            j.as_object_mut().unwrap().remove("asset");
        }),
        "no asset, so no glTF version"
    );
    assert_eq!(
        broken(|j| j["asset"]["version"] = json!("1.0")),
        "glTF 1.0, not 2.x"
    );
    assert_eq!(
        Model::from_gltf(b"{}", |_| Err("none".into()))
            .unwrap_err()
            .to_string(),
        "no asset, so no glTF version"
    );
    // A later minor version is read.
    let (json, files) = gltf(|j| j["asset"]["version"] = json!("2.1"));
    assert!(read(&json, &files).0.is_ok());
}

#[test]
fn a_view_stays_inside_the_declared_length_of_its_buffer() {
    // The file has 36 bytes, but the buffer says 24: the last 12 aren't the model's.
    assert_eq!(
        broken(|j| j["buffers"][0]["byteLength"] = json!(24)),
        "buffer view 0: it goes past its buffer"
    );
}

#[test]
fn a_required_extension_is_refused_by_name() {
    assert_eq!(
        broken(|j| j["extensionsRequired"] = json!(["KHR_draco_mesh_compression"])),
        "needs the extension KHR_draco_mesh_compression, which isn't supported"
    );
    // One that is only used may be ignored.
    let (json, files) = gltf(|j| j["extensionsUsed"] = json!(["KHR_materials_emissive_strength"]));
    assert!(read(&json, &files).0.is_ok());
}

#[test]
fn neither_glb_nor_json_is_refused() {
    let (model, _) = read(b"solid cube", &BTreeMap::new());
    assert!(
        model
            .unwrap_err()
            .starts_with("neither GLB nor the JSON of glTF:")
    );
    assert_eq!(
        Model::from_glb(b"{}").unwrap_err().to_string(),
        "not a GLB file: glTF in JSON needs Model::from_gltf"
    );
}
