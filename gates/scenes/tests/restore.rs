use kepler_scenes::{NAMES, Scene};

/// Every scene, restored into a used and a new world at ticks around its changes.
#[test]
fn scenes_restore_anywhere() {
    for name in NAMES {
        let mut scene = Scene::new(name);
        let (mut saves, mut hashes) = (vec![], vec![]);
        for tick in 0..1500 {
            if tick % 107 == 0 {
                saves.push((tick, scene.world.save().unwrap()));
            }
            hashes.push(scene.tick().unwrap());
        }
        for (tick, save) in saves.iter().rev() {
            let mut fresh = Scene::empty(name);
            for scene in [&mut scene, &mut fresh] {
                scene.world.load(save).unwrap();
                assert_eq!(&scene.world.save().unwrap(), save);
                for (i, expected) in hashes.iter().enumerate().skip(*tick).take(250) {
                    let got = scene.tick().unwrap();
                    assert_eq!(got, *expected, "{name}: restored at {tick}, differs at {i}");
                }
            }
        }
    }
}
