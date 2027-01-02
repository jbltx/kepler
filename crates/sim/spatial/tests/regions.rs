use kepler_ecs::codec::{CodecError, Reader, Writer};
use kepler_ecs::{Entity, Error, Part, World};
use kepler_math::{Quat, Transform, Vec3};
use kepler_physics::{Body, Heights, Motion, Physics, QueryError, Shape};
use kepler_spatial::{Crossings, Region, RegionId, Regions};
use std::cell::RefMut;
use std::collections::{BTreeMap, BTreeSet};

#[path = "../examples/region_digest.rs"]
mod region_digest;
use region_digest::{TICKS, Zones, region_digest};

fn world() -> World {
    Zones::empty()
}

fn physics(world: &World) -> RefMut<'_, Physics> {
    world.part_mut(Physics::NAME)
}

fn regions(world: &World) -> RefMut<'_, Regions> {
    world.part_mut(Regions::NAME)
}

fn update(world: &World) -> Crossings {
    regions(world).update(&physics(world)).unwrap()
}

fn at(position: Vec3) -> Transform {
    Transform {
        position,
        ..Transform::default()
    }
}

/// A ball region of 1 m around a point on the X axis.
fn zone(x: f32) -> Region {
    Region {
        shape: Shape::Sphere { radius: 1.0 },
        at: at(Vec3::X * x),
    }
}

/// Puts a small body there, wherever the entity was before.
fn put(world: &World, e: Entity, x: f32) {
    let mut physics = physics(world);
    physics.remove_body(e);
    let shape = Shape::Sphere { radius: 0.1 };
    physics.add_body(e, Body::new(shape, Motion::Static, Vec3::X * x));
}

#[test]
fn a_body_enters_stays_and_leaves() {
    let mut w = world();
    let e = w.spawn();
    put(&w, e, 5.0);
    let id = regions(&w).add(zone(0.0)).unwrap();
    assert_eq!(update(&w), Crossings::default());
    put(&w, e, 1.05);
    let only = vec![(id, e)];
    let entered = Crossings {
        entered: only.clone(),
        ..Crossings::default()
    };
    assert_eq!(update(&w), entered, "it touches");
    assert_eq!(regions(&w).inside(id), [e]);
    let stayed = Crossings {
        stayed: only.clone(),
        ..Crossings::default()
    };
    assert_eq!(update(&w), stayed);
    put(&w, e, 1.2);
    let left = Crossings {
        left: only,
        ..Crossings::default()
    };
    assert_eq!(update(&w), left);
    assert_eq!(regions(&w).inside(id), []);
    assert_eq!(update(&w), Crossings::default());
}

/// Steps from region to region in one update, with the bodies made in several orders.
#[test]
fn the_order_is_by_region_and_then_by_entity() {
    for order in [[0, 1, 2, 3], [3, 2, 1, 0], [2, 0, 3, 1]] {
        let mut w = world();
        let all: Vec<Entity> = (0..4).map(|_| w.spawn()).collect();
        // The second region is where the bodies start, and a third one covers both.
        let to = regions(&w).add(zone(10.0)).unwrap();
        let from = regions(&w).add(zone(0.0)).unwrap();
        let both = Region {
            shape: Shape::Sphere { radius: 20.0 },
            at: at(Vec3::ZERO),
        };
        let both = regions(&w).add(both).unwrap();
        let each = |id: RegionId| all.iter().map(move |&e| (id, e)).collect::<Vec<_>>();

        order.iter().for_each(|&i| put(&w, all[i], 0.0));
        let found = update(&w);
        assert_eq!(found.entered, [each(from), each(both)].concat());
        order.iter().for_each(|&i| put(&w, all[i], 10.0));
        let found = update(&w);
        assert_eq!(found.entered, each(to));
        assert_eq!(found.stayed, each(both));
        assert_eq!(found.left, each(from));
        // Crosswise: the first two go back, so there are entries and exits in both.
        order.iter().for_each(|&i| {
            if i < 2 {
                put(&w, all[i], 0.0);
            }
        });
        let found = update(&w);
        assert_eq!(found.entered, each(from)[..2]);
        assert_eq!(found.stayed, [&each(to)[2..], &each(both)[..]].concat());
        assert_eq!(found.left, each(to)[..2]);
    }
}

#[test]
fn a_despawned_entity_is_inside_nothing_and_nobody_reports_it() {
    let mut w = world();
    let (gone, other) = (w.spawn(), w.spawn());
    put(&w, gone, 0.0);
    put(&w, other, 0.0);
    let id = regions(&w).add(zone(0.0)).unwrap();
    let _ = update(&w);
    w.despawn(gone);
    assert_eq!(regions(&w).inside(id), [other]);
    w.save().expect("nothing refers to it");
    // Its index lives on in another entity, which was never inside.
    let new = w.spawn();
    assert_eq!(new.to_bits() as u32, gone.to_bits() as u32);
    put(&w, new, 0.0);
    let found = update(&w);
    assert_eq!(found.entered, [(id, new)]);
    assert_eq!(found.stayed, [(id, other)]);
    assert_eq!(found.left, []);
}

#[test]
fn an_entity_that_loses_its_body_leaves() {
    let mut w = world();
    let e = w.spawn();
    put(&w, e, 0.0);
    let id = regions(&w).add(zone(0.0)).unwrap();
    let _ = update(&w);
    physics(&w).remove_body(e);
    assert_eq!(update(&w).left, [(id, e)]);
}

#[test]
fn a_removed_region_gives_back_who_was_inside() {
    let mut w = world();
    let pair = [w.spawn(), w.spawn()];
    pair.iter().for_each(|&e| put(&w, e, 0.0));
    let [first, second] = [(); 2].map(|()| regions(&w).add(zone(0.0)).unwrap());
    let _ = update(&w);
    assert_eq!(regions(&w).remove(first), Some(pair.to_vec()));
    assert_eq!(regions(&w).remove(first), None);
    assert_eq!(regions(&w).get(first), None);
    // The new one is last in the order, has another id, and everybody enters it.
    let third = regions(&w).add(zone(0.0)).unwrap();
    assert!(first < second && second < third);
    let found = update(&w);
    assert_eq!(found.entered, pair.map(|e| (third, e)));
    assert_eq!(found.stayed, pair.map(|e| (second, e)));
    assert_eq!(found.left, []);
}

#[test]
fn characters_are_inside_too() {
    let mut w = world();
    let walker = w.spawn();
    physics(&w).add_character(walker, Vec3::X * 3.0);
    let id = regions(&w).add(zone(0.0)).unwrap();
    let walk = BTreeMap::from([(walker, [-6.0, 0.0])]);
    let mut seen = vec![];
    for _ in 0..90 {
        physics(&w).step(&walk);
        let found = update(&w);
        seen.extend(found.entered.iter().map(|_| "in"));
        seen.extend(found.left.iter().map(|_| "out"));
        assert!(
            found
                .entered
                .iter()
                .chain(&found.left)
                .all(|&x| x == (id, walker))
        );
    }
    assert_eq!(seen, ["in", "out"]);
}

/// The way in one tick against the length of the region and the body together, as the docs say.
#[test]
fn a_fast_body_is_seen_only_if_the_region_is_long_enough() {
    let pass = |speed: f32, phase: f32| {
        let mut physics = Physics::new(Vec3::ZERO);
        let half = Vec3::new(0.1, 2.0, 2.0);
        let wall = Region {
            shape: Shape::Box { half },
            at: Transform::default(),
        };
        let start = Vec3::X * (-20.0 + phase);
        let mut body = Body::new(Shape::Sphere { radius: 0.5 }, Motion::Dynamic, start);
        body.linear = Vec3::X * speed;
        let mut regions = Regions::default();
        regions.add(wall).unwrap();
        physics.add_body(World::new().spawn(), body);
        let mut entered = 0;
        for _ in 0..60 {
            physics.step(&BTreeMap::new());
            entered += regions.update(&physics).unwrap().entered.len();
        }
        entered
    };
    let phases = || (0..20u8).map(|i| f32::from(i) * 0.1);
    // Together 1.2 m, so 72 m/s. Jolt damps bodies a little, so there is some room.
    assert!(phases().all(|phase| pass(70.0, phase) == 1));
    let seen: usize = phases().map(|phase| pass(110.0, phase)).sum();
    assert!((1..20).contains(&seen), "some pass unseen: {seen}");
}

/// Also when bodies and regions come and go. Each tick starts from a snapshot and has to end in the
/// state of the run without one, so all later ticks are the same too.
#[test]
fn a_restore_at_any_tick_changes_no_report() {
    let mut zones = Zones::start();
    let mut run = vec![];
    for tick in 0..TICKS {
        let before = zones.world().save().unwrap();
        let report = zones.tick(tick);
        run.push((before, report, zones.world().hash().unwrap()));
    }
    let count = |of: fn(&Crossings) -> usize| run.iter().map(|(_, r, _)| of(&r.1)).sum::<usize>();
    let counts = [
        count(|c| c.entered.len()),
        count(|c| c.stayed.len()),
        count(|c| c.left.len()),
    ];
    assert!(counts.iter().all(|&n| n > 30), "{counts:?}");
    assert!(
        run.iter()
            .any(|(_, (gone, _), _)| gone.as_ref().is_some_and(|g| !g.1.is_empty()))
    );

    for (tick, (before, report, after)) in run.iter().enumerate().rev() {
        for new in [false, true] {
            if new {
                *zones.world() = Zones::empty();
            }
            zones.world().load(before).unwrap();
            let tick = u16::try_from(tick).unwrap();
            assert_eq!(zones.tick(tick), *report, "tick {tick}, new world: {new}");
            assert_eq!(zones.world().hash().unwrap(), *after, "tick {tick}");
        }
    }
}

/// A part whose snapshot can't be loaded if it says so.
struct Gate {
    refuses: bool,
}

impl Part for Gate {
    fn save(&self, out: &mut Writer) -> Result<(), CodecError> {
        out.value(&self.refuses)
    }
    fn load(&mut self, input: &mut Reader<'_>) -> Result<(), CodecError> {
        self.refuses = input.value()?;
        if self.refuses {
            return Err(CodecError::Invalid("the gate is closed".into()));
        }
        Ok(())
    }
}

/// The gate loads last, when all other parts have accepted theirs.
#[test]
fn a_refused_load_changes_no_report() {
    let [mut zones, mut quiet, mut other] = [false, false, true].map(|refuses| {
        let mut zones = Zones::start();
        zones.world().add_part("test.gate", Gate { refuses });
        zones
    });
    (1..50).for_each(|tick| drop(other.tick(tick)));
    let refused = other.world().save().unwrap();
    for tick in 0..TICKS {
        match zones.world().load(&refused) {
            Err(Error::Codec { part, .. }) => assert_eq!(part, "test.gate"),
            result => panic!("tick {tick}: {result:?}"),
        }
        assert_eq!(zones.tick(tick), quiet.tick(tick), "tick {tick}");
        assert_eq!(zones.world().hash(), quiet.world().hash(), "tick {tick}");
    }
}

#[test]
fn who_is_inside_is_in_the_hash() {
    let mut w = world();
    let e = w.spawn();
    put(&w, e, 0.0);
    regions(&w).add(zone(0.0)).unwrap();
    let before = w.hash().unwrap();
    let _ = update(&w);
    let inside = w.hash().unwrap();
    assert_ne!(inside, before);
    let _ = update(&w);
    assert_eq!(w.hash().unwrap(), inside, "staying changes nothing");
}

#[test]
fn a_region_that_makes_no_sense_is_an_error() {
    let mut regions = Regions::default();
    let mut refused = |shape: Shape, at: Transform| {
        let error = regions.add(Region { shape, at }).unwrap_err();
        assert_eq!(regions.ids().count(), 0);
        error
    };
    let ball = |radius| Shape::Sphere { radius };
    let origin = Transform::default();
    let mut turned = origin;
    turned.rotation.x = 1.0;
    let ground = Shape::Terrain(Heights::new(4, 1.0, vec![0.0; 16]).unwrap());
    for (shape, at) in [
        (ball(0.0), origin),
        (ball(1.0), turned),
        (ball(1.0), at(Vec3::X * 1.0e9)),
        (ground, origin),
    ] {
        assert!(matches!(refused(shape, at), QueryError::Invalid(_)));
    }
    assert_eq!(refused(ball(f32::NAN), origin), QueryError::NonFinite);
    let nowhere = at(Vec3::new(0.0, f32::INFINITY, 0.0));
    assert_eq!(refused(ball(1.0), nowhere), QueryError::NonFinite);
    let first = regions.add(zone(0.0)).unwrap();
    assert_eq!(regions.ids().collect::<Vec<_>>(), [first]);
}

/// What a save writes, by hand.
type Saved = (u32, BTreeMap<u32, ((Shape, Transform), Vec<Entity>)>);

#[test]
fn damaged_bytes_are_an_error_and_change_nothing() {
    let mut w = world();
    let (a, b) = (w.spawn(), w.spawn());
    put(&w, a, 0.0);
    put(&w, b, 0.0);
    let id = regions(&w).add(zone(0.0)).unwrap();
    let _ = update(&w);
    let load = |saved: &Saved| {
        let mut out = Writer::new();
        out.value(saved).unwrap();
        let bytes = out.into_bytes();
        let result = regions(&w).load(&mut Reader::new(&bytes));
        (bytes, result)
    };
    let good = || {
        let ball = Shape::Sphere { radius: 1.0 };
        let region = ((ball, Transform::default()), vec![a, b]);
        (1, BTreeMap::from([(0, region)]))
    };
    let (bytes, result) = load(&good());
    assert_eq!(result, Ok(()));
    let mut now = Writer::new();
    regions(&w).save(&mut now).unwrap();
    assert_eq!(now.as_bytes(), bytes, "so this is what a save writes");

    let before = w.hash();
    let damage: [fn(&mut Saved); 5] = [
        |s| s.0 = 0,
        |s| s.1.get_mut(&0).unwrap().1.reverse(),
        |s| {
            let members = &mut s.1.get_mut(&0).unwrap().1;
            members[1] = members[0];
        },
        |s| s.1.get_mut(&0).unwrap().0.0 = Shape::Sphere { radius: -1.0 },
        |s| s.1.get_mut(&0).unwrap().0.1.rotation.w = 9.0,
    ];
    for (i, damage) in damage.iter().enumerate() {
        let mut saved = good();
        damage(&mut saved);
        let (_, result) = load(&saved);
        assert!(matches!(result, Err(CodecError::Invalid(_))), "{i}");
        assert_eq!(w.hash(), before, "{i}");
    }
    assert_eq!(regions(&w).inside(id), [a, b]);
}

/// What UGAS asks of `visit`: positions instead of bodies, a filter that sees what an earlier region
/// just granted, and exits after all entries. Like the scenarios E24 and E26 of its corpus.
#[test]
fn regions_of_ugas_fit_on_visit() {
    /// Each region grants a tag, and may need another one.
    struct Rule {
        id: RegionId,
        needs: Option<&'static str>,
        grants: &'static str,
    }
    let mut world = World::new();
    let sailor = world.spawn();
    let mut regions = Regions::default();
    let mut rule = |x, needs, grants| Rule {
        id: regions.add(zone(x)).unwrap(),
        needs,
        grants,
    };
    let rules = [
        rule(0.0, None, "dock"),
        rule(10.0, Some("dock"), "aboard"),
        rule(10.0, Some("aboard"), "crew"),
    ];
    let mut tags = BTreeSet::new();
    let mut evaluate = |x: f32| {
        let mut left = vec![];
        for rule in &rules {
            let centre = regions.get(rule.id).unwrap().at.position;
            let near = (centre - Vec3::X * x).length() <= 1.0;
            let matches = rule.needs.is_none_or(|tag| tags.contains(tag));
            let inside = if near && matches {
                vec![sailor]
            } else {
                vec![]
            };
            let found = regions.visit(rule.id, inside);
            tags.extend(found.entered.iter().map(|_| rule.grants));
            left.extend(found.left.iter().map(|_| rule.grants));
        }
        left.iter().for_each(|tag| {
            tags.remove(tag);
        });
        tags.iter().copied().collect::<Vec<_>>()
    };
    assert_eq!(evaluate(0.0), ["dock"]);
    assert_eq!(evaluate(10.0), ["aboard", "crew"]);
    // It holds "dock" no more. The last region still sees the tag of the one being left.
    assert_eq!(evaluate(10.0), ["crew"]);
    assert_eq!(evaluate(10.0), [""; 0]);
}

#[test]
fn a_visit_takes_entities_in_any_order() {
    let mut world = World::new();
    let [a, b, c] = [(); 3].map(|()| world.spawn());
    let mut regions = Regions::default();
    let id = regions.add(zone(0.0)).unwrap();
    assert_eq!(regions.visit(id, vec![c, a, c]).entered, [(id, a), (id, c)]);
    let found = regions.visit(id, vec![c, b]);
    assert_eq!(found.entered, [(id, b)]);
    assert_eq!(found.stayed, [(id, c)]);
    assert_eq!(found.left, [(id, a)]);
}

/// CI runs this on Linux x64, and people on macOS arm64. How to get the number from wasm is in
/// `examples/region_digest.rs`. If you change the scene, take the new number from all of them.
#[test]
fn reports_have_the_same_bits_on_every_platform() {
    assert_eq!(format!("{:016x}", region_digest()), "bb24b79ca82359a7");
}

#[test]
fn a_turned_region_is_turned() {
    let mut w = world();
    let e = w.spawn();
    put(&w, e, 3.0);
    let long = |rotation| Region {
        shape: Shape::Box {
            half: Vec3::new(0.5, 0.5, 4.0),
        },
        at: Transform {
            position: Vec3::ZERO,
            rotation,
        },
    };
    regions(&w).add(long(Quat::IDENTITY)).unwrap();
    let turn = Quat::from_axis_angle(Vec3::Y, std::f32::consts::FRAC_PI_2);
    let turned = regions(&w).add(long(turn)).unwrap();
    assert_eq!(update(&w).entered, [(turned, e)]);
}

/// Each region is around (1, 2, 3), a bit inside and a bit outside of its surface.
#[test]
fn a_region_contains_the_points_inside_it() {
    let middle = Vec3::new(1.0, 2.0, 3.0);
    let check = |shape: &Shape, rotation, inside: &[[f32; 3]], outside: &[[f32; 3]]| {
        let region = Region {
            shape: shape.clone(),
            at: Transform {
                position: middle,
                rotation,
            },
        };
        for (points, expected) in [(inside, true), (outside, false)] {
            for &[x, y, z] in points {
                let point = middle + Vec3::new(x, y, z);
                assert_eq!(region.contains(point), expected, "{shape:?} {x} {y} {z}");
            }
        }
    };
    let upright = Quat::IDENTITY;
    check(
        &Shape::Sphere { radius: 2.0 },
        upright,
        &[[0.0; 3], [2.0, 0.0, 0.0], [0.0, -2.0, 0.0], [1.1, 1.1, 1.1]],
        &[[2.01, 0.0, 0.0], [0.0, 0.0, -2.01], [1.2, 1.2, 1.2]],
    );
    let half = Vec3::new(1.0, 2.0, 3.0);
    let cuboid = Shape::Box { half };
    check(
        &cuboid,
        upright,
        &[[1.0, 2.0, 3.0], [-1.0, -2.0, -3.0]],
        &[
            [1.01, 0.0, 0.0],
            [-1.01, 0.0, 0.0],
            [0.0, 2.01, 0.0],
            [0.0, -2.01, 0.0],
            [0.0, 0.0, 3.01],
            [0.0, 0.0, -3.01],
        ],
    );
    let capsule = Shape::Capsule {
        half: 1.0,
        radius: 0.5,
    };
    check(
        &capsule,
        upright,
        &[
            [0.0, 1.5, 0.0],
            [0.0, -1.5, 0.0],
            [0.5, 1.0, 0.0],
            [0.0, 0.0, -0.5],
        ],
        &[
            [0.0, 1.51, 0.0],
            [0.0, -1.51, 0.0],
            [0.51, 0.0, 0.0],
            [0.4, 1.4, 0.0],
        ],
    );
    // A quarter turn about Z puts the long side of the capsule along X.
    let turned = Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), std::f32::consts::FRAC_PI_2);
    check(&capsule, turned, &[[1.49, 0.0, 0.0]], &[[0.0, 1.49, 0.0]]);
    // An eighth of a turn the right way: the corner of the box goes to the left and up.
    let eighth = Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), std::f32::consts::FRAC_PI_4);
    check(&cuboid, eighth, &[[-1.3, 1.3, 0.0]], &[[1.3, 1.3, 0.0]]);

    let heights = Heights::new(4, 1.0, vec![0.0; 16]).unwrap();
    check(&Shape::Terrain(heights), upright, &[], &[[0.0; 3]]);
}

/// `visit` trusts its caller. A world that a dead entity is inside of can't be saved.
#[test]
fn a_world_with_a_dead_entity_inside_is_not_saved() {
    let mut w = world();
    let e = w.spawn();
    let id = regions(&w).add(zone(0.0)).unwrap();
    w.despawn(e);
    let _ = regions(&w).visit(id, vec![e]);
    match w.save() {
        Err(Error::Codec { part, .. }) => assert_eq!(part, Regions::NAME),
        result => panic!("{result:?}"),
    }
    assert!(w.hash().is_err());
}

/// A world only uses `load_apart`, but both are the contract of a [`Part`].
#[test]
fn regions_load_in_place_and_apart() {
    let bytes = |part: &dyn Part| {
        let mut out = Writer::new();
        part.save(&mut out).unwrap();
        out.into_bytes()
    };
    let mut w = world();
    let e = w.spawn();
    put(&w, e, 0.0);
    let id = regions(&w).add(zone(0.0)).unwrap();
    let _ = update(&w);
    let saved = bytes(&*regions(&w));

    let mut part = Regions::default();
    let before = bytes(&part);
    let apart = part.load_apart(&mut Reader::new(&saved)).unwrap();
    let apart = apart.expect("a new part");
    assert_eq!(bytes(apart.as_ref()), saved);
    let apart = (apart as Box<dyn std::any::Any>)
        .downcast::<Regions>()
        .unwrap();
    assert_eq!(apart.inside(id), [e]);
    assert_eq!(bytes(&part), before);

    part.load(&mut Reader::new(&saved)).unwrap();
    assert_eq!(part.inside(id), [e]);
}

/// `add` refuses a NaN, so a world never needs to scan the regions for one.
#[test]
fn regions_never_ask_for_a_nan_scan() {
    let mut part = Regions::default();
    assert!(!part.take_touched());
    part.add(zone(0.0)).unwrap();
    assert!(!part.take_touched());
}
