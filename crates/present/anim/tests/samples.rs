//! The Khronos glTF sample models of `samples.toml`: what each reads as, or why it is refused.
//! `cargo xtask gltf-samples` fetches them and runs this. `tests/samples.txt` holds what they
//! should give, one line for each model file. A change of what the loader can read changes lines
//! there: `cargo xtask gltf-samples --write` writes them anew, for the PR to show.

use kepler_anim::{Map, Mode, Model, Projection};
use std::{fmt::Write, path::Path};

/// FNV-1a, 64 bits: enough to see that a change touched what was read.
struct Hash(u64);

impl Hash {
    fn bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }

    fn floats<'a>(&mut self, floats: impl IntoIterator<Item = &'a f32>) {
        for f in floats {
            self.bytes(&f.to_bits().to_le_bytes());
        }
    }

    fn count(&mut self, n: usize) {
        self.bytes(&(n as u64).to_le_bytes());
    }
}

/// Every number that the loader read, in one hash.
fn hash(model: &Model) -> u64 {
    let mut h = Hash(0xcbf2_9ce4_8422_2325);
    h.count(model.nodes.len());
    for node in &model.nodes {
        h.bytes(node.name.as_deref().unwrap_or("").as_bytes());
        h.count(node.parent.unwrap_or(usize::MAX));
        let r = &node.rest;
        h.floats(&[
            r.translation.x,
            r.translation.y,
            r.translation.z,
            r.rotation.x,
            r.rotation.y,
            r.rotation.z,
            r.rotation.w,
            r.scale.x,
            r.scale.y,
            r.scale.z,
        ]);
        h.floats(node.matrix.iter().flat_map(|m| &m.0));
        h.floats(&node.weights);
    }
    for skin in &model.skins {
        h.count(skin.joints.len());
        skin.joints.iter().for_each(|&j| h.count(j));
        h.floats(skin.inverse_bind.iter().flat_map(|m| &m.0));
    }
    for part in &model.parts {
        h.count(part.node);
        h.count(part.skin.unwrap_or(usize::MAX));
        h.count(part.positions.len());
        h.floats(part.positions.iter().flat_map(|v| [&v.x, &v.y, &v.z]));
        h.floats(part.normals.iter().flat_map(|v| [&v.x, &v.y, &v.z]));
        part.joints
            .iter()
            .flatten()
            .for_each(|&j| h.count(j.into()));
        h.floats(part.weights.iter().flatten());
        part.indices.iter().for_each(|&i| h.count(i as usize));
        h.bytes(format!("{:?} {:?} {}", part.mode, part.alpha, part.double_sided).as_bytes());
        h.bytes(&part.color);
        h.floats(&[part.opacity, part.roughness, part.metalness]);
        h.floats(&part.emissive);
        h.floats(part.uvs.iter().flatten());
        h.floats(part.uvs1.iter().flatten());
        h.floats(part.colors.iter().flatten());
        for map in maps(part) {
            match map {
                None => h.count(0),
                Some(map) => {
                    h.count(map.image.width as usize);
                    h.count(map.image.height as usize);
                    h.bytes(&map.image.rgba);
                    h.bytes(format!("{} {:?}", map.set, map.sampler).as_bytes());
                    h.floats(&map.transform);
                    h.floats(&[map.strength]);
                }
            }
        }
        for target in &part.targets {
            h.floats(target.positions.iter().flat_map(|v| [&v.x, &v.y, &v.z]));
            h.floats(target.normals.iter().flat_map(|v| [&v.x, &v.y, &v.z]));
        }
    }
    for clip in &model.clips {
        h.bytes(clip.name.as_bytes());
        for channel in &clip.channels {
            h.count(channel.node);
            h.bytes(format!("{:?} {:?}", channel.path, channel.interpolation).as_bytes());
            h.floats(&channel.times);
            h.floats(channel.values.iter().flatten());
        }
        for morph in &clip.morphs {
            h.count(morph.node);
            h.bytes(format!("{:?}", morph.interpolation).as_bytes());
            h.floats(&morph.times);
            h.floats(&morph.values);
        }
    }
    for camera in &model.cameras {
        h.count(camera.node);
        match camera.projection {
            Projection::Perspective {
                y_fov,
                aspect,
                near,
                far,
            } => h.floats(&[y_fov, aspect.unwrap_or(0.0), near, far.unwrap_or(0.0)]),
            Projection::Orthographic {
                x_mag,
                y_mag,
                near,
                far,
            } => h.floats(&[x_mag, y_mag, near, far]),
        }
    }
    for light in &model.lights {
        h.count(light.node);
        h.bytes(format!("{:?}", light.kind).as_bytes());
        h.floats(&light.color);
        h.floats(&[light.intensity, light.range.unwrap_or(0.0)]);
    }
    h.0
}

fn maps(part: &kepler_anim::Part) -> [&Option<Map>; 5] {
    let t = &part.textures;
    [
        &t.base_color,
        &t.normal,
        &t.metallic_roughness,
        &t.occlusion,
        &t.emissive,
    ]
}

/// One line: the counts, bounds and hash of a model, or why it was refused.
fn line(folder: &Path, entry: &str) -> String {
    let path = folder.join(entry);
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let beside = path.parent().expect("a file in a folder");
    let model = Model::from_gltf(&bytes, |file| {
        std::fs::read(beside.join(file)).map_err(|e| e.to_string())
    });
    let model = match model {
        Ok(model) => model,
        Err(e) => return format!("{entry}: refused: {e}"),
    };
    let vertices: usize = model.parts.iter().map(|p| p.positions.len()).sum();
    let drawn = |mode: Mode, corners: usize| -> usize {
        model
            .parts
            .iter()
            .filter(|p| p.mode == mode)
            .map(|p| p.indices.len() / corners)
            .sum()
    };
    let triangles = drawn(Mode::Triangles, 3);
    let pictures: usize = model
        .parts
        .iter()
        .map(|p| maps(p).iter().filter(|i| i.is_some()).count())
        .sum();
    let mut out = format!(
        "{entry}: nodes {}, skins {}, parts {}, vertices {vertices}, triangles {triangles}, \
         textures {pictures}, clips {}",
        model.nodes.len(),
        model.skins.len(),
        model.parts.len(),
        model.clips.len(),
    );
    // Only where there are, so that the lines of other models stay short.
    let targets: usize = model.parts.iter().map(|p| p.targets.len()).sum();
    for (what, n) in [
        ("lines", drawn(Mode::Lines, 2)),
        ("points", drawn(Mode::Points, 1)),
        ("morph targets", targets),
        ("cameras", model.cameras.len()),
        ("lights", model.lights.len()),
    ] {
        if n > 0 {
            let _ = write!(out, ", {what} {n}");
        }
    }
    if let Some((low, high)) = model.bounds() {
        let _ = write!(
            out,
            ", from [{}, {}, {}] to [{}, {}, {}]",
            low.x, low.y, low.z, high.x, high.y, high.z
        );
    }
    let _ = write!(out, ", hash {:016x}", hash(&model));
    out
}

#[test]
#[ignore = "needs the sample models: cargo xtask gltf-samples"]
fn each_sample_model_reads_as_before() {
    let folder = std::env::var_os("KEPLER_GLTF_SAMPLES")
        .expect("KEPLER_GLTF_SAMPLES names the folder of the sample models");
    let folder = Path::new(&folder);
    // `cargo xtask gltf-samples` lists the model files to read, from `samples.toml`.
    let entries = std::fs::read_to_string(folder.join("read.txt")).expect("read.txt");
    let entries: Vec<&str> = entries.lines().collect();
    // One thread per core, not per model: each holds a whole model in memory.
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut got: Vec<(usize, String)> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..workers.min(entries.len()))
            .map(|_| {
                scope.spawn(|| {
                    let mut done = vec![];
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(entry) = entries.get(i) else {
                            return done;
                        };
                        done.push((i, line(folder, entry)));
                    }
                })
            })
            .collect();
        threads
            .into_iter()
            .flat_map(|t| t.join().unwrap())
            .collect()
    });
    // The order of the manifest, whichever thread read each model.
    got.sort_by_key(|&(i, _)| i);
    let mut got = got
        .into_iter()
        .map(|(_, line)| line)
        .collect::<Vec<_>>()
        .join("\n");
    got.push('\n');
    let expected_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/samples.txt");
    if std::env::var_os("KEPLER_GLTF_SAMPLES_WRITE").is_some() {
        std::fs::write(&expected_path, &got).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&expected_path).unwrap_or_default();
    let differ: Vec<String> = got
        .lines()
        .zip(expected.lines().chain(std::iter::repeat("(nothing)")))
        .filter(|(g, e)| g != e)
        .map(|(g, e)| format!("  expected {e}\n  got      {g}"))
        .collect();
    assert!(
        differ.is_empty() && got.lines().count() == expected.lines().count(),
        "the sample models read differently from tests/samples.txt. If that is on purpose, \
         run `cargo xtask gltf-samples --write` and say why in the PR.\n{}",
        differ.join("\n")
    );
}
