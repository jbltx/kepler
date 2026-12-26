//! Runs one scene for `cargo xtask hash-compare`.
//!
//! `kepler-scenes <scene> <folder>` writes the hash of each tick, and some snapshots.
//! `kepler-scenes math` prints the digest of `kepler-math`.

use std::{env, fs, path::Path, time::Instant};

use kepler_scenes::Scene;

const TICKS: usize = 10_000;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    let (name, folder) = match &args[..] {
        [math] if math == "math" => {
            println!("{:016x}", kepler_math::digest());
            return Ok(());
        }
        [name, folder] => (name, Path::new(folder)),
        _ => return Err("usage: kepler-scenes <scene> <folder>, or kepler-scenes math".into()),
    };
    let mut scene = Scene::new(name);
    let mut hashes = Vec::with_capacity(TICKS * 8);
    let start = Instant::now();
    for tick in 0..TICKS {
        // Not a multiple of anything the scenes do.
        if tick % 997 == 500 {
            fs::write(
                folder.join(format!("{name}-{tick}.snapshot")),
                scene.world.save()?,
            )?;
        }
        hashes.extend(scene.tick()?.to_le_bytes());
    }
    let ms = start.elapsed().as_secs_f64() * 1000.0 / TICKS as f64;
    fs::write(folder.join(format!("{name}.hashes")), hashes)?;
    println!("{name}: {TICKS} ticks, {ms:.3} ms each with the hash");
    Ok(())
}
