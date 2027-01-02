//! The system on its own, so that its package's tests see each change to it.

use std::collections::BTreeMap;

use kepler_ecs::{Entity, World};
use kepler_math::Pcg32;
use kepler_script::{Ask, Error, Gameplay, Play, Script, Space, SystemHost, Table, Values};

struct Host(Vec<BTreeMap<String, f64>>, Pcg32);

impl SystemHost for Host {
    fn actions(&self) -> Vec<BTreeMap<String, f64>> {
        self.0.clone()
    }
    fn random(&mut self) -> &mut Pcg32 {
        &mut self.1
    }
    fn space(&self) -> Option<Space> {
        Some(near)
    }
    fn play(&self) -> Option<Play> {
        Some(play)
    }
}

/// Each body in `t.near` is near the origin.
fn near(world: &World, ask: Ask, _: Entity, _: Entity, _: &[f64]) -> Result<Vec<u8>, Error> {
    assert_eq!(ask, Ask::OverlapSphere);
    let bodies = &world.part::<Values>("t.near").0;
    Ok(bodies.iter().flat_map(|b| b.to_le_bytes()).collect())
}

/// A body's `Speed` is in `t.speed`, at its place in `t.near`. `Warmth` goes to `t.warmed`, and
/// its handle is its place there, from 1. A handle that a system removes goes to `t.removed`. Who
/// is kept out of the regions, then who leaves them, goes to `t.shunned` with 1, then 0. Each try
/// of `Strike` goes to `t.tried` as the striker, then the target; only the first body's try on the
/// second starts.
fn play(world: &mut World, what: Gameplay, entity: Entity, name: &str) -> Result<Vec<u8>, Error> {
    let bits = entity.to_bits();
    let place = world
        .part::<Values>("t.near")
        .0
        .iter()
        .position(|b| b.to_bits() == bits);
    match (what, name) {
        (Gameplay::Attribute, "Speed") => {
            let speed = world.part::<Values>("t.speed").0[place.unwrap()];
            Ok(speed.to_le_bytes().to_vec())
        }
        (Gameplay::KeepOut | Gameplay::LeaveRegions, "") => {
            let what = f64::from(u8::from(what == Gameplay::KeepOut));
            let mut shunned = world.part_mut::<Values>("t.shunned");
            shunned.0.extend([f64::from_bits(bits), what]);
            Ok(vec![1])
        }
        (Gameplay::Apply, "Warmth") => {
            world
                .part_mut::<Values>("t.warmed")
                .0
                .push(f64::from_bits(bits));
            let handle = world.part::<Values>("t.warmed").0.len() as u64;
            Ok(handle.to_le_bytes().to_vec())
        }
        (Gameplay::RemoveHandle, digits) => {
            let handle: f64 = digits.parse().unwrap();
            world.part_mut::<Values>("t.removed").0.push(handle);
            Ok(vec![])
        }
        (Gameplay::Activate, _) => {
            let (target, ability) = name.split_once(' ').unwrap();
            assert_eq!(ability, "Strike");
            let target: u64 = target.parse().unwrap();
            let mut tried = world.part_mut::<Values>("t.tried");
            tried
                .0
                .extend([f64::from_bits(bits), f64::from_bits(target)]);
            let starts = place == Some(0) && tried.0.len() == 2;
            Ok(vec![u8::from(starts)])
        }
        _ => Err(Error::NoEffect(name.into())),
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

#[test]
fn warms_each_body_under_the_threshold() {
    let mut script = Script::native(kepler_runtime_test_drift::SCRIPT).unwrap();
    let mut world = World::new();
    for name in ["t.near", "t.speed", "t.warmed", "t.removed"] {
        world.add_part(name, Values::default());
    }
    // Under, at and over 1.5.
    let bodies: Vec<f64> = (0..3)
        .map(|_| f64::from_bits(world.spawn().to_bits()))
        .collect();
    world.part_mut::<Values>("t.near").0.clone_from(&bodies);
    world.part_mut::<Values>("t.speed").0 = vec![1.0, 1.5, 2.0];
    let mut host = Host(vec![], Pcg32::new(1, 1));
    script.run_system("Warm", &mut world, &mut host).unwrap();
    let warmed = &world.part::<Values>("t.warmed").0;
    assert_eq!(
        warmed.iter().map(|b| b.to_bits()).collect::<Vec<_>>(),
        [bodies[0].to_bits()]
    );
}

#[test]
fn keeps_each_warmed_body_out_of_the_regions() {
    let mut script = Script::native(kepler_runtime_test_drift::SCRIPT).unwrap();
    let mut world = World::new();
    for name in ["t.near", "t.speed", "t.shunned"] {
        world.add_part(name, Values::default());
    }
    // Under, at and over the Speed of a body that nothing warms.
    let bodies: Vec<f64> = (0..3)
        .map(|_| f64::from_bits(world.spawn().to_bits()))
        .collect();
    world.part_mut::<Values>("t.near").0.clone_from(&bodies);
    world.part_mut::<Values>("t.speed").0 = vec![0.5, 1.0, 2.0];
    let mut host = Host(vec![], Pcg32::new(1, 1));
    script.run_system("Shun", &mut world, &mut host).unwrap();
    let shunned = &world.part::<Values>("t.shunned").0;
    assert_eq!(shunned.len(), 4);
    assert_eq!(shunned[0].to_bits(), bodies[2].to_bits());
    assert_eq!(shunned[1], 1.0);
    assert_eq!(shunned[2].to_bits(), bodies[2].to_bits());
    assert_eq!(shunned[3], 0.0);
}

#[test]
fn warms_each_body_under_the_threshold_twice_and_takes_the_first_back() {
    let mut script = Script::native(kepler_runtime_test_drift::SCRIPT).unwrap();
    let mut world = World::new();
    for name in ["t.near", "t.speed", "t.warmed", "t.removed"] {
        world.add_part(name, Values::default());
    }
    // Under, at, under and over 1.5.
    let bodies: Vec<f64> = (0..4)
        .map(|_| f64::from_bits(world.spawn().to_bits()))
        .collect();
    world.part_mut::<Values>("t.near").0.clone_from(&bodies);
    world.part_mut::<Values>("t.speed").0 = vec![1.0, 1.5, 0.5, 2.0];
    let mut host = Host(vec![], Pcg32::new(1, 1));
    script.run_system("Twice", &mut world, &mut host).unwrap();
    let warmed = &world.part::<Values>("t.warmed").0;
    let (under, other) = (bodies[0].to_bits(), bodies[2].to_bits());
    assert_eq!(
        warmed.iter().map(|b| b.to_bits()).collect::<Vec<_>>(),
        [under, under, other, other]
    );
    // The first of each pair, by its handle.
    assert_eq!(world.part::<Values>("t.removed").0, [1.0, 3.0]);
}

#[test]
fn strikes_each_other_body_and_warms_the_striker_where_it_starts() {
    let mut script = Script::native(kepler_runtime_test_drift::SCRIPT).unwrap();
    let mut world = World::new();
    for name in ["t.near", "t.warmed", "t.tried"] {
        world.add_part(name, Values::default());
    }
    let bodies: Vec<f64> = (0..3)
        .map(|_| f64::from_bits(world.spawn().to_bits()))
        .collect();
    world.part_mut::<Values>("t.near").0.clone_from(&bodies);
    let mut host = Host(vec![], Pcg32::new(1, 1));
    script.run_system("Strike", &mut world, &mut host).unwrap();
    let bits = |values: &[f64]| values.iter().map(|b| b.to_bits()).collect::<Vec<_>>();
    let [a, b, c] = [0, 1, 2].map(|i| bodies[i].to_bits());
    // Each on each other one, never on itself.
    assert_eq!(
        bits(&world.part::<Values>("t.tried").0),
        [a, b, a, c, b, a, b, c, c, a, c, b]
    );
    // Only where it started.
    assert_eq!(bits(&world.part::<Values>("t.warmed").0), [a]);
}

#[test]
fn counts_by_the_pace_of_each() {
    let mut script = Script::native(kepler_runtime_test_drift::SCRIPT).unwrap();
    let mut world = World::new();
    for name in ["drift_pace", "drift_count"] {
        world.add_part(name, Table::default());
    }
    let [paced, still] = [(); 2].map(|()| world.spawn());
    world
        .part_mut::<Table>("drift_pace")
        .insert(paced, vec![1.5]);
    let mut host = Host(vec![], Pcg32::new(1, 1));
    for _ in 0..2 {
        script.run_system("Pace", &mut world, &mut host).unwrap();
    }
    let counts = world.part::<Table>("drift_count");
    assert_eq!(counts.get(paced), Some(&[3.0][..]));
    assert_eq!(counts.get(still), None);
}
