//! `hash-compare` trusts what the program writes.

use std::{fs, path::Path, process::Command};

use kepler_scenes::{NAMES, Scene};

/// What it prints, or nothing if it fails.
fn run(args: &[&str]) -> Option<String> {
    let mut program = Command::new(env!("CARGO_BIN_EXE_kepler-scenes"));
    let out = program.args(args).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    out.status.success().then(|| text.trim().to_owned())
}

#[test]
fn names_every_scene_and_the_math() {
    assert_eq!(run(&["names"]), Some(NAMES.join(" ")));
    let math = format!("{:016x}", kepler_math::digest());
    assert_eq!(run(&["math"]), Some(math));
    assert_eq!(run(&[]), None);
    assert_eq!(run(&["queries"]), None);
}

#[test]
fn writes_each_hash_and_snapshots_that_go_on() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("scenes-program");
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    assert!(run(&["queries", folder.to_str().unwrap()]).is_some());

    let mut scene = Scene::new("queries");
    let expected: Vec<u64> = (0..scene.ticks()).map(|_| scene.tick().unwrap()).collect();
    let bytes: Vec<u8> = expected.iter().flat_map(|h| h.to_le_bytes()).collect();
    assert_eq!(fs::read(folder.join("queries.hashes")).unwrap(), bytes);

    let mut snapshots = 0;
    for (tick, expected) in expected.iter().enumerate() {
        let file = folder.join(format!("queries-{tick}.snapshot"));
        if let Ok(snapshot) = fs::read(file) {
            let mut scene = Scene::empty("queries");
            scene.world_mut().load(&snapshot).unwrap();
            assert_eq!(scene.tick().unwrap(), *expected, "from tick {tick}");
            snapshots += 1;
        }
    }
    assert_eq!(snapshots, 10);
}
