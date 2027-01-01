//! The system on its own, so that its package's tests see each change to it.

use std::collections::BTreeMap;

use kepler_ecs::World;
use kepler_math::Pcg32;
use kepler_script::{Script, SystemHost, Values};

struct Host(Vec<BTreeMap<String, f64>>, Pcg32);

impl SystemHost for Host {
    fn actions(&self) -> Vec<BTreeMap<String, f64>> {
        self.0.clone()
    }
    fn random(&mut self) -> &mut Pcg32 {
        &mut self.1
    }
}

#[test]
fn drifts_by_one_and_what_players_push_and_pull() {
    let mut script = Script::native(kepler_runtime_test_drift::SCRIPT).unwrap();
    let mut world = World::new();
    world.add_part("drift.offset", Values::default());
    let push = BTreeMap::from([("Push".to_string(), 0.5)]);
    let pull = BTreeMap::from([("Pull".to_string(), 0.25)]);
    let mut host = Host(vec![push, pull], Pcg32::new(1, 1));
    script.run_system("Drift", &mut world, &mut host).unwrap();
    assert_eq!(world.part::<Values>("drift.offset").0, [1.25]);
    host.0.clear();
    script.run_system("Drift", &mut world, &mut host).unwrap();
    assert_eq!(world.part::<Values>("drift.offset").0, [2.25]);
}

#[test]
fn scores_at_the_goal_and_starts_again() {
    let mut script = Script::native(kepler_runtime_test_drift::SCRIPT).unwrap();
    let mut world = World::new();
    for name in ["drift.offset", "session.outcome", "session.resets"] {
        world.add_part(name, Values::default());
    }
    let mut host = Host(vec![], Pcg32::new(1, 1));
    world.part_mut::<Values>("drift.offset").0 = vec![19.5];
    script.run_system("Score", &mut world, &mut host).unwrap();
    assert_eq!(world.part::<Values>("drift.offset").0, [19.5]);
    assert!(world.part::<Values>("session.outcome").0.is_empty());
    assert!(world.part::<Values>("session.resets").0.is_empty());
    world.part_mut::<Values>("drift.offset").0 = vec![20.0];
    script.run_system("Score", &mut world, &mut host).unwrap();
    assert_eq!(world.part::<Values>("drift.offset").0, [0.0]);
    assert_eq!(world.part::<Values>("session.resets").0, [1.0]);
    let outcome = world.part::<Values>("session.outcome").0.clone();
    assert_eq!(
        kepler_sdk::session::decode(&outcome),
        Some(("reached".to_string(), vec![0]))
    );
}
