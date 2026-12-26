//! What the corpus of one controller can't show.

use kepler_ecs::{Entity, Error, Schedule, World};
use kepler_ugas::content::{
    AttributeDef, Bound, Content, ControllerDef, Duration, EffectDef, ExecutionPolicy, Magnitude,
    Modifier, Operation, Period, Tag,
};
use kepler_ugas::{
    AttributeId, ControllerId, EffectId, EffectSpec, Event, EventKind, Events, MissingContent,
    Rejected, TagId, Time, add_controller, advance, apply, check, install, remove, settle, tick,
    view,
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
    advance(&mut world, at(1.0));
    take(&world);

    settle(&mut world);
    let seen: Vec<_> = take(&world).iter().map(|e| (e.target, e.kind)).collect();
    assert_eq!(
        seen,
        [
            (second, EventKind::Executed),
            (first, EventKind::Executed),
            (second, EventKind::Expired),
        ]
    );
    assert!(!remove(&mut world, second, buff));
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
    assert!(remove(&mut world, entity, handle));
    schedule.tick(&mut world).unwrap();
    assert_eq!(health(&world, entity), 100.0);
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
    advance(&mut world, at(2.0));
    advance(&mut world, at(1.0));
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
    advance(&mut world, at(5.0));
    assert!(take(&world).is_empty());
    assert!(view(&world, entity).is_none());
    assert!(!remove(&mut world, entity, handle));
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
        remove(world, entity, handles[1]);
        advance(world, at(3.0));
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
