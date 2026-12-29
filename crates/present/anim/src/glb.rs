//! Reads glTF 2.0: a GLB file, or the JSON of a `.gltf` file with its buffers and pictures in other
//! files or in `data:` URIs.

use crate::{
    Alpha, Camera, Channel, Clip, Filter, Image, Interpolation, Light, LightKind, Map, Matrix,
    Mode, Model, Morph, Node, Part, Path, Projection, Sampler, Skin, Target, Textures, Trs, Wrap,
};
use kepler_math::{Quat, Vec3};
use serde::Deserialize;
use std::{borrow::Cow, cell::RefCell, collections::BTreeMap, fmt};

const MAGIC: u32 = 0x4654_6C67;
const JSON: u32 = 0x4E4F_534A;
const BIN: u32 = 0x004E_4942;
const TRIANGLES: u32 = 4;
/// The extensions that a file may require.
const SUPPORTED: [&str; 2] = ["KHR_lights_punctual", "KHR_texture_transform"];

/// Gives the bytes of the file that a relative URI names, such as `textures/wood.png`: from the
/// folder of the model, with `/` between folders and the `%` escapes already decoded.
type Files<'a> = dyn FnMut(&str) -> Result<Vec<u8>, String> + 'a;

/// Why a glTF file can't be read. The text says where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

fn error<T>(why: impl Into<String>) -> Result<T, Error> {
    Err(Error(why.into()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Root {
    /// Optional to serde, so that its absence gets a clear message.
    asset: Option<JAsset>,
    /// Extensions that a reader must understand. This one understands those of [`SUPPORTED`].
    #[serde(default)]
    extensions_required: Vec<String>,
    #[serde(default)]
    extensions: JRootExtensions,
    #[serde(default)]
    cameras: Vec<JCamera>,
    #[serde(default)]
    samplers: Vec<JTextureSampler>,
    scene: Option<usize>,
    #[serde(default)]
    scenes: Vec<JScene>,
    #[serde(default)]
    nodes: Vec<JNode>,
    #[serde(default)]
    meshes: Vec<JMesh>,
    #[serde(default)]
    skins: Vec<JSkin>,
    #[serde(default)]
    accessors: Vec<JAccessor>,
    #[serde(default)]
    buffer_views: Vec<JView>,
    #[serde(default)]
    buffers: Vec<JBuffer>,
    #[serde(default)]
    materials: Vec<JMaterial>,
    #[serde(default)]
    animations: Vec<JAnimation>,
    #[serde(default)]
    textures: Vec<JTexture>,
    #[serde(default)]
    images: Vec<JImage>,
}

#[derive(Default, Deserialize)]
struct JRootExtensions {
    #[serde(rename = "KHR_lights_punctual")]
    lights: Option<JLights>,
}

#[derive(Deserialize)]
struct JLights {
    #[serde(default)]
    lights: Vec<JLight>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JLight {
    #[serde(rename = "type")]
    kind: String,
    color: Option<[f32; 3]>,
    intensity: Option<f32>,
    range: Option<f32>,
    spot: Option<JSpot>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JSpot {
    inner_cone_angle: Option<f32>,
    outer_cone_angle: Option<f32>,
}

#[derive(Deserialize)]
struct JCamera {
    #[serde(rename = "type")]
    kind: String,
    perspective: Option<JPerspective>,
    orthographic: Option<JOrthographic>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JPerspective {
    aspect_ratio: Option<f32>,
    yfov: f32,
    zfar: Option<f32>,
    znear: f32,
}

#[derive(Deserialize)]
struct JOrthographic {
    xmag: f32,
    ymag: f32,
    zfar: f32,
    znear: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JTextureSampler {
    mag_filter: Option<u32>,
    min_filter: Option<u32>,
    wrap_s: Option<u32>,
    wrap_t: Option<u32>,
}

#[derive(Deserialize)]
struct JScene {
    #[serde(default)]
    nodes: Vec<usize>,
}

#[derive(Deserialize)]
struct JNode {
    name: Option<String>,
    #[serde(default)]
    children: Vec<usize>,
    mesh: Option<usize>,
    skin: Option<usize>,
    translation: Option<[f32; 3]>,
    rotation: Option<[f32; 4]>,
    scale: Option<[f32; 3]>,
    matrix: Option<[f32; 16]>,
    camera: Option<usize>,
    weights: Option<Vec<f32>>,
    #[serde(default)]
    extensions: JNodeExtensions,
}

#[derive(Default, Deserialize)]
struct JNodeExtensions {
    #[serde(rename = "KHR_lights_punctual")]
    light: Option<JLightRef>,
}

#[derive(Deserialize)]
struct JLightRef {
    light: usize,
}

#[derive(Deserialize)]
struct JMesh {
    primitives: Vec<JPrimitive>,
    weights: Option<Vec<f32>>,
}

#[derive(Deserialize)]
struct JPrimitive {
    attributes: BTreeMap<String, usize>,
    indices: Option<usize>,
    material: Option<usize>,
    mode: Option<u32>,
    #[serde(default)]
    targets: Vec<BTreeMap<String, usize>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JSkin {
    joints: Vec<usize>,
    inverse_bind_matrices: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JAccessor {
    buffer_view: Option<usize>,
    #[serde(default)]
    byte_offset: usize,
    component_type: u32,
    #[serde(default)]
    normalized: bool,
    count: usize,
    #[serde(rename = "type")]
    kind: String,
    sparse: Option<JSparse>,
}

#[derive(Deserialize)]
struct JSparse {
    count: usize,
    indices: JSparseIndices,
    values: JSparseValues,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JSparseIndices {
    buffer_view: usize,
    #[serde(default)]
    byte_offset: usize,
    component_type: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JSparseValues {
    buffer_view: usize,
    #[serde(default)]
    byte_offset: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JView {
    buffer: usize,
    #[serde(default)]
    byte_offset: usize,
    byte_length: usize,
    byte_stride: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JBuffer {
    uri: Option<String>,
    byte_length: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JMaterial {
    pbr_metallic_roughness: Option<JPbr>,
    normal_texture: Option<JTextureRef>,
    occlusion_texture: Option<JTextureRef>,
    emissive_texture: Option<JTextureRef>,
    emissive_factor: Option<[f32; 3]>,
    alpha_mode: Option<String>,
    alpha_cutoff: Option<f32>,
    #[serde(default)]
    double_sided: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JPbr {
    base_color_factor: Option<[f32; 4]>,
    base_color_texture: Option<JTextureRef>,
    roughness_factor: Option<f32>,
    metallic_factor: Option<f32>,
    metallic_roughness_texture: Option<JTextureRef>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JTextureRef {
    index: usize,
    #[serde(default)]
    tex_coord: usize,
    /// Of a normal texture.
    scale: Option<f32>,
    /// Of an occlusion texture.
    strength: Option<f32>,
    #[serde(default)]
    extensions: JTextureRefExtensions,
}

#[derive(Default, Deserialize)]
struct JTextureRefExtensions {
    #[serde(rename = "KHR_texture_transform")]
    transform: Option<JTransform>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JTransform {
    offset: Option<[f32; 2]>,
    rotation: Option<f32>,
    scale: Option<[f32; 2]>,
    tex_coord: Option<usize>,
}

#[derive(Deserialize)]
struct JTexture {
    source: Option<usize>,
    sampler: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JImage {
    uri: Option<String>,
    buffer_view: Option<usize>,
}

#[derive(Deserialize)]
struct JAnimation {
    name: Option<String>,
    channels: Vec<JChannel>,
    samplers: Vec<JSampler>,
}

#[derive(Deserialize)]
struct JChannel {
    sampler: usize,
    target: JTarget,
}

#[derive(Deserialize)]
struct JTarget {
    node: Option<usize>,
    path: String,
}

#[derive(Deserialize)]
struct JAsset {
    version: String,
}

#[derive(Deserialize)]
struct JSampler {
    input: usize,
    output: usize,
    interpolation: Option<String>,
}

/// A GLB file, or else the JSON of a `.gltf` file. `files` gives the files that its URIs name.
pub fn read(bytes: &[u8], files: &mut Files) -> Result<Model, Error> {
    let (json, bin) = if is_glb(bytes) {
        let (json, bin) = chunks(bytes)?;
        (json, Some(bin))
    } else {
        (bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes), None)
    };
    let root: Root = serde_json::from_slice(json).map_err(|e| {
        Error(match bin {
            Some(_) => format!("the JSON of the GLB: {e}"),
            None => format!("neither GLB nor the JSON of glTF: {e}"),
        })
    })?;
    match &root.asset {
        None => return error("no asset, so no glTF version".to_owned()),
        // A later minor version must stay readable by a 2.0 reader.
        Some(asset) if !asset.version.starts_with("2.") => {
            return error(format!("glTF {}, not 2.x", asset.version));
        }
        Some(_) => {}
    }
    if let Some(extension) = root
        .extensions_required
        .iter()
        .find(|e| !SUPPORTED.contains(&e.as_str()))
    {
        return error(format!(
            "needs the extension {extension}, which isn't supported"
        ));
    }
    let buffers = buffers(&root, bin, files)?;
    let file = File {
        root: &root,
        buffers,
        files: RefCell::new(files),
        images: RefCell::new(BTreeMap::new()),
    };
    let nodes = file.nodes()?;
    let order = order(&root.nodes)?;
    let skins = root
        .skins
        .iter()
        .enumerate()
        .map(|(i, skin)| file.skin(i, skin))
        .collect::<Result<_, _>>()?;
    let shown = shown(&root)?;
    let mut parts = vec![];
    let (mut cameras, mut lights) = (vec![], vec![]);
    for (node, n) in root.nodes.iter().enumerate() {
        if !shown[node] {
            continue;
        }
        if let Some(mesh) = n.mesh {
            let mesh = &root.meshes[mesh];
            for primitive in &mesh.primitives {
                parts.push(file.part(node, n.skin, primitive)?);
            }
        }
        if let Some(camera) = n.camera {
            cameras.push(camera_of(&root, node, camera)?);
        }
        if let Some(light) = &n.extensions.light {
            lights.push(light_of(&root, node, light.light)?);
        }
    }
    let clips = root
        .animations
        .iter()
        .enumerate()
        .map(|(i, a)| file.clip(i, a, &nodes))
        .collect::<Result<_, _>>()?;
    Ok(Model {
        nodes,
        order,
        skins,
        parts,
        clips,
        cameras,
        lights,
    })
}

fn camera_of(root: &Root, node: usize, i: usize) -> Result<Camera, Error> {
    let at = |what: &str| Error(format!("node {node}: camera {i}: {what}"));
    let camera = root.cameras.get(i).ok_or_else(|| at("there is none"))?;
    let projection = match (
        camera.kind.as_str(),
        &camera.perspective,
        &camera.orthographic,
    ) {
        ("perspective", Some(p), _) => {
            let far_enough = p.zfar.is_none_or(|far| far > p.znear);
            let aspect = p.aspect_ratio.is_none_or(|a| a > 0.0);
            if !(p.yfov > 0.0 && p.yfov < std::f32::consts::PI && p.znear > 0.0)
                || !far_enough
                || !aspect
            {
                return Err(at(
                    "a field of view, an aspect or a near and far that can't be",
                ));
            }
            Projection::Perspective {
                y_fov: p.yfov,
                aspect: p.aspect_ratio,
                near: p.znear,
                far: p.zfar,
            }
        }
        ("orthographic", _, Some(o)) => {
            if o.xmag == 0.0 || o.ymag == 0.0 || o.znear < 0.0 || o.zfar <= o.znear {
                return Err(at("a size or a near and far that can't be"));
            }
            Projection::Orthographic {
                x_mag: o.xmag,
                y_mag: o.ymag,
                near: o.znear,
                far: o.zfar,
            }
        }
        (kind, _, _) => return Err(at(&format!("no {kind} projection"))),
    };
    Ok(Camera { node, projection })
}

fn light_of(root: &Root, node: usize, i: usize) -> Result<Light, Error> {
    let at = |what: &str| Error(format!("node {node}: light {i}: {what}"));
    let light = root
        .extensions
        .lights
        .as_ref()
        .and_then(|l| l.lights.get(i))
        .ok_or_else(|| at("there is none"))?;
    let kind = match light.kind.as_str() {
        "directional" => LightKind::Directional,
        "point" => LightKind::Point,
        "spot" => {
            let spot = light.spot.as_ref();
            let inner = spot.and_then(|s| s.inner_cone_angle).unwrap_or(0.0);
            let outer = spot
                .and_then(|s| s.outer_cone_angle)
                .unwrap_or(std::f32::consts::FRAC_PI_4);
            if !(inner >= 0.0 && inner < outer && outer <= std::f32::consts::FRAC_PI_2) {
                return Err(at("cone angles that can't be"));
            }
            LightKind::Spot { inner, outer }
        }
        other => return Err(at(&format!("no {other} light"))),
    };
    let intensity = light.intensity.unwrap_or(1.0);
    let range = light.range.filter(|_| kind != LightKind::Directional);
    if intensity < 0.0 || range.is_some_and(|r| r <= 0.0) {
        return Err(at("an intensity or a range that can't be"));
    }
    Ok(Light {
        node,
        kind,
        color: light.color.unwrap_or([1.0; 3]),
        intensity,
        range,
    })
}

pub fn is_glb(bytes: &[u8]) -> bool {
    u32_at(bytes, 0) == Some(MAGIC)
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let word = bytes.get(at..at + 4)?;
    Some(u32::from_le_bytes(word.try_into().ok()?))
}

/// The JSON and, if there is one, the binary chunk.
fn chunks(bytes: &[u8]) -> Result<(&[u8], &[u8]), Error> {
    if u32_at(bytes, 4) != Some(2) {
        return error("only glTF 2 is supported");
    }
    let (mut json, mut bin) = (None, &[][..]);
    let mut at = 12;
    while at < bytes.len() {
        let (Some(length), Some(kind)) = (u32_at(bytes, at), u32_at(bytes, at + 4)) else {
            return error("a chunk of the GLB is cut off");
        };
        let start = at + 8;
        let data = start
            .checked_add(length as usize)
            .and_then(|end| bytes.get(start..end))
            .ok_or_else(|| Error("a chunk of the GLB is cut off".into()))?;
        match kind {
            JSON if json.is_none() => json = Some(data),
            BIN if bin.is_empty() => bin = data,
            _ => {}
        }
        at = start + data.len();
    }
    Ok((
        json.ok_or_else(|| Error("the GLB has no JSON".into()))?,
        bin,
    ))
}

/// The bytes of each buffer: the binary chunk of a GLB, a `data:` URI, or a file.
fn buffers<'a>(
    root: &Root,
    bin: Option<&'a [u8]>,
    files: &mut Files,
) -> Result<Vec<Cow<'a, [u8]>>, Error> {
    let mut buffers = Vec::with_capacity(root.buffers.len());
    for (i, buffer) in root.buffers.iter().enumerate() {
        let at = |what: &str| Error(format!("buffer {i}: {what}"));
        let data = match (&buffer.uri, bin) {
            (Some(uri), _) => Cow::Owned(fetch(uri, files).map_err(|e| at(&e))?),
            (None, Some(bin)) if i == 0 => Cow::Borrowed(bin),
            (None, _) => return Err(at("no URI, which only the first buffer of a GLB may lack")),
        };
        if data.len() < buffer.byte_length {
            return Err(at(&format!(
                "{} bytes, not {}",
                data.len(),
                buffer.byte_length
            )));
        }
        // Views must stay inside the declared length, not the whole file.
        let data = match data {
            Cow::Borrowed(b) => Cow::Borrowed(&b[..buffer.byte_length]),
            Cow::Owned(mut b) => {
                b.truncate(buffer.byte_length);
                Cow::Owned(b)
            }
        };
        buffers.push(data);
    }
    Ok(buffers)
}

/// The bytes that a URI names: a `data:` URI in base 64, or a file beside the model.
fn fetch(uri: &str, files: &mut Files) -> Result<Vec<u8>, String> {
    if let Some(data) = uri.strip_prefix("data:") {
        let Some((kind, text)) = data.split_once(',') else {
            return Err("a data: URI without a comma".into());
        };
        if !kind.ends_with(";base64") {
            return Err("only data: URIs in base 64 are supported".into());
        }
        return base64(text);
    }
    // A relative path may have a `:`, but only after a `/`, `?` or `#`. Before, it ends a scheme.
    let scheme = uri
        .split_once(':')
        .is_some_and(|(s, _)| !s.is_empty() && !s.contains(['/', '?', '#']));
    if scheme {
        return Err(format!(
            "only data: URIs and relative ones are supported, not {uri}"
        ));
    }
    let path = percent_decoded(uri)?;
    // After decoding, so that `%5C%5Cserver` or `C%3A%5C` can't name another place. A `:` could
    // also name a drive or, on Windows, a stream of a file.
    if path.starts_with(['/', '\\'])
        || path.contains(':')
        || path.split(['/', '\\']).any(|part| part == "..")
    {
        return Err(format!("{uri} is outside the folder of the model"));
    }
    files(&path).map_err(|e| format!("{path}: {e}"))
}

/// Base 64, standard or for URLs, with or without padding.
fn base64(text: &str) -> Result<Vec<u8>, String> {
    let text = text.trim_end_matches('=');
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3 + 2);
    let (mut bits, mut count) = (0u32, 0);
    for c in text.bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return Err("a data: URI that isn't base 64".into()),
        };
        bits = (bits << 6) | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            #[allow(clippy::cast_possible_truncation)] // The eight bits above `count`.
            bytes.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    // One letter alone carries six bits, less than a byte.
    if count >= 6 {
        return Err("a data: URI that isn't base 64".into());
    }
    Ok(bytes)
}

/// A relative URI with its `%` escapes decoded.
fn percent_decoded(uri: &str) -> Result<String, String> {
    let bad = || format!("a URI with a bad escape: {uri}");
    let mut bytes = Vec::with_capacity(uri.len());
    let mut rest = uri.as_bytes();
    while let Some((&c, tail)) = rest.split_first() {
        rest = tail;
        if c != b'%' {
            bytes.push(c);
            continue;
        }
        let digit = |at: usize| rest.get(at).and_then(|&b| char::from(b).to_digit(16));
        let (Some(high), Some(low)) = (digit(0), digit(1)) else {
            return Err(bad());
        };
        bytes.push(u8::try_from(high * 16 + low).expect("two hex digits"));
        rest = &rest[2..];
    }
    String::from_utf8(bytes).map_err(|_| bad())
}

/// Each parent before its children. Refuses a node with two parents, and a loop.
fn order(nodes: &[JNode]) -> Result<Vec<usize>, Error> {
    let mut parent = vec![None; nodes.len()];
    for (i, node) in nodes.iter().enumerate() {
        for &child in &node.children {
            match parent.get_mut(child) {
                None => return error(format!("node {i}: no child {child}")),
                Some(Some(_)) => return error(format!("node {child} has two parents")),
                Some(p) => *p = Some(i),
            }
        }
    }
    let mut order: Vec<usize> = (0..nodes.len()).filter(|&i| parent[i].is_none()).collect();
    let mut next = 0;
    while next < order.len() {
        order.extend(&nodes[order[next]].children);
        next += 1;
    }
    if order.len() != nodes.len() {
        return error("the nodes make a loop");
    }
    Ok(order)
}

/// The nodes of the scene that the file shows: `scene`, or else the first one. A file without
/// scenes shows every node. Needs [`order`] first, which checks the children.
fn shown(root: &Root) -> Result<Vec<bool>, Error> {
    let Some(scene) = root.scenes.get(root.scene.unwrap_or(0)) else {
        return match root.scene {
            Some(scene) => error(format!("no scene {scene}")),
            None => Ok(vec![true; root.nodes.len()]),
        };
    };
    let mut shown = vec![false; root.nodes.len()];
    let mut next = scene.nodes.clone();
    while let Some(node) = next.pop() {
        let Some(seen) = shown.get_mut(node) else {
            return error(format!("the scene has no node {node}"));
        };
        if !*seen {
            *seen = true;
            next.extend(&root.nodes[node].children);
        }
    }
    Ok(shown)
}

struct File<'a, 'f> {
    root: &'a Root,
    buffers: Vec<Cow<'a, [u8]>>,
    /// For pictures in files of their own.
    files: RefCell<&'a mut Files<'f>>,
    /// Each picture decoded once, for all the parts that use it.
    images: RefCell<BTreeMap<usize, Image>>,
}

impl File<'_, '_> {
    fn nodes(&self) -> Result<Vec<Node>, Error> {
        let mut parent = vec![None; self.root.nodes.len()];
        for (i, node) in self.root.nodes.iter().enumerate() {
            for &child in &node.children {
                if let Some(p) = parent.get_mut(child) {
                    *p = Some(i);
                }
            }
        }
        self.root
            .nodes
            .iter()
            .zip(parent)
            .enumerate()
            .map(|(i, (n, parent))| {
                let [x, y, z] = n.translation.unwrap_or([0.0; 3]);
                let [qx, qy, qz, qw] = n.rotation.unwrap_or([0.0, 0.0, 0.0, 1.0]);
                let [sx, sy, sz] = n.scale.unwrap_or([1.0; 3]);
                let numbers = [x, y, z, qx, qy, qz, qw, sx, sy, sz];
                let matrix = n.matrix.map(Matrix);
                let weights = self.weights(i, n)?;
                if !numbers
                    .iter()
                    .chain(matrix.iter().flat_map(|m| &m.0))
                    .chain(&weights)
                    .all(|v| v.is_finite())
                {
                    return error(format!("node {i}: a number that isn't finite"));
                }
                Ok(Node {
                    name: n.name.clone(),
                    parent,
                    rest: Trs {
                        translation: Vec3::new(x, y, z),
                        rotation: Quat {
                            x: qx,
                            y: qy,
                            z: qz,
                            w: qw,
                        }
                        .normalized(),
                        scale: Vec3::new(sx, sy, sz),
                    },
                    matrix,
                    weights,
                })
            })
            .collect()
    }

    /// The weights of the morph targets of node `i`'s mesh without a clip: the node's own, or else
    /// the mesh's, or else none of each target. Checks that the node has its mesh, and that each
    /// primitive of it has as many targets.
    fn weights(&self, i: usize, n: &JNode) -> Result<Vec<f32>, Error> {
        let Some(mesh) = n.mesh else {
            return Ok(vec![]);
        };
        let at = |what: &str| Error(format!("node {i}: {what}"));
        let mesh = self
            .root
            .meshes
            .get(mesh)
            .ok_or_else(|| at(&format!("no mesh {mesh}")))?;
        let targets = mesh.primitives.first().map_or(0, |p| p.targets.len());
        if mesh.primitives.iter().any(|p| p.targets.len() != targets) {
            return Err(at("primitives with different numbers of morph targets"));
        }
        let weights = match (&n.weights, &mesh.weights) {
            (Some(w), _) | (None, Some(w)) => w.clone(),
            (None, None) => vec![0.0; targets],
        };
        if weights.len() != targets {
            return Err(at("not one weight for each morph target"));
        }
        Ok(weights)
    }

    fn skin(&self, i: usize, skin: &JSkin) -> Result<Skin, Error> {
        if let Some(&bad) = skin.joints.iter().find(|&&j| j >= self.root.nodes.len()) {
            return error(format!("skin {i}: no node {bad}"));
        }
        let inverse_bind = match skin.inverse_bind_matrices {
            None => vec![Matrix::IDENTITY; skin.joints.len()],
            Some(accessor) => {
                let (values, width) = self.floats(accessor)?;
                if width != 16 || values.len() != 16 * skin.joints.len() {
                    return error(format!("skin {i}: not one MAT4 per joint"));
                }
                values
                    .as_chunks::<16>()
                    .0
                    .iter()
                    .map(|m| Matrix(*m))
                    .collect()
            }
        };
        Ok(Skin {
            joints: skin.joints.clone(),
            inverse_bind,
        })
    }

    fn part(&self, node: usize, skin: Option<usize>, p: &JPrimitive) -> Result<Part, Error> {
        let at = |what: &str| format!("node {node}: {what}");
        let attribute = |name: &str| p.attributes.get(name).copied();
        let Some(positions) = attribute("POSITION") else {
            return error(at("no POSITION"));
        };
        let positions = self.vectors(positions)?;
        let count = positions.len();
        let indices: Vec<u32> = match p.indices {
            Some(accessor) => self.integers(accessor)?,
            None => {
                (0..u32::try_from(count).map_err(|_| Error(at("too many vertices")))?).collect()
            }
        };
        if indices.iter().any(|&i| i as usize >= count) {
            return error(at("an index past the last vertex"));
        }
        let (mode, indices) =
            lists(p.mode.unwrap_or(TRIANGLES), indices).map_err(|e| Error(at(&e)))?;
        let normals = match attribute("NORMAL") {
            Some(accessor) => Some(self.vectors(accessor)?),
            None => None,
        };
        let (mut joints, mut weights) = (vec![], vec![]);
        if let Some(skin) = skin {
            let Some(s) = self.root.skins.get(skin) else {
                return error(at(&format!("no skin {skin}")));
            };
            let (Some(j), Some(w)) = (attribute("JOINTS_0"), attribute("WEIGHTS_0")) else {
                return error(at("a skin needs JOINTS_0 and WEIGHTS_0"));
            };
            let j = self.integers(j)?;
            let (w, width) = self.floats(w)?;
            if j.len() != 4 * count || width != 4 || w.len() != 4 * count {
                return error(at("not four joints and weights for each vertex"));
            }
            for (j, w) in j.as_chunks::<4>().0.iter().zip(w.as_chunks::<4>().0) {
                // A joint without weight may be anything, and then counts as the first.
                let joint = |k: usize| {
                    if w[k] == 0.0 {
                        return Some(0);
                    }
                    u16::try_from(j[k])
                        .ok()
                        .filter(|&j| usize::from(j) < s.joints.len())
                };
                let (Some(a), Some(b), Some(c), Some(d)) = (joint(0), joint(1), joint(2), joint(3))
                else {
                    return error(at("a joint that the skin doesn't have"));
                };
                joints.push([a, b, c, d]);
                // Exporters round, and the weights must add up to one.
                let sum: f32 = w.iter().sum();
                if !(sum > 0.0 && sum.is_finite()) {
                    return error(at("a vertex without weight"));
                }
                weights.push([w[0] / sum, w[1] / sum, w[2] / sum, w[3] / sum]);
            }
        }
        if normals.as_ref().is_some_and(|n| n.len() != count) {
            return error(at("not one NORMAL for each POSITION"));
        }
        let material = match p.material {
            None => None,
            Some(m) => Some(
                self.root
                    .materials
                    .get(m)
                    .ok_or_else(|| Error(at(&format!("no material {m}"))))?,
            ),
        };
        let pbr = material.and_then(|m| m.pbr_metallic_roughness.as_ref());
        let factor = pbr
            .and_then(|pbr| pbr.base_color_factor)
            .unwrap_or([1.0; 4]);
        let textures = Textures {
            base_color: self.texture(pbr.and_then(|pbr| pbr.base_color_texture.as_ref()))?,
            normal: self.texture(material.and_then(|m| m.normal_texture.as_ref()))?,
            metallic_roughness: self
                .texture(pbr.and_then(|pbr| pbr.metallic_roughness_texture.as_ref()))?,
            occlusion: self.texture(material.and_then(|m| m.occlusion_texture.as_ref()))?,
            emissive: self.texture(material.and_then(|m| m.emissive_texture.as_ref()))?,
        };
        let maps = [
            &textures.base_color,
            &textures.normal,
            &textures.metallic_roughness,
            &textures.occlusion,
            &textures.emissive,
        ];
        let uvs = |set: u8| -> Result<Vec<[f32; 2]>, Error> {
            let name = format!("TEXCOORD_{set}");
            match attribute(&name) {
                Some(accessor) => {
                    let (values, width) = self.floats(accessor)?;
                    if width != 2 || values.len() != 2 * count {
                        return error(at(&format!("not one {name} for each POSITION")));
                    }
                    Ok(values.as_chunks::<2>().0.to_vec())
                }
                None if maps
                    .iter()
                    .any(|m| m.as_ref().is_some_and(|m| m.set == set)) =>
                {
                    error(at(&format!("a texture needs {name}")))
                }
                None => Ok(vec![]),
            }
        };
        let (uvs, uvs1) = (uvs(0)?, uvs(1)?);
        let colors: Vec<[f32; 4]> = match attribute("COLOR_0") {
            Some(accessor) => {
                let (values, width) = self.floats(accessor)?;
                if !matches!(width, 3 | 4) || values.len() != width * count {
                    return error(at("not one COLOR_0 for each POSITION"));
                }
                values
                    .chunks_exact(width)
                    .map(|c| [c[0], c[1], c[2], c.get(3).copied().unwrap_or(1.0)])
                    .collect()
            }
            None => vec![],
        };
        let mut targets = vec![];
        for (t, target) in p.targets.iter().enumerate() {
            let read = |name: &str| -> Result<Vec<Vec3>, Error> {
                let Some(accessor) = target.get(name) else {
                    return Ok(vec![]);
                };
                let values = self.vectors(*accessor)?;
                if values.len() != count {
                    return error(at(&format!(
                        "morph target {t}: not one {name} for each vertex"
                    )));
                }
                Ok(values)
            };
            let positions = read("POSITION")?;
            targets.push(Target {
                positions: if positions.is_empty() {
                    vec![Vec3::ZERO; count]
                } else {
                    positions
                },
                normals: read("NORMAL")?,
            });
        }
        let (positions, normals, joints, weights, uvs, uvs1, colors, targets, indices) =
            match normals {
                Some(normals) => (
                    positions, normals, joints, weights, uvs, uvs1, colors, targets, indices,
                ),
                // glTF asks for flat normals, so each triangle gets its own three vertices.
                None if mode == Mode::Triangles => {
                    let flat = flat_normals(&positions, &indices);
                    let targets = targets
                        .iter()
                        .map(|t| {
                            // A target moves the corners, which turns the faces.
                            let moved: Vec<Vec3> = positions
                                .iter()
                                .zip(&t.positions)
                                .map(|(&p, &d)| p + d)
                                .collect();
                            let turned = flat_normals(&moved, &indices);
                            Target {
                                positions: unweld(&t.positions, &indices),
                                normals: turned.iter().zip(&flat).map(|(&a, &b)| a - b).collect(),
                            }
                        })
                        .collect();
                    (
                        unweld(&positions, &indices),
                        flat,
                        unweld(&joints, &indices),
                        unweld(&weights, &indices),
                        unweld(&uvs, &indices),
                        unweld(&uvs1, &indices),
                        unweld(&colors, &indices),
                        targets,
                        (0..u32::try_from(indices.len())
                            .map_err(|_| Error(at("too many vertices")))?)
                            .collect(),
                    )
                }
                // Lines and points without normals aren't lit.
                None => (
                    positions,
                    vec![Vec3::ZERO; count],
                    joints,
                    weights,
                    uvs,
                    uvs1,
                    colors,
                    targets,
                    indices,
                ),
            };
        let alpha = match material.and_then(|m| m.alpha_mode.as_deref()) {
            None | Some("OPAQUE") => Alpha::Opaque,
            Some("MASK") => {
                let cutoff = material.and_then(|m| m.alpha_cutoff).unwrap_or(0.5);
                // JSON has no NaN.
                if cutoff < 0.0 {
                    return error(at("an alpha cutoff below zero"));
                }
                Alpha::Mask { cutoff }
            }
            Some("BLEND") => Alpha::Blend,
            Some(other) => return error(at(&format!("no alpha mode {other}"))),
        };
        Ok(Part {
            node,
            skin,
            positions,
            normals,
            joints,
            weights,
            indices: indices.into(),
            mode,
            color: [factor[0], factor[1], factor[2]].map(srgb),
            opacity: factor[3],
            alpha,
            double_sided: material.is_some_and(|m| m.double_sided),
            emissive: material.and_then(|m| m.emissive_factor).unwrap_or([0.0; 3]),
            roughness: pbr.and_then(|pbr| pbr.roughness_factor).unwrap_or(1.0),
            metalness: pbr.and_then(|pbr| pbr.metallic_factor).unwrap_or(1.0),
            uvs: uvs.into(),
            uvs1: uvs1.into(),
            colors: colors.into(),
            textures,
            targets,
        })
    }

    /// A texture of a material: its picture, decoded, and how to read it.
    fn texture(&self, texture: Option<&JTextureRef>) -> Result<Option<Map>, Error> {
        let Some(texture) = texture else {
            return Ok(None);
        };
        let at = |what: &str| Error(format!("texture {}: {what}", texture.index));
        let transform = texture.extensions.transform.as_ref();
        let set = transform
            .and_then(|t| t.tex_coord)
            .unwrap_or(texture.tex_coord);
        let set = match set {
            0 => 0,
            1 => 1,
            _ => return Err(at("only TEXCOORD_0 and TEXCOORD_1 are supported")),
        };
        let found = self
            .root
            .textures
            .get(texture.index)
            .ok_or_else(|| at("no such texture"))?;
        let image = found.source.ok_or_else(|| at("no picture"))?;
        let sampler = match found.sampler {
            None => Sampler::default(),
            Some(i) => sampler(
                self.root
                    .samplers
                    .get(i)
                    .ok_or_else(|| at(&format!("no sampler {i}")))?,
            )
            .map_err(|e| at(&format!("sampler {i}: {e}")))?,
        };
        let transform = match transform {
            None => Map::IDENTITY,
            Some(t) => {
                let [x, y] = t.offset.unwrap_or([0.0; 2]);
                let [sx, sy] = t.scale.unwrap_or([1.0; 2]);
                let (sin, cos) = kepler_math::f32::sin_cos(t.rotation.unwrap_or(0.0));
                // Offset, then rotation, then scale, as `KHR_texture_transform` multiplies them.
                [cos * sx, sin * sy, x, -sin * sx, cos * sy, y]
            }
        };
        let strength = texture.scale.or(texture.strength).unwrap_or(1.0);
        if !transform.iter().chain([&strength]).all(|v| v.is_finite()) {
            return Err(at("a number that isn't finite"));
        }
        let image = self.image(image, &at)?;
        Ok(Some(Map {
            image,
            set,
            sampler,
            transform,
            strength,
        }))
    }

    /// Picture `image`, decoded once for all the textures that use it.
    fn image(&self, image: usize, at: &dyn Fn(&str) -> Error) -> Result<Image, Error> {
        if let Some(decoded) = self.images.borrow().get(&image) {
            return Ok(decoded.clone());
        }
        let picture = self
            .root
            .images
            .get(image)
            .ok_or_else(|| at(&format!("no picture {image}")))?;
        let in_picture = |e: String| Error(format!("picture {image}: {e}"));
        let bytes = match (&picture.uri, picture.buffer_view) {
            (Some(uri), None) => {
                Cow::Owned(fetch(uri, &mut **self.files.borrow_mut()).map_err(in_picture)?)
            }
            (None, Some(view)) => Cow::Borrowed(self.view(view)?),
            _ => return Err(in_picture("needs either a URI or a buffer view".into())),
        };
        let decoded = crate::image::decode(&bytes).map_err(|e| in_picture(e.0))?;
        self.images.borrow_mut().insert(image, decoded.clone());
        Ok(decoded)
    }

    /// The bytes of a buffer view.
    fn view(&self, i: usize) -> Result<&[u8], Error> {
        let at = |what: &str| Error(format!("buffer view {i}: {what}"));
        let view = self
            .root
            .buffer_views
            .get(i)
            .ok_or_else(|| at("there is none"))?;
        let buffer = self
            .buffers
            .get(view.buffer)
            .ok_or_else(|| at(&format!("no buffer {}", view.buffer)))?;
        view.byte_offset
            .checked_add(view.byte_length)
            .and_then(|end| buffer.get(view.byte_offset..end))
            .ok_or_else(|| at("it goes past its buffer"))
    }

    fn clip(&self, i: usize, a: &JAnimation, nodes: &[Node]) -> Result<Clip, Error> {
        let name = a.name.clone().unwrap_or_else(|| format!("clip {i}"));
        let at = |what: &str| format!("clip {name}: {what}");
        let mut channels = vec![];
        let mut morphs = vec![];
        let mut seconds: f32 = 0.0;
        for c in &a.channels {
            let path = match c.target.path.as_str() {
                "translation" => Some(Path::Translation),
                "rotation" => Some(Path::Rotation),
                "scale" => Some(Path::Scale),
                "weights" => None,
                // Such as the `pointer` of an extension that isn't required.
                _ => continue,
            };
            let Some(node) = c.target.node.filter(|&n| n < self.root.nodes.len()) else {
                return error(at("a channel without a node"));
            };
            if path.is_some() && self.root.nodes[node].matrix.is_some() {
                return error(at("a channel moves a node that has a matrix"));
            }
            let Some(sampler) = a.samplers.get(c.sampler) else {
                return error(at("no such sampler"));
            };
            let interpolation = match sampler.interpolation.as_deref() {
                None | Some("LINEAR") => Interpolation::Linear,
                Some("STEP") => Interpolation::Step,
                Some("CUBICSPLINE") => Interpolation::CubicSpline,
                Some(other) => return error(at(&format!("no interpolation {other}"))),
            };
            let (times, width) = self.floats(sampler.input)?;
            if width != 1 || times.is_empty() || times.windows(2).any(|t| t[0] >= t[1]) {
                return error(at("times that don't rise"));
            }
            let (values, width) = self.floats(sampler.output)?;
            let per_time = if interpolation == Interpolation::CubicSpline {
                3
            } else {
                1
            };
            seconds = seconds.max(*times.last().expect("not empty"));
            let Some(path) = path else {
                let targets = nodes[node].weights.len();
                if targets == 0 {
                    return error(at("a channel of weights for a node without morph targets"));
                }
                if width != 1 || values.len() != times.len() * per_time * targets {
                    return error(at("not one weight for each morph target and time"));
                }
                morphs.push(Morph {
                    node,
                    interpolation,
                    times,
                    values,
                });
                continue;
            };
            let want = if path == Path::Rotation { 4 } else { 3 };
            if width != want || values.len() != times.len() * per_time * want {
                return error(at("not one value for each time"));
            }
            let values = values
                .chunks_exact(want)
                .map(|v| [v[0], v[1], v[2], v.get(3).copied().unwrap_or(0.0)])
                .collect();
            channels.push(Channel {
                node,
                path,
                interpolation,
                times,
                values,
            });
        }
        Ok(Clip {
            name,
            seconds,
            channels,
            markers: vec![],
            morphs,
        })
    }

    fn vectors(&self, accessor: usize) -> Result<Vec<Vec3>, Error> {
        let (values, width) = self.floats(accessor)?;
        if width != 3 {
            return error(format!("accessor {accessor}: not a VEC3"));
        }
        Ok(values
            .as_chunks::<3>()
            .0
            .iter()
            .map(|v| Vec3::new(v[0], v[1], v[2]))
            .collect())
    }

    /// Whole numbers, for indices and joints.
    fn integers(&self, accessor: usize) -> Result<Vec<u32>, Error> {
        let a = self.accessor(accessor)?;
        if a.normalized || matches!(a.component_type, 5126 | 5120 | 5122) {
            return error(format!("accessor {accessor}: not unsigned whole numbers"));
        }
        let (raw, _) = self.raw(accessor)?;
        // Each fits: u8, u16 or u32.
        Ok(raw.into_iter().map(|v| v as u32).collect())
    }

    /// The numbers, and how many make one element.
    fn floats(&self, accessor: usize) -> Result<(Vec<f32>, usize), Error> {
        let a = self.accessor(accessor)?;
        let (raw, width) = self.raw(accessor)?;
        let scale = match (a.normalized, a.component_type) {
            (false, _) => None,
            (true, 5120) => Some(127.0),
            (true, 5121) => Some(255.0),
            (true, 5122) => Some(32767.0),
            (true, 5123) => Some(65535.0),
            (true, _) => return error(format!("accessor {accessor}: can't be normalized")),
        };
        #[allow(clippy::cast_possible_truncation)] // Integers below 2^32, floats from f32.
        let values: Vec<f32> = raw
            .into_iter()
            .map(|v| match scale {
                Some(s) => (v / s).max(-1.0) as f32,
                None => v as f32,
            })
            .collect();
        if values.iter().any(|v| !v.is_finite()) {
            return error(format!("accessor {accessor}: a number that isn't finite"));
        }
        Ok((values, width))
    }

    fn accessor(&self, i: usize) -> Result<&JAccessor, Error> {
        self.root
            .accessors
            .get(i)
            .ok_or_else(|| Error(format!("no accessor {i}")))
    }

    /// Every number of an accessor, exactly: those of its view, or zeros, and then those that it
    /// replaces sparsely.
    fn raw(&self, i: usize) -> Result<(Vec<f64>, usize), Error> {
        let a = self.accessor(i)?;
        let at = |what: &str| Error(format!("accessor {i}: {what}"));
        let width = match a.kind.as_str() {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" | "MAT2" => 4,
            "MAT3" => 9,
            "MAT4" => 16,
            other => return Err(at(&format!("no type {other}"))),
        };
        let size = size(a.component_type)
            .ok_or_else(|| at(&format!("no component type {}", a.component_type)))?;
        // Matrices of small numbers have padding in each column, which no model here uses.
        if size < 4 && a.kind.starts_with("MAT") {
            return Err(at("matrices of small numbers are not supported"));
        }
        let mut values = match a.buffer_view {
            Some(view) => {
                let data = self.view(view)?;
                let stride = self.root.buffer_views[view].byte_stride;
                run(
                    data,
                    a.byte_offset,
                    a.count,
                    width,
                    a.component_type,
                    stride,
                )
                .map_err(|e| at(&e))?
            }
            // All zeros, as glTF says.
            None => vec![0.0; a.count * width],
        };
        if let Some(sparse) = &a.sparse {
            let (indices, kind) = (&sparse.indices, sparse.indices.component_type);
            if !matches!(kind, 5121 | 5123 | 5125) {
                return Err(at("sparse indices that aren't unsigned whole numbers"));
            }
            let data = self.view(indices.buffer_view)?;
            let indices = run(data, indices.byte_offset, sparse.count, 1, kind, None)
                .map_err(|e| at(&format!("sparse indices: {e}")))?;
            let data = self.view(sparse.values.buffer_view)?;
            let replaced = run(
                data,
                sparse.values.byte_offset,
                sparse.count,
                width,
                a.component_type,
                None,
            )
            .map_err(|e| at(&format!("sparse values: {e}")))?;
            if indices.windows(2).any(|w| w[0] >= w[1]) {
                return Err(at("sparse indices that don't rise"));
            }
            for (&index, value) in indices.iter().zip(replaced.chunks_exact(width)) {
                // Whole numbers below 2^32, exactly.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let index = index as usize;
                let Some(element) = values.get_mut(index * width..(index + 1) * width) else {
                    return Err(at("a sparse index past the last element"));
                };
                element.copy_from_slice(value);
            }
        }
        Ok((values, width))
    }
}

/// `count` elements of `width` numbers of type `kind`, from `offset` in the bytes of a buffer view,
/// `stride` bytes apart or next to each other.
fn run(
    data: &[u8],
    offset: usize,
    count: usize,
    width: usize,
    kind: u32,
    stride: Option<usize>,
) -> Result<Vec<f64>, String> {
    let size = size(kind).ok_or_else(|| format!("no component type {kind}"))?;
    let element = width * size;
    let stride = stride.unwrap_or(element);
    if stride < element {
        return Err("a stride shorter than an element".into());
    }
    let mut values = Vec::with_capacity(count * width);
    for e in 0..count {
        let start = offset + e * stride;
        let bytes = data
            .get(start..start + element)
            .ok_or("it goes past its buffer view")?;
        for c in bytes.chunks_exact(size) {
            values.push(match (kind, c) {
                (5120, [b]) => f64::from(i8::from_le_bytes([*b])),
                (5121, [b]) => f64::from(*b),
                (5122, [a, b]) => f64::from(i16::from_le_bytes([*a, *b])),
                (5123, [a, b]) => f64::from(u16::from_le_bytes([*a, *b])),
                (5125, w) => f64::from(u32::from_le_bytes(w.try_into().expect("4 bytes"))),
                (_, w) => f64::from(f32::from_le_bytes(w.try_into().expect("4 bytes"))),
            });
        }
    }
    Ok(values)
}

/// The bytes of one number of a glTF component type.
fn size(kind: u32) -> Option<usize> {
    match kind {
        5120 | 5121 => Some(1),
        5122 | 5123 => Some(2),
        5125 | 5126 => Some(4),
        _ => None,
    }
}

/// The indices of a glTF primitive `mode` as a list of triangles, lines or points.
fn lists(mode: u32, indices: Vec<u32>) -> Result<(Mode, Vec<u32>), String> {
    let n = indices.len();
    let ends = |pairs: usize| -> Vec<u32> {
        (0..pairs)
            .flat_map(|i| [indices[i], indices[(i + 1) % n]])
            .collect()
    };
    Ok(match mode {
        0 => (Mode::Points, indices),
        1 if n.is_multiple_of(2) => (Mode::Lines, indices),
        1 => return Err("indices that make no lines".into()),
        // A loop of one vertex is a point, which makes no line.
        2 if n >= 2 => (Mode::Lines, ends(n)),
        3 => (Mode::Lines, ends(n.saturating_sub(1))),
        2 => (Mode::Lines, vec![]),
        TRIANGLES if n.is_multiple_of(3) => (Mode::Triangles, indices),
        TRIANGLES => return Err("indices that make no triangles".into()),
        // Every other triangle of a strip turns the other way, so two of its corners swap.
        5 => (
            Mode::Triangles,
            (0..n.saturating_sub(2))
                .flat_map(|i| {
                    let odd = i % 2;
                    [indices[i], indices[i + 1 + odd], indices[i + 2 - odd]]
                })
                .collect(),
        ),
        6 => (
            Mode::Triangles,
            (0..n.saturating_sub(2))
                .flat_map(|i| [indices[i + 1], indices[i + 2], indices[0]])
                .collect(),
        ),
        other => return Err(format!("no primitive mode {other}")),
    })
}

/// A glTF sampler. Filters that it leaves out are smooth.
fn sampler(s: &JTextureSampler) -> Result<Sampler, String> {
    let wrap = |w: Option<u32>| match w {
        None | Some(10497) => Ok(Wrap::Repeat),
        Some(33648) => Ok(Wrap::Mirror),
        Some(33071) => Ok(Wrap::Clamp),
        Some(other) => Err(format!("no wrap mode {other}")),
    };
    let magnify = match s.mag_filter {
        None | Some(9729) => Filter::Linear,
        Some(9728) => Filter::Nearest,
        Some(other) => return Err(format!("no magnification filter {other}")),
    };
    let (minify, mipmaps) = match s.min_filter {
        None | Some(9987) => (Filter::Linear, Some(Filter::Linear)),
        Some(9728) => (Filter::Nearest, None),
        Some(9729) => (Filter::Linear, None),
        Some(9984) => (Filter::Nearest, Some(Filter::Nearest)),
        Some(9985) => (Filter::Linear, Some(Filter::Nearest)),
        Some(9986) => (Filter::Nearest, Some(Filter::Linear)),
        Some(other) => return Err(format!("no minification filter {other}")),
    };
    Ok(Sampler {
        wrap: [wrap(s.wrap_s)?, wrap(s.wrap_t)?],
        magnify,
        minify,
        mipmaps,
    })
}

/// The vertex of each index, in their order. Empty stays empty.
fn unweld<T: Copy>(values: &[T], indices: &[u32]) -> Vec<T> {
    if values.is_empty() {
        return vec![];
    }
    indices.iter().map(|&i| values[i as usize]).collect()
}

/// The normal of its triangle for each index, for a model without normals.
fn flat_normals(positions: &[Vec3], indices: &[u32]) -> Vec<Vec3> {
    indices
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|t| {
            let [a, b, c] = t.map(|i| positions[i as usize]);
            let face = (b - a).cross(c - a).normalized().unwrap_or(Vec3::Y);
            [face; 3]
        })
        .collect()
}

/// Linear light to sRGB, as in a picture editor.
fn srgb(linear: f32) -> u8 {
    let c = linear.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * kepler_math::f32::pow(c, 1.0 / 2.4) - 0.055
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // From 0 to 255.
    let byte = (s * 255.0).round() as u8;
    byte
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_light_becomes_srgb() {
        assert_eq!([0.0, 1.0, 0.2, 2.0, -1.0].map(srgb), [0, 255, 124, 255, 0]);
    }

    fn no_files(_: &str) -> Result<Vec<u8>, String> {
        Err("no files here".into())
    }

    #[test]
    fn a_cut_glb_is_refused() {
        let mut cut = MAGIC.to_le_bytes().to_vec();
        cut.extend(2u32.to_le_bytes());
        cut.extend(100u32.to_le_bytes());
        cut.extend(50u32.to_le_bytes());
        cut.extend(JSON.to_le_bytes());
        assert_eq!(
            read(&cut, &mut no_files).unwrap_err().0,
            "a chunk of the GLB is cut off"
        );
    }

    #[test]
    fn a_node_loop_is_refused() {
        let node = |children: Vec<usize>| JNode {
            name: None,
            children,
            mesh: None,
            skin: None,
            translation: None,
            rotation: None,
            scale: None,
            matrix: None,
            camera: None,
            weights: None,
            extensions: JNodeExtensions::default(),
        };
        assert_eq!(order(&[node(vec![1]), node(vec![])]).unwrap(), [0, 1]);
        assert!(order(&[node(vec![1]), node(vec![0])]).is_err());
        assert!(order(&[node(vec![1]), node(vec![]), node(vec![1])]).is_err());
        assert!(order(&[node(vec![5])]).is_err());
    }

    #[test]
    fn flat_normals_face_out() {
        let p = [Vec3::ZERO, Vec3::X, Vec3::Y];
        assert_eq!(flat_normals(&p, &[0, 1, 2]), [Vec3::Z; 3]);
    }
}
