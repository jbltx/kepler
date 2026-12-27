use kepler_scenes::{NAMES, Scene};

/// Every scene, restored into a used and a new world at ticks around its changes.
#[test]
fn scenes_restore_anywhere() {
    for name in NAMES {
        let mut scene = Scene::new(name);
        let (mut saves, mut hashes) = (vec![], vec![]);
        let ticks = scene.ticks().min(1500);
        let every = if ticks < 1000 { 23 } else { 107 };
        for tick in 0..ticks {
            if tick % every == 0 {
                saves.push((
                    usize::try_from(tick).unwrap(),
                    scene.world().save().unwrap(),
                ));
            }
            hashes.push(scene.tick().unwrap());
        }
        for (tick, save) in saves.iter().rev() {
            let mut fresh = Scene::empty(name);
            for scene in [&mut scene, &mut fresh] {
                scene.world_mut().load(save).unwrap();
                assert_eq!(&scene.world().save().unwrap(), save);
                for (i, expected) in hashes.iter().enumerate().skip(*tick).take(250) {
                    let got = scene.tick().unwrap();
                    assert_eq!(got, *expected, "{name}: restored at {tick}, differs at {i}");
                }
            }
        }
    }
}
