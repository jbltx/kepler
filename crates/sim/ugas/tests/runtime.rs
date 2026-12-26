//! What the corpus of one controller can't show.

use kepler_ecs::{Entity, Error, Schedule, World};
use kepler_ugas::content::{
    AttributeDef, Bound, Content, ControllerDef, Duration, EffectDef, ExecutionPolicy, Magnitude,
    Modifier, Operation, Period, Tag,
};
use kepler_ugas::{
    AttributeId, ControllerId, EffectId, EffectSpec, Event, EventKind, Events, MissingContent,
    Overflow, Rejected, TagId, Time, add_controller, advance, apply, check, install, remove,
    settle, tick, view,
};
use std::num::NonZeroU32;
use std::sync::Arc;

const HERO: &str = "GC_Hero";
const HEALTH: &str = "Health";

fn add(magnitude: f64) -> Modifier {
    Modifier {
        attribute: AttributeId::of(HEALTH),
        operation: Operation::Add,
        magnitude: Magnitude::Value(magnitude),
        channel: None,
    }
}

fn lasting(name: &str, seconds: f64) -> EffectDef {
    EffectDef {
        name: name.into(),
        duration: Duration::HasDuration(Magnitude::Value(seconds)),
        ..EffectDef::default()
    }
}

fn burn(name: &str, seconds: f64, period: f64) -> EffectDef {
    EffectDef {
        period: Some(Period {
            seconds: period,
            execute_on_application: false,
        }),
        modifiers: vec![add(-1.0)],
        ..lasting(name, seconds)
    }
}

fn hero(max: Option<Bound>) -> ControllerDef {
    ControllerDef {
        name: HERO.into(),
        attributes: vec![AttributeDef {
            name: HEALTH.into(),
            base: 100.0,
            min: None,
            max,
        }],
        owned_tags: vec![Tag::new("Team.Red")],
    }
}

fn world(effects: Vec<EffectDef>) -> World {
    let content = Content::new(effects, vec![hero(None)]).unwrap();
    let mut world = World::new();
    install(&mut world, Arc::new(content));
    world
}

fn spawn(world: &mut World) -> Entity {
    let entity = world.spawn();
    add_controller(world, entity, ControllerId::of(HERO)).unwrap();
    entity
}

fn spec(name: &str) -> EffectSpec {
    EffectSpec::new(EffectId::of(name))
}

fn at(seconds: f64) -> Time {
    Time::from_seconds(seconds).unwrap()
}

fn health(world: &World, entity: Entity) -> f64 {
    let view = view(world, entity).unwrap();
    view.current(AttributeId::of(HEALTH)).unwrap()
}

fn take(world: &World) -> Vec<Event> {
    world.resource_mut::<Events>().take()
}

fn schedule() -> Schedule {
    let mut schedule = Schedule::new();
    schedule.add("ugas", tick);
    schedule
}

#[test]
fn controllers_share_one_order_of_events() {
    let mut world = world(vec![lasting("Buff", 1.0), burn("Burn", 2.0, 0.5)]);
    let (first, second) = (spawn(&mut world), spawn(&mut world));
    // Active in the other order than the entities, and the expiry before the execution.
    let buff = apply(&mut world, second, spec("Buff")).unwrap().handle;
    apply(&mut world, second, spec("Burn")).unwrap();
    apply(&mut world, first, spec("Burn")).unwrap();
    advance(&mut world, at(1.0)).unwrap();
    take(&world);

    settle(&mut world).unwrap();
    let seen: Vec<_> = take(&world).iter().map(|e| (e.target, e.kind)).collect();
    assert_eq!(
        seen,
        [
            (second, EventKind::Executed),
            (first, EventKind::Executed),
            (second, EventKind::Expired),
        ]
    );
    assert!(!remove(&mut world, second, buff).unwrap());
}

#[test]
fn a_call_at_an_instant_comes_before_what_is_due() {
    let mut world = world(vec![burn("Burn", 2.0, 1.0)]);
    let entity = spawn(&mut world);
    let handle = apply(&mut world, entity, spec("Burn")).unwrap().handle;
    let schedule = schedule();
    for _ in 0..60 {
        schedule.tick(&mut world).unwrap();
    }
    // The clock is at 1 s, and the execution due there waits for this tick's calls.
    assert_eq!(health(&world, entity), 100.0);
    assert!(remove(&mut world, entity, handle).unwrap());
    schedule.tick(&mut world).unwrap();
    assert_eq!(health(&world, entity), 100.0);
}

/// These lengths are half units, which `f64` can't hold exactly: UGAS §9.3 rule 7. In the last case
/// `f64` seconds are coarser than a unit.
#[test]
fn an_execution_due_at_the_expiry_happens() {
    for (period, count, duration) in [
        (1.0 / 2048.0, 1, 1.0 / 2048.0),
        (3.0 / 2048.0, 5, 15.0 / 2048.0),
        (0.295_685_018_75, 3, 0.887_055_056_25),
        (40_453.6, 2325, 94_054_620.0),
        (78_747.4, 8249, 649_587_302.6),
    ] {
        let mut world = world(vec![
            burn("Burn", duration, period),
            lasting("Buff", period),
        ]);
        let entity = spawn(&mut world);
        apply(&mut world, entity, spec("Buff")).unwrap();
        apply(&mut world, entity, spec("Burn")).unwrap();
        advance(&mut world, at(duration + 1.0)).unwrap();
        let events = take(&world);
        let first = events.iter().find(|e| e.kind == EventKind::Executed);
        let buff = events.iter().find(|e| e.kind == EventKind::Expired);
        assert_eq!(first.unwrap().at, buff.unwrap().at, "{period}");
        let burn = EffectId::of("Burn");
        let ends: Vec<_> = events.iter().rev().filter(|e| e.effect == burn).collect();
        assert_eq!(ends[0].kind, EventKind::Expired);
        assert_eq!(ends[1].kind, EventKind::Executed);
        assert_eq!(ends[0].at, ends[1].at);
        assert_eq!(health(&world, entity), 100.0 - f64::from(count), "{period}");
    }
}

/// The end is then the sum of two rounded lengths, and the execution is rounded once.
#[test]
fn an_execution_due_at_the_end_of_a_merge_happens() {
    let mut late = 0;
    for n in 1..200 {
        let period = 1.0 + f64::from(n) / 700.0;
        let merging = EffectDef {
            execution_policy: ExecutionPolicy::RunInMerge,
            ..burn("Burn", period, period)
        };
        let mut world = world(vec![merging]);
        let entity = spawn(&mut world);
        apply(&mut world, entity, spec("Burn")).unwrap();
        advance(&mut world, at(period)).unwrap();
        apply(&mut world, entity, spec("Burn")).unwrap();
        late += u32::from(at(period).after(at(period)) < at(2.0 * period));
        advance(&mut world, at(10.0)).unwrap();
        assert_eq!(health(&world, entity), 98.0, "{period}");
    }
    assert!(late > 0);
}

#[test]
fn the_events_of_one_tick_stay_until_the_next() {
    let mut world = world(vec![lasting("Buff", 1.0)]);
    let entity = spawn(&mut world);
    let schedule = schedule();
    schedule.tick(&mut world).unwrap();
    apply(&mut world, entity, spec("Buff")).unwrap();
    schedule.tick(&mut world).unwrap();
    assert_eq!(world.resource::<Events>().as_slice().len(), 1);
    schedule.tick(&mut world).unwrap();
    assert!(world.resource::<Events>().as_slice().is_empty());
}

#[test]
fn time_never_goes_back() {
    let mut world = world(vec![lasting("Buff", 1.0)]);
    let entity = spawn(&mut world);
    advance(&mut world, at(2.0)).unwrap();
    advance(&mut world, at(1.0)).unwrap();
    apply(&mut world, entity, spec("Buff")).unwrap();
    assert_eq!(take(&world)[0].at, at(2.0));
}

#[test]
fn a_merge_takes_the_latest_level() {
    let shown = EffectDef {
        execution_policy: ExecutionPolicy::RunInMerge,
        cues: vec![Tag::new("Cue.Shield")],
        ..lasting("Shield", 1.0)
    };
    let mut world = world(vec![shown]);
    let entity = spawn(&mut world);
    let level = NonZeroU32::new(3).unwrap();
    let first = apply(&mut world, entity, spec("Shield")).unwrap();
    let merged = EffectSpec {
        level,
        ..spec("Shield")
    };
    let second = apply(&mut world, entity, merged).unwrap();
    assert_eq!(first.handle, second.handle);
    assert_eq!(view(&world, entity).unwrap().active_cues()[0].level, level);
}

/// UGAS §5.2: a write clamps a bound before the attribute that it bounds, whatever comes first in
/// the effect.
#[test]
fn a_write_clamps_bounds_first() {
    let on = |attribute: &str, magnitude: f64| Modifier {
        attribute: AttributeId::of(attribute),
        ..add(magnitude)
    };
    let max = AttributeDef {
        name: "MaxHealth".into(),
        base: 100.0,
        min: None,
        max: Some(Bound::Value(100.0)),
    };
    let mut hero = hero(Some(Bound::Attribute(AttributeId::of("MaxHealth"))));
    hero.attributes.push(max);
    let effects = vec![
        EffectDef {
            modifiers: vec![on("MaxHealth", -30.0)],
            ..lasting("Curse", 9.0)
        },
        EffectDef {
            duration: Duration::Instant,
            modifiers: vec![on(HEALTH, 50.0), on("MaxHealth", 50.0)],
            ..lasting("Feast", 1.0)
        },
    ];
    let mut world = World::new();
    install(
        &mut world,
        Arc::new(Content::new(effects, vec![hero]).unwrap()),
    );
    let entity = spawn(&mut world);
    apply(&mut world, entity, spec("Curse")).unwrap();
    apply(&mut world, entity, spec("Feast")).unwrap();
    // MaxHealth is written as 150 and clamped to 100, so it reads 70. Unclamped it would read 100.
    let base = view(&world, entity).unwrap().base(AttributeId::of(HEALTH));
    assert_eq!(base, Some(70.0));
}

#[test]
fn a_failed_application_changes_nothing() {
    let broken = Modifier {
        magnitude: Magnitude::Unresolved("Lost".into()),
        ..add(0.0)
    };
    let mut world = world(vec![
        EffectDef {
            name: "Lost".into(),
            modifiers: vec![add(-10.0), broken],
            ..EffectDef::default()
        },
        EffectDef {
            duration: Duration::HasDuration(Magnitude::Unresolved("Lost".into())),
            ..lasting("LostLength", 1.0)
        },
        EffectDef {
            required_tags: vec![TagId::of("Team.Blue")],
            ..lasting("Needs", 1.0)
        },
        EffectDef {
            blocked_tags: vec![TagId::of("Team")],
            ..lasting("Blocked", 1.0)
        },
        EffectDef {
            max_instances: Some(1),
            ..lasting("Once", 1.0)
        },
    ]);
    let entity = spawn(&mut world);
    let bare = world.spawn();
    apply(&mut world, entity, spec("Once")).unwrap();
    let before = world.hash().unwrap();
    for (name, why) in [
        ("Lost", Rejected::Magnitude),
        ("LostLength", Rejected::Magnitude),
        ("Needs", Rejected::MissingTag),
        ("Blocked", Rejected::BlockedTag),
        ("Once", Rejected::AtCap),
        ("Nothing", Rejected::UnknownEffect),
    ] {
        assert_eq!(apply(&mut world, entity, spec(name)), Err(why), "{name}");
    }
    assert_eq!(
        apply(&mut world, bare, spec("Once")),
        Err(Rejected::NoController)
    );
    assert_eq!(world.hash().unwrap(), before);
}

#[test]
fn effects_go_away_with_their_entity() {
    let mut world = world(vec![burn("Burn", 2.0, 0.5)]);
    let entity = spawn(&mut world);
    let handle = apply(&mut world, entity, spec("Burn")).unwrap().handle;
    world.despawn(entity);
    take(&world);
    advance(&mut world, at(5.0)).unwrap();
    assert!(take(&world).is_empty());
    assert!(view(&world, entity).is_none());
    assert!(!remove(&mut world, entity, handle).unwrap());
    assert_eq!(
        apply(&mut world, entity, spec("Burn")),
        Err(Rejected::NoController)
    );
}

#[test]
fn a_waiting_effect_is_saved_with_its_place() {
    let queued = |name: &str, seconds: f64| EffectDef {
        execution_policy: ExecutionPolicy::RunInSequence,
        ..lasting(name, seconds)
    };
    let mut one = world(vec![queued("Stun", 1.0)]);
    let entity = spawn(&mut one);
    let handles = [(); 3].map(|()| apply(&mut one, entity, spec("Stun")).unwrap().handle);
    let mut other = world(vec![queued("Stun", 1.0)]);
    other.load(&one.save().unwrap()).unwrap();
    for world in [&mut one, &mut other] {
        take(world);
        remove(world, entity, handles[1]).unwrap();
        advance(world, at(3.0)).unwrap();
        let seen: Vec<_> = take(world).iter().map(|e| (e.at, e.handle)).collect();
        assert_eq!(
            seen,
            [
                (at(0.0), handles[1]),
                (at(1.0), handles[0]),
                (at(1.0), handles[2]),
                (at(2.0), handles[2]),
            ]
        );
    }
    assert_eq!(one.hash(), other.hash());
}

#[test]
fn content_is_not_state_but_state_needs_it() {
    let mut full = world(vec![lasting("Buff", 1.0)]);
    let entity = spawn(&mut full);
    let mut more = world(vec![lasting("Buff", 1.0), lasting("New", 1.0)]);
    spawn(&mut more);
    assert_eq!(full.hash(), more.hash());

    apply(&mut full, entity, spec("Buff")).unwrap();
    let save = full.save().unwrap();
    assert_eq!(check(&full), Ok(()));
    let mut empty = world(vec![]);
    empty.load(&save).unwrap();
    let buff = EffectId::of("Buff");
    assert_eq!(check(&empty), Err(MissingContent::Effect(buff)));
    let mut nobody = World::new();
    install(&mut nobody, Arc::new(Content::default()));
    nobody.load(&save).unwrap();
    let hero = ControllerId::of(HERO);
    assert_eq!(check(&nobody), Err(MissingContent::Controller(hero)));
}

#[test]
fn a_value_that_grows_past_f64_names_the_system() {
    let mut world = world(vec![EffectDef {
        modifiers: vec![add(f64::MAX)],
        ..burn("Burn", 2.0, 0.01)
    }]);
    let entity = spawn(&mut world);
    apply(&mut world, entity, spec("Burn")).unwrap();
    let schedule = schedule();
    let error = (0..5).find_map(|_| schedule.tick(&mut world).err());
    let Some(Error::NonFinite { system, part }) = error else {
        panic!("{error:?}");
    };
    assert_eq!(
        (system.as_str(), part.as_str()),
        ("ugas", "ugas.controller")
    );
}

fn change(operation: Operation, magnitude: f64) -> Modifier {
    Modifier {
        operation,
        ..add(magnitude)
    }
}

fn instant(name: &str, modifiers: Vec<Modifier>) -> EffectDef {
    EffectDef {
        name: name.into(),
        modifiers,
        ..EffectDef::default()
    }
}

#[test]
fn an_application_without_a_finite_result_changes_nothing() {
    let double = || change(Operation::Multiply, 2.0);
    let largest = || change(Operation::Override, f64::MAX);
    let queued = |name: &str, modifiers| EffectDef {
        execution_policy: ExecutionPolicy::RunInSequence,
        period: Some(Period {
            seconds: 1.0,
            execute_on_application: true,
        }),
        modifiers,
        ..lasting(name, 1.0)
    };
    let effects = vec![
        instant(
            "NaN",
            vec![largest(), double(), change(Operation::Multiply, 0.0)],
        ),
        instant("Infinity", vec![largest(), double()]),
        instant(
            "Lost",
            vec![largest(), double(), change(Operation::Multiply, 0.25)],
        ),
        queued("Start", vec![largest(), add(f64::MAX)]),
    ];
    let mut world = world(effects);
    let entity = spawn(&mut world);
    let before = world.hash().unwrap();
    for name in ["NaN", "Infinity", "Lost", "Start"] {
        let overflow = Overflow {
            target: entity,
            effect: EffectId::of(name),
            attribute: AttributeId::of(HEALTH),
        };
        assert_eq!(
            apply(&mut world, entity, spec(name)),
            Err(Rejected::Overflow(overflow)),
            "{name}"
        );
        assert_eq!(world.hash().unwrap(), before, "{name}");
    }
}

/// UGAS §5.2 clamps only after the last operation, so the bound decides here.
#[test]
fn a_result_beyond_f64_is_clamped_but_not_used() {
    let huge = instant("Huge", vec![change(Operation::Multiply, f64::MAX)]);
    // A small number, but an infinity in between would make it 150.
    let lost = instant(
        "Lost",
        vec![
            change(Operation::Multiply, f64::MAX),
            change(Operation::Multiply, 1e-310),
        ],
    );
    let hero = hero(Some(Bound::Value(150.0)));
    let mut world = World::new();
    let content = Content::new(vec![huge, lost], vec![hero]).unwrap();
    install(&mut world, Arc::new(content));
    let entity = spawn(&mut world);
    apply(&mut world, entity, spec("Huge")).unwrap();
    assert_eq!(health(&world, entity), 150.0);
    assert!(matches!(
        apply(&mut world, entity, spec("Lost")),
        Err(Rejected::Overflow(_))
    ));
}

/// Each attribute has the one before it as both bounds, so all of them follow the first. To evaluate
/// a bound anew for each use would take 2^3000 steps, and a call per link would need a deep stack.
#[test]
fn a_long_chain_of_bounds_is_read_once() {
    const LAST: usize = 3000;
    let id = |i: usize| AttributeId::of(&format!("Link{i}"));
    let link = |i: usize| {
        let bound = (i > 0).then(|| Bound::Attribute(id(i - 1)));
        AttributeDef {
            name: format!("Link{i}"),
            base: i as f64,
            min: bound,
            max: bound,
        }
    };
    let on = |i: usize, magnitude: f64| Modifier {
        attribute: id(i),
        ..add(magnitude)
    };
    let mut hero = hero(None);
    hero.attributes.extend((0..=LAST).map(link));
    let effects = vec![
        EffectDef {
            modifiers: vec![on(0, 7.0)],
            ..lasting("Buff", 9.0)
        },
        instant("Hit", vec![on(LAST, 1.0), on(0, 5.0), on(LAST / 2, 1.0)]),
    ];
    let mut world = World::new();
    let content = Content::new(effects, vec![hero]).unwrap();
    install(&mut world, Arc::new(content));
    let entity = spawn(&mut world);
    let current = |world: &World, i| view(world, entity).unwrap().current(id(i)).unwrap();

    assert_eq!(current(&world, LAST), 0.0);
    apply(&mut world, entity, spec("Buff")).unwrap();
    assert_eq!(current(&world, LAST), 7.0);
    apply(&mut world, entity, spec("Hit")).unwrap();
    for i in [0, 1, LAST / 2, LAST] {
        assert_eq!(current(&world, i), 12.0);
    }
    // The write clamped them to what the first one is after it.
    let view = view(&world, entity).unwrap();
    assert_eq!(view.base(id(0)), Some(5.0));
    assert_eq!(view.base(id(LAST / 2)), Some(12.0));
    assert_eq!(view.base(id(LAST)), Some(12.0));
}

#[test]
fn a_bound_that_is_nan_stops_a_write() {
    let max = AttributeId::of("MaxHealth");
    let on_max = |operation, magnitude| Modifier {
        attribute: max,
        ..change(operation, magnitude)
    };
    let mut hero = hero(Some(Bound::Attribute(max)));
    hero.attributes.push(AttributeDef {
        name: "MaxHealth".into(),
        base: f64::MAX,
        min: None,
        max: None,
    });
    let curse = EffectDef {
        modifiers: vec![
            on_max(Operation::Add, f64::MAX),
            on_max(Operation::Multiply, 0.0),
        ],
        ..lasting("Curse", 1.0)
    };
    let mut world = World::new();
    let content = Content::new(vec![curse, instant("Heal", vec![add(1.0)])], vec![hero]).unwrap();
    install(&mut world, Arc::new(content));
    let entity = spawn(&mut world);
    apply(&mut world, entity, spec("Curse")).unwrap();
    let before = world.hash().unwrap();
    assert!(matches!(
        apply(&mut world, entity, spec("Heal")),
        Err(Rejected::Overflow(_))
    ));
    assert_eq!(world.hash().unwrap(), before);
}

/// An effect that waits runs its first execution when the one before it ends.
#[test]
fn an_end_whose_successor_fails_changes_nothing() {
    let queued = EffectDef {
        execution_policy: ExecutionPolicy::RunInSequence,
        period: Some(Period {
            seconds: 5.0,
            execute_on_application: true,
        }),
        modifiers: vec![add(f64::MAX)],
        cues: vec![Tag::new("Cue.Surge")],
        ..lasting("Surge", 1.0)
    };
    let mut world = world(vec![queued]);
    let entity = spawn(&mut world);
    let first = apply(&mut world, entity, spec("Surge")).unwrap().handle;
    apply(&mut world, entity, spec("Surge")).unwrap();

    let before = world.hash().unwrap();
    let overflow = remove(&mut world, entity, first).unwrap_err();
    assert_eq!(overflow.effect, EffectId::of("Surge"));
    assert_eq!(world.hash().unwrap(), before);
    assert_eq!(advance(&mut world, at(2.0)), Err(overflow));
    assert_eq!(world.hash().unwrap(), before);

    let schedule = schedule();
    let error = (0..70).find_map(|_| schedule.tick(&mut world).err());
    let Some(Error::NonFinite { system, .. }) = error else {
        panic!("{error:?}");
    };
    assert_eq!(system, "ugas");
}

#[test]
fn nothing_is_due_when_the_clock_stops() {
    let endless = EffectDef {
        duration: Duration::Infinite,
        ..burn("Endless", 1.0, 1e300)
    };
    let mut world = world(vec![endless, burn("Long", 1e300, 1e300)]);
    let entity = spawn(&mut world);
    apply(&mut world, entity, spec("Endless")).unwrap();
    apply(&mut world, entity, spec("Long")).unwrap();
    advance(&mut world, at(1e300)).unwrap();
    take(&world);
    settle(&mut world).unwrap();
    assert!(take(&world).is_empty());
}

#[test]
fn a_handle_of_a_replaced_controller_names_nothing() {
    let mut world = world(vec![lasting("Buff", 1.0)]);
    let entity = spawn(&mut world);
    let old = apply(&mut world, entity, spec("Buff")).unwrap().handle;
    add_controller(&mut world, entity, ControllerId::of(HERO)).unwrap();
    let new = apply(&mut world, entity, spec("Buff")).unwrap().handle;
    assert!(!remove(&mut world, entity, old).unwrap());
    assert!(remove(&mut world, entity, new).unwrap());
}

#[test]
fn content_that_cannot_work_is_refused() {
    let instant = |effect: EffectDef| EffectDef {
        duration: Duration::Instant,
        ..effect
    };
    for effects in [
        vec![lasting("A", 1.0), lasting("A", 2.0)],
        vec![lasting("A", 0.0)],
        vec![lasting("A", f64::INFINITY)],
        vec![burn("A", 1.0, 0.0)],
        vec![burn("A", 1.0, 1e-5)],
        vec![burn("A", 1.0, f64::NAN)],
        vec![instant(burn("A", 1.0, 1.0))],
        vec![instant(EffectDef {
            granted_tags: vec![Tag::new("State")],
            ..lasting("A", 1.0)
        })],
        vec![EffectDef {
            max_instances: Some(0),
            ..lasting("A", 1.0)
        }],
        vec![EffectDef {
            modifiers: vec![add(f64::NAN)],
            ..lasting("A", 1.0)
        }],
    ] {
        let error = Content::new(effects.clone(), vec![]).unwrap_err();
        assert_eq!(error.name, "A", "{effects:?}");
    }

    let to = |name: &str| Some(Bound::Attribute(AttributeId::of(name)));
    let mut twice = hero(None);
    twice.attributes.extend(hero(None).attributes);
    let mut circle = hero(to("MaxHealth"));
    circle.attributes.push(AttributeDef {
        name: "MaxHealth".into(),
        base: 1.0,
        min: to(HEALTH),
        max: None,
    });
    let mut endless = hero(None);
    endless.attributes[0].base = f64::INFINITY;
    for controllers in [
        vec![hero(None), hero(None)],
        vec![hero(to(HEALTH))],
        vec![hero(to("Nothing"))],
        vec![hero(Some(Bound::Value(f64::NAN)))],
        vec![twice],
        vec![circle],
        vec![endless],
    ] {
        let error = Content::new(vec![], controllers.clone()).unwrap_err();
        assert_eq!(error.name, HERO, "{controllers:?}");
    }
}
