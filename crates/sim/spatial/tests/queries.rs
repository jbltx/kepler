//! The rules of UGAS §17.2 for `OverlapSphere`, `OverlapCone` and `LineOfSight`. The corpus of UGAS
//! has no scenarios for them yet, so these follow the text.

use kepler_ecs::{Entity, World};
use kepler_math::Vec3;
use kepler_physics::{Body, Motion, Physics, QueryError, Shape};
use kepler_spatial::{SpatialFilter, line_of_sight, overlap_cone, overlap_sphere};
use kepler_ugas::content::{Affiliation, Content, ControllerDef, Definitions, Tag};
use kepler_ugas::{Anchor, ControllerId, TagId};
use std::sync::Arc;

fn controller(name: &str, team: Option<&str>, tags: &[&str]) -> ControllerDef {
    ControllerDef {
        name: name.into(),
        owned_tags: tags.iter().map(|t| Tag::new(t)).collect(),
        team: team.map(str::to_owned),
        ..ControllerDef::default()
    }
}

fn world() -> World {
    let controllers = vec![
        controller("Red", Some("Red"), &["Creature.Goblin"]),
        controller("Skeleton", Some("Red"), &["Creature.Undead.Skeleton"]),
        controller("Blue", Some("Blue"), &["Creature.Human", "State.Alive"]),
        controller("Loner", None, &[]),
    ];
    let content = Content::new(Definitions {
        controllers,
        ..Definitions::default()
    })
    .unwrap();
    let mut world = World::new();
    kepler_ugas::install(&mut world, Arc::new(content));
    world
}

/// A controller somewhere, or nowhere.
fn add(world: &mut World, config: &str, position: Option<[f64; 3]>) -> Entity {
    let entity = world.spawn();
    kepler_ugas::add_controller(world, entity, ControllerId::of(config), 1).unwrap();
    if let Some(position) = position {
        world.insert(entity, Anchor { position });
    }
    entity
}

fn filter(affiliation: Affiliation) -> SpatialFilter {
    SpatialFilter {
        affiliation,
        ..SpatialFilter::default()
    }
}

fn any() -> SpatialFilter {
    filter(Affiliation::Any)
}

fn sphere(world: &World, observer: Entity, radius: f64, filter: &SpatialFilter) -> Vec<Entity> {
    overlap_sphere(world, observer, [0.0; 3], radius, filter).unwrap()
}

#[test]
fn the_surface_of_a_sphere_belongs_to_it() {
    let mut w = world();
    let me = add(&mut w, "Red", Some([0.0; 3]));
    let on = add(&mut w, "Blue", Some([3.0, 0.0, 0.0]));
    let above = add(&mut w, "Blue", Some([0.0, -3.0, 0.0]));
    let _out = add(&mut w, "Blue", Some([3.000_000_1, 0.0, 0.0]));
    let _far = add(&mut w, "Blue", Some([2.5, 2.5, 0.0]));
    assert_eq!(sphere(&w, me, 3.0, &any()), [me, on, above]);
    assert_eq!(
        sphere(&w, me, 0.0, &any()),
        [me],
        "a radius of zero has its center"
    );
    let away = overlap_sphere(&w, me, [3.0, 0.0, 0.0], 0.0, &any()).unwrap();
    assert_eq!(away, [on], "it measures from the center it is given");
}

#[test]
fn the_team_model_decides_the_affiliation() {
    let mut w = world();
    let me = add(&mut w, "Red", Some([0.0; 3]));
    let ally = add(&mut w, "Skeleton", Some([1.0, 0.0, 0.0]));
    let foe = add(&mut w, "Blue", Some([2.0, 0.0, 0.0]));
    let loner = add(&mut w, "Loner", Some([3.0, 0.0, 0.0]));
    for (affiliation, want) in [
        (Affiliation::Any, vec![me, ally, foe, loner]),
        (Affiliation::Allied, vec![me, ally]),
        (Affiliation::SelfOnly, vec![me]),
        (Affiliation::Hostile, vec![foe]),
        (Affiliation::Neutral, vec![loner]),
        (Affiliation::ExcludeSelf, vec![ally, foe, loner]),
    ] {
        assert_eq!(
            sphere(&w, me, 10.0, &filter(affiliation)),
            want,
            "{affiliation:?}"
        );
    }
    // Without a team, everybody else is neutral, and nobody is allied or hostile.
    let seen_by_loner = |affiliation| sphere(&w, loner, 10.0, &filter(affiliation));
    assert_eq!(seen_by_loner(Affiliation::Neutral), [me, ally, foe]);
    assert_eq!(seen_by_loner(Affiliation::Allied), [loner]);
    assert_eq!(seen_by_loner(Affiliation::Hostile), []);
}

#[test]
fn an_observer_without_a_controller_has_no_team() {
    let mut w = world();
    let red = add(&mut w, "Red", Some([0.0; 3]));
    let nobody = w.spawn();
    assert_eq!(sphere(&w, nobody, 10.0, &filter(Affiliation::Hostile)), []);
    assert_eq!(
        sphere(&w, nobody, 10.0, &filter(Affiliation::Neutral)),
        [red]
    );
    assert!(!any().admits(&w, red, nobody), "it is no candidate either");
}

#[test]
fn tags_are_tested_with_those_below_them() {
    let mut w = world();
    let me = add(&mut w, "Red", Some([0.0; 3]));
    let skeleton = add(&mut w, "Skeleton", Some([1.0, 0.0, 0.0]));
    let human = add(&mut w, "Blue", Some([2.0, 0.0, 0.0]));
    let tags = |require: &[&str], exclude: &[&str]| {
        let filter = SpatialFilter {
            require_tags: require.iter().map(|t| TagId::of(t)).collect(),
            exclude_tags: exclude.iter().map(|t| TagId::of(t)).collect(),
            ..any()
        };
        sphere(&w, me, 10.0, &filter)
    };
    assert_eq!(tags(&["Creature.Undead"], &[]), [skeleton]);
    assert_eq!(tags(&["Creature"], &[]), [me, skeleton, human]);
    assert_eq!(tags(&["Creature.Human", "State.Alive"], &[]), [human]);
    assert_eq!(
        tags(&["Creature.Human", "State.Dead"], &[]),
        [],
        "all of them"
    );
    assert_eq!(tags(&[], &["Creature.Undead"]), [me, human]);
    assert_eq!(
        tags(&[], &["State.Dead", "Creature.Goblin"]),
        [skeleton, human]
    );
    assert_eq!(
        tags(&["Creature.Undead.Skeleton.King"], &[]),
        [],
        "not those above"
    );
}

#[test]
fn results_come_in_creation_order_not_entity_order() {
    let mut w = world();
    let me = add(&mut w, "Red", Some([0.0; 3]));
    let gone = add(&mut w, "Blue", Some([1.0, 0.0, 0.0]));
    let first = add(&mut w, "Blue", Some([2.0, 0.0, 0.0]));
    assert!(w.despawn(gone));
    let later = add(&mut w, "Blue", Some([0.5, 0.0, 0.0]));
    assert!(later < first, "the new one took the place of the old one");
    let hostile = filter(Affiliation::Hostile);
    assert_eq!(sphere(&w, me, 10.0, &hostile), [first, later]);
    let first_only = SpatialFilter {
        max_results: 1,
        ..hostile.clone()
    };
    assert_eq!(
        sphere(&w, me, 10.0, &first_only),
        [first],
        "not the nearest"
    );
    let room = SpatialFilter {
        max_results: 5,
        ..hostile
    };
    assert_eq!(sphere(&w, me, 10.0, &room), [first, later]);
}

#[test]
fn only_controllers_with_an_anchor_are_found() {
    let mut w = world();
    let me = add(&mut w, "Red", Some([0.0; 3]));
    let _nowhere = add(&mut w, "Blue", None);
    let thing = w.spawn();
    w.insert(
        thing,
        Anchor {
            position: [1.0, 0.0, 0.0],
        },
    );
    assert_eq!(sphere(&w, me, 10.0, &any()), [me]);
}

#[test]
fn a_cone_has_its_apex_surface_and_angle() {
    let mut w = world();
    let me = add(&mut w, "Red", Some([0.0; 3]));
    let ahead = add(&mut w, "Blue", Some([4.0, 0.0, 0.0]));
    let wide = add(&mut w, "Blue", Some([1.0, 0.0, 1.6]));
    let wider = add(&mut w, "Blue", Some([1.0, 0.0, 1.8]));
    let behind = add(&mut w, "Blue", Some([-1.0, 0.0, 0.0]));
    let far = add(&mut w, "Blue", Some([4.000_001, 0.0, 0.0]));
    let cone = |direction: [f64; 3], range: f64, half: f64| {
        overlap_cone(&w, me, [0.0; 3], direction, range, half, &any()).unwrap()
    };
    let x = [1.0, 0.0, 0.0];
    // 1.6 is 58 degrees away, 1.8 is 60.9.
    assert_eq!(cone(x, 4.0, 60.0), [me, ahead, wide]);
    assert_eq!(cone(x, 4.0, 0.0), [me, ahead], "a ray");
    assert_eq!(cone(x, 4.0, 180.0), [me, ahead, wide, wider, behind]);
    assert_eq!(cone(x, 10.0, 90.0), [me, ahead, wide, wider, far]);
    assert_eq!(
        cone([1e300, 0.0, 0.0], 4.0, 60.0),
        cone(x, 4.0, 60.0),
        "any length"
    );
    assert_eq!(cone([-2.0, 0.0, 0.0], 4.0, 1.0), [me, behind]);
    let elsewhere = overlap_cone(&w, me, [1.0, 0.0, 0.0], x, 3.0, 0.0, &any()).unwrap();
    assert_eq!(elsewhere, [ahead], "from its own apex");
    let hostile = filter(Affiliation::Hostile);
    let foes = overlap_cone(&w, me, [0.0; 3], x, 4.0, 60.0, &hostile).unwrap();
    assert_eq!(foes, [ahead, wide], "with the filter");
}

#[test]
fn a_cone_holds_a_target_exactly_on_its_edge() {
    let mut w = world();
    let me = add(&mut w, "Red", Some([0.0; 3]));
    let side = add(&mut w, "Blue", Some([0.0, 0.0, 3.0]));
    let _behind_side = add(&mut w, "Blue", Some([-1e-9, 0.0, 3.0]));
    let up = add(&mut w, "Blue", Some([0.0, 2.0, 0.0]));
    let cone = |direction: [f64; 3], half: f64| {
        overlap_cone(&w, me, [0.0; 3], direction, 4.0, half, &any()).unwrap()
    };
    // cos(90 degrees) rounds to 6e-17, not to 0.
    assert_eq!(cone([1.0, 0.0, 0.0], 90.0), [me, side, up]);
    assert_eq!(
        cone([1.0, 1.0, 0.0], 45.0),
        [me, up],
        "on the edge of a diagonal"
    );
}

/// 12, 5 and 13 make a right triangle. Divided by 13, the squares sum to just above 1.
#[test]
fn a_target_exactly_at_the_range_is_within() {
    let mut w = world();
    let me = add(&mut w, "Red", Some([0.0; 3]));
    let edge = add(&mut w, "Blue", Some([12.0, 5.0, 0.0]));
    assert_eq!(sphere(&w, me, 13.0, &any()), [me, edge]);
    let cone = overlap_cone(&w, me, [0.0; 3], [1.0, 0.0, 0.0], 13.0, 90.0, &any()).unwrap();
    assert_eq!(cone, [me, edge]);

    // The same in the smallest numbers, which have fewer bits.
    let tiny = f64::from_bits(1);
    let mut w = world();
    let me = add(&mut w, "Red", Some([0.0; 3]));
    let edge = add(&mut w, "Blue", Some([12.0 * tiny, 5.0 * tiny, 0.0]));
    let _out = add(&mut w, "Blue", Some([12.0 * tiny, 6.0 * tiny, 0.0]));
    assert_eq!(sphere(&w, me, 13.0 * tiny, &any()), [me, edge]);
}

/// 8589096156, 7512400000 and 11410903844 make a right triangle, but their squares round.
#[test]
fn a_far_target_exactly_at_the_range_is_within() {
    let mut w = world();
    let me = add(&mut w, "Red", Some([0.0; 3]));
    let edge = add(
        &mut w,
        "Blue",
        Some([8_589_096_156.0, 7_512_400_000.0, 0.0]),
    );
    let _out = add(
        &mut w,
        "Blue",
        Some([8_589_096_156.0, 7_512_400_001.0, 0.0]),
    );
    assert_eq!(sphere(&w, me, 11_410_903_844.0, &any()), [me, edge]);
}

/// Squares of these numbers would overflow to infinity, or underflow to 0.
#[test]
fn queries_take_the_largest_and_smallest_numbers() {
    let mut w = world();
    let me = add(&mut w, "Red", Some([0.0; 3]));
    let huge = add(&mut w, "Blue", Some([1e200, 0.0, 0.0]));
    let _huger = add(&mut w, "Blue", Some([1e201, 0.0, 0.0]));
    assert_eq!(sphere(&w, me, 1e200, &any()), [me, huge]);
    let x = [1.0, 0.0, 0.0];
    let cone = |w: &World, range: f64, half: f64| {
        overlap_cone(w, me, [0.0; 3], x, range, half, &any()).unwrap()
    };
    assert_eq!(cone(&w, 1e200, 10.0), [me, huge]);

    let mut w = world();
    let me = add(&mut w, "Red", Some([0.0; 3]));
    let tiny = add(&mut w, "Blue", Some([1e-200, 0.0, 0.0]));
    let _tinier = add(&mut w, "Blue", Some([2e-200, 0.0, 0.0]));
    assert_eq!(sphere(&w, me, 1e-200, &any()), [me, tiny]);
    assert_eq!(cone(&w, 1e-200, 10.0), [me, tiny]);
    // 84 degrees away: a way this short is no reason to count it as the apex.
    let mut w = world();
    let me = add(&mut w, "Red", Some([0.0; 3]));
    let _aside = add(&mut w, "Blue", Some([1e-200, 1e-199, 0.0]));
    assert_eq!(cone(&w, 1.0, 10.0), [me]);

    // The way from one end of the numbers to the other is longer than the largest.
    let mut w = world();
    let me = add(&mut w, "Red", Some([f64::MAX, 0.0, 0.0]));
    let _other_end = add(&mut w, "Blue", Some([-f64::MAX, 0.0, 0.0]));
    let found = overlap_sphere(&w, me, [f64::MAX, 0.0, 0.0], f64::MAX, &any()).unwrap();
    assert_eq!(found, [me]);
    let back = [-1.0, 0.0, 0.0];
    let found = overlap_cone(&w, me, [f64::MAX, 0.0, 0.0], back, f64::MAX, 10.0, &any());
    assert_eq!(found.unwrap(), [me]);
}

/// Distances count on each axis, and a direction off the axes keeps the angle of the cone.
#[test]
fn queries_measure_along_every_axis() {
    let mut w = world();
    let center = [1.0, 2.0, 3.0];
    let me = add(&mut w, "Red", Some(center));
    let up = add(&mut w, "Blue", Some([1.0, 4.0, 3.0]));
    let back = add(&mut w, "Blue", Some([1.0, 2.0, 1.0]));
    let _out = add(&mut w, "Blue", Some([1.0, 4.1, 3.0]));
    let found = overlap_sphere(&w, me, center, 2.0, &any()).unwrap();
    assert_eq!(found, [me, up, back]);

    let mut w = world();
    let me = add(&mut w, "Red", Some([0.0; 3]));
    // 31 degrees away from the diagonal, and 56.
    let near = add(&mut w, "Blue", Some([2.0, 0.5, 0.0]));
    let _wide = add(&mut w, "Blue", Some([1.0, -0.2, 0.0]));
    let found = overlap_cone(&w, me, [0.0; 3], [2.0, 2.0, 0.0], 10.0, 45.0, &any()).unwrap();
    assert_eq!(found, [me, near]);
}

#[test]
fn queries_refuse_numbers_that_make_no_sense() {
    let mut w = world();
    let me = add(&mut w, "Red", Some([0.0; 3]));
    let x = [1.0, 0.0, 0.0];
    let sphere = |center, radius| overlap_sphere(&w, me, center, radius, &any());
    let cone =
        |apex, direction, range, half| overlap_cone(&w, me, apex, direction, range, half, &any());
    let non_finite = Err(QueryError::NonFinite);
    assert_eq!(sphere([f64::NAN, 0.0, 0.0], 1.0), non_finite);
    assert_eq!(sphere([0.0; 3], f64::INFINITY), non_finite);
    assert_eq!(sphere([0.0; 3], f64::NAN), non_finite);
    assert!(matches!(
        sphere([0.0; 3], -1.0),
        Err(QueryError::Invalid(_))
    ));
    assert_eq!(cone([0.0, f64::NAN, 0.0], x, 1.0, 30.0), non_finite);
    assert_eq!(
        cone([0.0; 3], [0.0, 0.0, f64::INFINITY], 1.0, 30.0),
        non_finite
    );
    assert_eq!(cone([0.0; 3], x, f64::NAN, 30.0), non_finite);
    assert_eq!(cone([0.0; 3], x, 1.0, f64::NAN), non_finite);
    for (direction, range, half) in [
        ([0.0; 3], 1.0, 30.0),
        ([-0.0, 0.0, 0.0], 1.0, 30.0),
        (x, -0.5, 30.0),
        (x, 1.0, -1.0),
        (x, 1.0, 180.5),
    ] {
        let got = cone([0.0; 3], direction, range, half);
        assert!(
            matches!(got, Err(QueryError::Invalid(_))),
            "{direction:?} {range} {half}: {got:?}"
        );
    }
}

#[test]
fn what_occludes_is_the_callers_choice() {
    let mut w = World::new();
    let (wall, me, you) = (w.spawn(), w.spawn(), w.spawn());
    let mut physics = Physics::default();
    let half = Vec3::new(0.1, 2.0, 2.0);
    physics.add_body(
        wall,
        Body::new(Shape::Box { half }, Motion::Static, Vec3::ZERO),
    );
    physics.add_character(me, Vec3::new(-3.0, 0.0, 0.0));
    physics.add_character(you, Vec3::new(3.0, 0.0, 0.0));
    let (a, b) = (Vec3::new(-3.0, 0.0, 0.0), Vec3::new(3.0, 0.0, 0.0));
    let sees = |a, b, occludes: &dyn Fn(Entity) -> bool| line_of_sight(&physics, a, b, occludes);
    assert_eq!(sees(a, b, &|e| e == wall), Ok(false));
    assert_eq!(sees(b, a, &|e| e == wall), Ok(false), "both ways");
    assert_eq!(sees(a, b, &|_| false), Ok(true));
    assert_eq!(
        sees(a, b, &|e| e == you),
        Ok(false),
        "the two count if the caller says so"
    );
    let over = Vec3::Y * 2.5;
    assert_eq!(
        sees(a + over, b + over, &|e| e == wall),
        Ok(true),
        "above the wall"
    );
    let inside = Vec3::new(0.05, 0.0, 0.0);
    assert_eq!(
        sees(a, inside, &|e| e == wall),
        Ok(false),
        "the end is in the wall"
    );
    assert_eq!(
        sees(inside, b, &|e| e == wall),
        Ok(false),
        "the start is in the wall"
    );
    assert_eq!(sees(b, b, &|_| true), Ok(true), "a point sees itself");
    let close = b + Vec3::X * 0.000_5;
    assert_eq!(
        sees(b, close, &|_| true),
        Ok(true),
        "closer than the smallest length"
    );
    let smallest = Vec3::Y * kepler_physics::limits::SMALLEST;
    assert_eq!(
        (inside + smallest - inside).length(),
        kepler_physics::limits::SMALLEST
    );
    assert_eq!(
        sees(inside, inside + smallest, &|_| true),
        Ok(false),
        "the smallest length"
    );
    assert_eq!(
        sees(a, Vec3::new(f32::NAN, 0.0, 0.0), &|_| true),
        Err(QueryError::NonFinite)
    );
    let beyond = Vec3::new(200_000.0, 0.0, 0.0);
    assert!(matches!(
        sees(a, beyond, &|_| true),
        Err(QueryError::Invalid(_))
    ));
}
