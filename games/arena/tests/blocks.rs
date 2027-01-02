//! Arena's copies of its blocks are in `blocks/<name>/`, and each block as it came in
//! `blocks/.origin/<name>/`. So `kepler block update <name>` in this folder updates a copy.

use std::{collections::BTreeMap, path::PathBuf};

use kepler_blocks::{Game, Registry, update};

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn each_copy_updates_from_the_registry_of_the_repository() {
    let game = Game::read(&folder()).unwrap();
    let names = game.blocks();
    let expected = [
        "chase",
        "fireball",
        "lava",
        "minds",
        "perception",
        "reach",
        "rounds",
        "walk",
    ];
    assert_eq!(names, expected);
    for name in names {
        let kept = game.kept(name).unwrap();
        assert_eq!(kept.origin.from, "../..", "{name}");
        let registry = Registry::open_in(&kept.origin.from, &folder()).unwrap();
        let block = registry.read(name).unwrap();
        let done = update(&block, &game, registry.origin(), &BTreeMap::new());
        let done = done.unwrap_or_else(|why| panic!("{name}: {why}"));
        assert!(
            done.plan.edits.is_empty(),
            "{name}: the registry has {}. Run `kepler block update {name}` in games/arena",
            done.to
        );
    }
}
