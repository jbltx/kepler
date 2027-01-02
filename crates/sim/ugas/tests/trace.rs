//! The notes for tools, and what a view says about active modifiers and bounds.

use kepler_ecs::{Entity, World};
use kepler_ugas::content::{
    AbilityDef, AbilityGrant, AttributeDef, AttributeSet, Bound, Content, ControllerDef,
    Definitions, Duration, EffectDef, ExecutionPolicy, Magnitude, Modifier, Operation, Period,
    Task,
};
use kepler_ugas::save::{capture, restore};
use kepler_ugas::{
    AbilityId, AppliedBy, AttributeId, Clamp, ControllerId, EffectId, EffectSpec, Handle, Note,
    Noted, Side, Time, Write, activate_by_name, add_controller, advance, apply, content_of,
    install, take_notes, trace, view,
};
use std::num::NonZeroU32;
use std::sync::Arc;

fn id(name: &str) -> AttributeId {
    AttributeId::of(name)
}

fn change(attribute: &str, operation: Operation, value: f64) -> Modifier {
    Modifier {
        attribute: id(attribute),
        operation,
        magnitude: Magnitude::Value(value),
        channel: None,
    }
}

fn effect(name: &str, duration: Duration, modifiers: Vec<Modifier>) -> EffectDef {
    EffectDef {
        name: name.into(),
        duration,
        modifiers,
        ..EffectDef::default()
    }
}

fn definitions() -> Definitions {
    use Operation::{Add, Multiply, Override};
    let second = Duration::HasDuration(Magnitude::Value(1.0));
    let attribute = |name: &str, base, min, max| AttributeDef {
        name: name.into(),
        base,
        min,
        max,
    };
    let half = Period {
        seconds: 0.5,
        execute_on_application: false,
    };
    Definitions {
        effects: vec![
            effect(
                "Hit",
                Duration::Instant,
                vec![
                    change("Health", Add, -30.0),
                    change("Health", Multiply, 0.5),
                ],
            ),
            effect(
                "Heal",
                Duration::Instant,
                vec![change("Health", Add, 500.0)],
            ),
            effect(
                "Kill",
                Duration::Instant,
                vec![change("Health", Add, -500.0)],
            ),
            effect(
                "Weaken",
                Duration::Instant,
                vec![change("Most", Add, -60.0)],
            ),
            effect(
                "Huge",
                Duration::Instant,
                vec![change("Health", Multiply, 1e308)],
            ),
            effect("Odd", Duration::Instant, vec![change("Crossed", Add, 1.0)]),
            effect(
                "Odder",
                Duration::Instant,
                vec![change("Crossed", Add, 100.0)],
            ),
            effect(
                "Cost",
                Duration::Instant,
                vec![change("Energy", Add, -10.0)],
            ),
            EffectDef {
                expiration_effects: vec![EffectId::of("Hit")],
                ..effect("Fuse", second.clone(), vec![])
            },
            EffectDef {
                execution_policy: ExecutionPolicy::RunInMerge,
                ..effect("Merge", second.clone(), vec![])
            },
            EffectDef {
                execution_policy: ExecutionPolicy::RunInSequence,
                ..effect("Queue", second.clone(), vec![])
            },
            EffectDef {
                period: Some(half),
                ..effect("Burn", second, vec![change("Health", Add, -5.0)])
            },
            EffectDef {
                priority: 3,
                ..effect(
                    "Boost",
                    Duration::Infinite,
                    vec![
                        change("Health", Add, 50.0),
                        Modifier {
                            channel: Some("Buff".into()),
                            ..change("Health", Multiply, 2.0)
                        },
                        change("Energy", Override, -4.0),
                    ],
                )
            },
            effect(
                "Vast",
                Duration::Infinite,
                vec![change("Most", Add, f64::MAX), change("Most", Add, f64::MAX)],
            ),
            effect(
                "Nil",
                Duration::Infinite,
                vec![change("Most", Multiply, 0.0)],
            ),
        ],
        abilities: vec![AbilityDef {
            name: "Bolt".into(),
            cost: Some(EffectId::of("Cost")),
            tasks: vec![
                Task::WaitDelay(0.5),
                Task::ApplyEffectToTarget {
                    effect: EffectId::of("Hit"),
                    max_range: None,
                    affiliation: None,
                    require: vec![],
                    exclude: vec![],
                },
            ],
            ..AbilityDef::default()
        }],
        controllers: vec![ControllerDef {
            name: "Unit".into(),
            attribute_sets: vec![AttributeSet {
                name: "Stats".into(),
                attributes: vec![
                    attribute(
                        "Health",
                        100.0,
                        Some(Bound::Value(0.0)),
                        Some(Bound::Attribute(id("Most"))),
                    ),
                    attribute("Most", 100.0, None, None),
                    attribute("Energy", 25.0, Some(Bound::Value(0.0)), None),
                    attribute(
                        "Crossed",
                        7.0,
                        Some(Bound::Value(10.0)),
                        Some(Bound::Value(5.0)),
                    ),
                ],
            }],
            abilities: vec![AbilityGrant::new(AbilityId::of("Bolt"))],
            ..ControllerDef::default()
        }],
        ..Definitions::default()
    }
}

fn world() -> World {
    let mut world = World::new();
    let content = Content::new(definitions()).unwrap();
    assert_eq!(content.warnings(), []);
    install(&mut world, Arc::new(content));
    world
}

fn spawn(world: &mut World) -> Entity {
    let entity = world.spawn();
    add_controller(world, entity, ControllerId::of("Unit"), 7).unwrap();
    entity
}

/// A world that takes notes, with an entity in it.
fn traced() -> (World, Entity) {
    let mut world = world();
    let entity = spawn(&mut world);
    trace(&mut world);
    (world, entity)
}

#[track_caller]
fn hit(world: &mut World, target: Entity, effect: &str) -> Handle {
    let spec = EffectSpec::new(EffectId::of(effect));
    apply(world, target, spec).unwrap().handle
}

fn at(seconds: f64) -> Time {
    Time::from_seconds(seconds).unwrap()
}

/// The writes of the notes so far.
fn writes(world: &mut World) -> Vec<Write> {
    let notes = take_notes(world).into_iter();
    let writes = notes.filter_map(|note| match note.what {
        Noted::Wrote { write, .. } => Some(write),
        _ => None,
    });
    writes.collect()
}

#[test]
fn notes_come_only_when_asked_for() {
    let mut world = world();
    let entity = spawn(&mut world);
    hit(&mut world, entity, "Hit");
    assert_eq!(take_notes(&mut world), []);
    trace(&mut world);
    assert_eq!(take_notes(&mut world), []);
    let handle = hit(&mut world, entity, "Hit");
    let notes = take_notes(&mut world);
    let by = AppliedBy::Call;
    let applied = Noted::Applied { handle, by };
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[0].target, entity);
    assert_eq!(notes[0].what, applied);
    assert_eq!(take_notes(&mut world), []);
}

#[test]
fn notes_are_no_state() {
    let run = |noted: bool| {
        let mut world = world();
        let entity = spawn(&mut world);
        if noted {
            trace(&mut world);
        }
        hit(&mut world, entity, "Burn");
        advance(&mut world, at(0.7)).unwrap();
        world
    };
    let (mut noted, plain) = (run(true), run(false));
    let bytes = noted.save().unwrap();
    assert_eq!(bytes, plain.save().unwrap());
    assert_ne!(take_notes(&mut noted), []);
    noted.load(&bytes).unwrap();
    assert_eq!(take_notes(&mut noted), []);
    advance(&mut noted, at(1.1)).unwrap();
    assert_ne!(take_notes(&mut noted), []);
}

#[test]
fn a_write_has_each_step() {
    let (mut world, entity) = traced();
    hit(&mut world, entity, "Hit");
    hit(&mut world, entity, "Kill");
    let changes = vec![(Operation::Add, -30.0), (Operation::Multiply, 0.5)];
    let first = Write {
        attribute: id("Health"),
        from: 100.0,
        clamped_first: None,
        changes,
        clamped: None,
        to: 35.0,
    };
    let second = Write {
        attribute: id("Health"),
        from: 35.0,
        clamped_first: None,
        changes: vec![(Operation::Add, -500.0)],
        clamped: Some(Clamp {
            side: Side::Min,
            to: 0.0,
            by: None,
        }),
        to: 0.0,
    };
    assert_eq!(writes(&mut world), [first, second]);
}

#[test]
fn a_write_names_the_attribute_that_is_its_bound() {
    let (mut world, entity) = traced();
    hit(&mut world, entity, "Weaken");
    let held = Clamp {
        side: Side::Max,
        to: 40.0,
        by: Some(id("Most")),
    };
    let now = view(&world, entity).unwrap();
    assert_eq!(now.base(id("Health")), Some(100.0));
    assert_eq!(now.clamp(id("Health")), Some(held));
    assert_eq!(now.clamp(id("Most")), None);
    assert_eq!(now.clamp(id("Nothing")), None);
    drop(now);
    take_notes(&mut world);
    // The base value is above its bound, so the write brings it down first.
    hit(&mut world, entity, "Heal");
    let write = Write {
        attribute: id("Health"),
        from: 100.0,
        clamped_first: Some(held),
        changes: vec![(Operation::Add, 500.0)],
        clamped: Some(held),
        to: 40.0,
    };
    assert_eq!(writes(&mut world), [write]);
}

/// `min` wins, so it is the bound also when it lowers a value.
#[test]
fn a_clamp_between_crossed_bounds_is_the_minimum() {
    let held = Clamp {
        side: Side::Min,
        to: 10.0,
        by: None,
    };
    let (mut world, entity) = traced();
    let now = view(&world, entity).unwrap();
    assert_eq!(now.clamp(id("Crossed")), Some(held));
    drop(now);
    hit(&mut world, entity, "Odd");
    hit(&mut world, entity, "Odder");
    let clamps = writes(&mut world).into_iter();
    let clamps: Vec<_> = clamps.map(|w| (w.clamped_first, w.clamped)).collect();
    assert_eq!(clamps, [(Some(held), Some(held)), (None, Some(held))]);
}

/// The bound is infinite times zero.
#[test]
fn a_bound_without_a_number_is_still_named() {
    let (mut world, entity) = traced();
    hit(&mut world, entity, "Vast");
    hit(&mut world, entity, "Nil");
    let now = view(&world, entity).unwrap();
    assert!(now.current(id("Health")).unwrap().is_nan());
    let clamp = now.clamp(id("Health")).unwrap();
    assert_eq!((clamp.side, clamp.by), (Side::Max, Some(id("Most"))));
    assert!(clamp.to.is_nan());
    // Without a bound, there is none to name.
    assert_eq!(now.clamp(id("Most")), None);
}

#[test]
fn what_fails_leaves_no_note() {
    let (mut world, entity) = traced();
    let spec = EffectSpec::new(EffectId::of("Huge"));
    apply(&mut world, entity, spec).unwrap();
    take_notes(&mut world);
    // What was there before stays.
    hit(&mut world, entity, "Cost");
    let before = view(&world, entity).unwrap().base(id("Health"));
    assert_eq!(before, Some(100.0));
    hit(&mut world, entity, "Vast");
    apply(&mut world, entity, spec).unwrap_err();
    let notes = take_notes(&mut world);
    // An application and a write, then only an application.
    assert_eq!(notes.len(), 3, "{notes:?}");
    assert!(matches!(notes[2].what, Noted::Applied { .. }));
}

/// The applications of the notes so far.
fn applied(world: &mut World) -> Vec<(Entity, Handle, AppliedBy)> {
    let notes = take_notes(world).into_iter();
    let applied = notes.filter_map(|Note { target, what }| match what {
        Noted::Applied { handle, by } => Some((target, handle, by)),
        _ => None,
    });
    applied.collect()
}

#[test]
fn each_way_to_apply_is_noted() {
    let (mut world, entity) = traced();
    let call = |handle| (entity, handle, AppliedBy::Call);
    let merged = hit(&mut world, entity, "Merge");
    assert_eq!(hit(&mut world, entity, "Merge"), merged);
    assert_eq!(applied(&mut world), [call(merged), call(merged)]);

    let (first, second) = (
        hit(&mut world, entity, "Queue"),
        hit(&mut world, entity, "Queue"),
    );
    assert_eq!(applied(&mut world), [call(first), call(second)]);

    let fuse = hit(&mut world, entity, "Fuse");
    take_notes(&mut world);
    advance(&mut world, at(1.1)).unwrap();
    let notes = applied(&mut world);
    // The second one of the queue started, but it was applied before.
    assert_eq!(notes.len(), 1, "{notes:?}");
    let by = AppliedBy::Expiry {
        handle: fuse,
        effect: EffectId::of("Fuse"),
    };
    assert_eq!((notes[0].0, notes[0].2), (entity, by));
}

#[test]
fn an_ability_is_noted_before_what_it_applies() {
    let (mut world, owner) = traced();
    let target = spawn(&mut world);
    let reset = Note {
        target,
        what: Noted::Reset,
    };
    assert_eq!(take_notes(&mut world), [reset]);

    let ability = AbilityId::of("Bolt");
    let grant = activate_by_name(&mut world, owner, ability, Some(target)).unwrap();
    let notes = take_notes(&mut world);
    let by = AppliedBy::Ability {
        owner,
        grant,
        ability,
    };
    assert_eq!(notes[0].target, owner);
    assert_eq!(notes[0].what, Noted::Cast { grant, ability });
    assert!(matches!(notes[1].what, Noted::Applied { by: cost, .. } if cost == by));
    let Noted::Wrote {
        effect,
        level,
        write,
        ..
    } = &notes[2].what
    else {
        panic!("{notes:?}");
    };
    assert_eq!((*effect, *level), (EffectId::of("Cost"), NonZeroU32::MIN));
    assert_eq!((write.from, write.to), (25.0, 15.0));
    assert_eq!(notes.len(), 3);

    advance(&mut world, at(0.6)).unwrap();
    let notes = applied(&mut world);
    assert_eq!(notes.len(), 1);
    assert_eq!((notes[0].0, notes[0].2), (target, by));
}

#[test]
fn a_new_controller_and_a_save_document_are_noted() {
    let (mut world, entity) = traced();
    let document = capture(&mut world, entity, "walker").unwrap();
    take_notes(&mut world);
    let reset = Note {
        target: entity,
        what: Noted::Reset,
    };
    restore(&mut world, entity, "walker", &document).unwrap();
    assert_eq!(take_notes(&mut world), std::slice::from_ref(&reset));
    add_controller(&mut world, entity, ControllerId::of("Unit"), 7).unwrap();
    assert_eq!(take_notes(&mut world), [reset]);
}

#[test]
fn a_view_lists_the_modifiers_of_an_attribute() {
    let (mut world, entity) = traced();
    let level = NonZeroU32::new(2).unwrap();
    let spec = EffectSpec {
        effect: EffectId::of("Boost"),
        level,
    };
    let handle = apply(&mut world, entity, spec).unwrap().handle;
    // It is periodic, so it writes and modifies nothing.
    hit(&mut world, entity, "Burn");
    let view = view(&world, entity).unwrap();
    let modifiers: Vec<_> = view.modifiers(id("Health")).collect();
    let seen = modifiers.iter();
    let seen: Vec<_> = seen.map(|m| (m.operation, m.value, m.channel)).collect();
    assert_eq!(
        seen,
        [
            (Operation::Add, 50.0, None),
            (Operation::Multiply, 2.0, Some("Buff"))
        ]
    );
    for modifier in &modifiers {
        assert_eq!(modifier.priority, 3);
        assert_eq!(modifier.effect.handle, handle);
        assert_eq!(modifier.effect.level, level);
    }
    let energy: Vec<_> = view.modifiers(id("Energy")).map(|m| m.value).collect();
    assert_eq!(energy, [-4.0]);
    assert_eq!(view.modifiers(id("Most")).count(), 0);
    let content = content_of(&world);
    assert_eq!(content.effect(spec.effect).unwrap().name, "Boost");
}

#[test]
fn a_view_has_the_handles_of_effects_that_wait_too() {
    let (mut world, entity) = traced();
    hit(&mut world, entity, "Hit");
    let first = hit(&mut world, entity, "Queue");
    let second = hit(&mut world, entity, "Queue");
    let boost = hit(&mut world, entity, "Boost");
    let handles = |world: &World| view(world, entity).unwrap().handles().collect::<Vec<_>>();
    assert_eq!(handles(&world), [first, boost, second]);
    advance(&mut world, at(1.1)).unwrap();
    assert_eq!(handles(&world), [boost, second]);
}
