//! Runs one scene for `cargo xtask hash-compare`.
//!
//! `kepler-scenes <scene> <folder>` writes the hash of each tick, and some snapshots.
//! `kepler-scenes names` prints the names of the scenes.
//! `kepler-scenes math` prints the digest of `kepler-math`.

use std::{env, fs, path::Path, time::Instant};

use kepler_scenes::{NAMES, Scene};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    let (name, folder) = match &args[..] {
        [math] if math == "math" => {
            println!("{:016x}", kepler_math::digest());
            return Ok(());
        }
        [names] if names == "names" => {
            println!("{}", NAMES.join(" "));
            return Ok(());
        }
        [name, folder] => (name, Path::new(folder)),
        _ => return Err(
            "usage: kepler-scenes <scene> <folder>, or kepler-scenes names, or kepler-scenes math"
                .into(),
        ),
    };
    let mut scene = Scene::new(name);
    let ticks = scene.ticks();
    let mut hashes = vec![];
    // Ten snapshots. Not at a multiple of anything the long scenes do.
    let every = (ticks / 10).min(997);
    let start = Instant::now();
    for tick in 0..ticks {
        if tick % every == every / 2 + 2 {
            fs::write(
                folder.join(format!("{name}-{tick}.snapshot")),
                scene.world().save()?,
            )?;
        }
        hashes.extend(scene.tick()?.to_le_bytes());
    }
    let ms = start.elapsed().as_secs_f64() * 1000.0 / ticks as f64;
    fs::write(folder.join(format!("{name}.hashes")), hashes)?;
    println!("{name}: {ticks} ticks, {ms:.3} ms each with the hash");
    Ok(())
}
