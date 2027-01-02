//! What the corpus of one controller can't show.

use kepler_ecs::{Entity, Error, Schedule, World};
use kepler_math::Pcg32;
use kepler_ugas::content::{
    AbilityDef, AbilityGrant, AttributeDef, AttributeSet, Bound, Calculation, Change, Content,
    ControllerDef, CurveDef, Definitions, Duration, EffectDef, ExecutionPolicy, InvalidContent,
    Magnitude, Modifier, Operation, OverflowPolicy, Period, Tag,
};
use kepler_ugas::{
    AbilityId, ActiveEffect, AttributeId, ControllerId, CurveId, EffectId, EffectSpec, Event,
    EventKind, Events, MissingContent, Overflow, Rejected, TagId, Time, Unfit, add_controller,
    advance, apply, check, grant, install, remove, settle, tick, ungrant, view,
};
use std::num::NonZeroU32;
use std::sync::Arc;

const WALKER: &str = "GC_Walker";
const HEALTH: &str = "Health";
const SEED: u64 = 42;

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

fn walker(max: Option<Bound>) -> ControllerDef {
    ControllerDef {
        name: WALKER.into(),
        attribute_sets: vec![AttributeSet {
            name: "Vitals".into(),
            attributes: vec![AttributeDef {
                name: HEALTH.into(),
                base: 100.0,
                min: None,
                max,
            }],
        }],
        abilities: vec![],
        owned_tags: vec![Tag::new("Team.Red")],
        team: None,
    }
}

fn strike() -> AbilityDef {
    AbilityDef {
        name: "Strike".into(),
        ..AbilityDef::default()
    }
}

fn content(
    effects: Vec<EffectDef>,
    controllers: Vec<ControllerDef>,
) -> Result<Content, InvalidContent> {
    Content::new(Definitions {
        effects,
        controllers,
        abilities: vec![strike()],
        ..Definitions::default()
    })
}

fn world(effects: Vec<EffectDef>) -> World {
    let content = content(effects, vec![walker(None)]).unwrap();
    let mut world = World::new();
    install(&mut world, Arc::new(content));
    world
}

fn by_level(curve: &str, factor: f64) -> Magnitude {
    Magnitude::Curve {
        curve: CurveId::of(curve),
        factor,
    }
}

fn curve(name: &str, points: &[(f64, f64)]) -> CurveDef {
    CurveDef {
        name: name.into(),
        points: points.to_vec(),
    }
}

fn spawn(world: &mut World) -> Entity {
    let entity = world.spawn();
    add_controller(world, entity, ControllerId::of(WALKER), SEED).unwrap();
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

/// Each tick runs up to its end. The 61st one ends after 1 s, so the execution there is done.
#[test]
fn a_tick_runs_until_it_ends() {
    let mut world = world(vec![burn("Burn", 2.0, 1.0)]);
    let entity = spawn(&mut world);
    apply(&mut world, entity, spec("Burn")).unwrap();
    let schedule = schedule();
    for _ in 0..60 {
        schedule.tick(&mut world).unwrap();
    }
    assert_eq!(health(&world, entity), 100.0);
    schedule.tick(&mut world).unwrap();
    assert_eq!(health(&world, entity), 99.0);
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

#[test]
fn a_handle_is_a_number_from_one_that_each_entity_counts() {
    let mut world = world(vec![lasting("Buff", 2.0)]);
    let [first, second] = [spawn(&mut world), spawn(&mut world)];
    let mut bits = |entity| {
        let handle = apply(&mut world, entity, spec("Buff")).unwrap().handle;
        handle.to_bits()
    };
    assert_eq!([bits(first), bits(first), bits(second)], [1, 2, 1]);
}

#[test]
fn a_view_lists_attributes_and_active_effects() {
    let queued = EffectDef {
        execution_policy: ExecutionPolicy::RunInSequence,
        ..lasting("Queued", 2.0)
    };
    let endless = EffectDef {
        duration: Duration::Infinite,
        ..lasting("Endless", 1.0)
    };
    let mut world = world(vec![queued, endless]);
    let entity = spawn(&mut world);
    let level = NonZeroU32::new(3).unwrap();
    let mut handle = |name, level| {
        let spec = EffectSpec {
            level,
            ..spec(name)
        };
        apply(&mut world, entity, spec).unwrap().handle
    };
    let first = handle("Queued", level);
    handle("Queued", level);
    let last = handle("Endless", NonZeroU32::MIN);

    let view = view(&world, entity).unwrap();
    let waiting: Vec<_> = view.waiting().collect();
    assert_eq!(
        waiting,
        [(view.handles().nth(2).unwrap(), EffectId::of("Queued"))]
    );
    assert!(view.attributes().any(|name| name == "Health"));
    assert!(
        view.attributes()
            .all(|a| view.base(AttributeId::of(a)).is_some())
    );
    assert_eq!(
        view.effects().collect::<Vec<_>>(),
        [
            ActiveEffect {
                handle: first,
                effect: EffectId::of("Queued"),
                level,
                end: Some(at(2.0)),
                instigator: Some(entity),
                ability: None,
                start: Time::ZERO,
                age: Time::ZERO,
                executions: 0,
            },
            ActiveEffect {
                handle: last,
                effect: EffectId::of("Endless"),
                level: NonZeroU32::MIN,
                end: None,
                instigator: Some(entity),
                ability: None,
                start: Time::ZERO,
                age: Time::ZERO,
                executions: 0,
            },
        ]
    );
}

#[test]
fn content_knows_each_tag_that_a_controller_can_have_and_its_parents() {
    let effect = EffectDef {
        granted_tags: vec![Tag::new("State.Burning")],
        ..lasting("Burn", 1.0)
    };
    let described = EffectDef {
        effect_tags: vec![Tag::new("Effect.Fire")],
        ..lasting("Glow", 1.0)
    };
    let ability = AbilityDef {
        name: "Guard".into(),
        owned_tags: vec![Tag::new("State.Guarding")],
        ..AbilityDef::default()
    };
    let owner = ControllerDef {
        name: "Thing".into(),
        owned_tags: vec![Tag::new("Team.Red")],
        ..ControllerDef::default()
    };
    let content = Content::new(Definitions {
        effects: vec![effect, described],
        controllers: vec![owner],
        abilities: vec![ability],
        ..Definitions::default()
    })
    .unwrap();
    for known in [
        "Team.Red",
        "Team",
        "State.Burning",
        "State",
        "State.Guarding",
    ] {
        assert!(content.knows_tag(TagId::of(known)), "{known}");
    }
    for unknown in ["Team.Blue", "State.Burning.Hot", "Effect.Fire", "Burning"] {
        assert!(!content.knows_tag(TagId::of(unknown)), "{unknown}");
    }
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
    let mut walker = walker(Some(Bound::Attribute(AttributeId::of("MaxHealth"))));
    walker.attribute_sets[0].attributes.push(max);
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
        Arc::new(content(effects, vec![walker]).unwrap()),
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
    let unresolved = by_level("Lost", 1.0);
    let broken = Modifier {
        magnitude: unresolved,
        ..add(0.0)
    };
    let mut world = world(vec![
        EffectDef {
            name: "Lost".into(),
            modifiers: vec![add(-10.0), broken],
            ..EffectDef::default()
        },
        EffectDef {
            duration: Duration::HasDuration(unresolved),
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
    assert_eq!(check(&full, None), Ok(()));
    let mut empty = world(vec![]);
    empty.load(&save).unwrap();
    let buff = EffectId::of("Buff");
    assert_eq!(
        check(&empty, None),
        Err(Unfit::Missing(MissingContent::Effect(buff)))
    );
    let mut nobody = World::new();
    install(&mut nobody, Arc::new(Content::default()));
    nobody.load(&save).unwrap();
    let walker = ControllerId::of(WALKER);
    assert_eq!(
        check(&nobody, None),
        Err(Unfit::Missing(MissingContent::Controller(walker)))
    );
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
    let walker = walker(Some(Bound::Value(150.0)));
    let mut world = World::new();
    let content = content(vec![huge, lost], vec![walker]).unwrap();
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
    let mut walker = walker(None);
    walker.attribute_sets[0]
        .attributes
        .extend((0..=LAST).map(link));
    let effects = vec![
        EffectDef {
            modifiers: vec![on(0, 7.0)],
            ..lasting("Buff", 9.0)
        },
        instant("Hit", vec![on(LAST, 1.0), on(0, 5.0), on(LAST / 2, 1.0)]),
    ];
    let mut world = World::new();
    let content = content(effects, vec![walker]).unwrap();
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
    let mut walker = walker(Some(Bound::Attribute(max)));
    walker.attribute_sets[0].attributes.push(AttributeDef {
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
    let content = content(vec![curse, instant("Heal", vec![add(1.0)])], vec![walker]).unwrap();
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
    add_controller(&mut world, entity, ControllerId::of(WALKER), SEED).unwrap();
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
        vec![burn("A", 1.0, f64::NAN)],
        vec![instant(burn("A", 1.0, 1.0))],
        vec![instant(EffectDef {
            granted_tags: vec![Tag::new("State")],
            ..lasting("A", 1.0)
        })],
        vec![instant(EffectDef {
            granted_abilities: vec![AbilityGrant::new(AbilityId::of("Strike"))],
            ..lasting("A", 1.0)
        })],
        vec![EffectDef {
            duration: Duration::Infinite,
            expiration_effects: vec![EffectId::of("A")],
            ..lasting("A", 1.0)
        }],
        vec![EffectDef {
            duration: Duration::HasDuration(by_level("Curve", f64::NAN)),
            ..lasting("A", 1.0)
        }],
        vec![EffectDef {
            max_instances: Some(0),
            ..lasting("A", 1.0)
        }],
        vec![EffectDef {
            modifiers: vec![add(f64::NAN)],
            ..lasting("A", 1.0)
        }],
    ] {
        let error = content(effects.clone(), vec![]).unwrap_err();
        assert_eq!(error.name, "A", "{effects:?}");
    }

    let to = |name: &str| Some(Bound::Attribute(AttributeId::of(name)));
    let mut twice = walker(None);
    twice.attribute_sets[0]
        .attributes
        .extend(walker(None).attribute_sets.remove(0).attributes);
    let mut circle = walker(to("MaxHealth"));
    circle.attribute_sets[0].attributes.push(AttributeDef {
        name: "MaxHealth".into(),
        base: 1.0,
        min: to(HEALTH),
        max: None,
    });
    let mut endless = walker(None);
    endless.attribute_sets[0].attributes[0].base = f64::INFINITY;
    for controllers in [
        vec![walker(None), walker(None)],
        vec![walker(to(HEALTH))],
        vec![walker(to("Nothing"))],
        vec![walker(Some(Bound::Value(f64::NAN)))],
        vec![twice],
        vec![circle],
        vec![endless],
    ] {
        let error = content(vec![], controllers.clone()).unwrap_err();
        assert_eq!(error.name, WALKER, "{controllers:?}");
    }
}

/// Takes 1 to 6 health.
#[derive(Debug)]
struct Roll;

impl Calculation for Roll {
    fn execute(&self, random: &mut Pcg32) -> Vec<Change> {
        vec![Change {
            attribute: AttributeId::of(HEALTH),
            operation: Operation::Add,
            magnitude: -f64::from(random.next_int(1, 7).unwrap()),
        }]
    }
}

fn rolls(effect: EffectDef) -> EffectDef {
    EffectDef {
        calculations: vec![Arc::new(Roll)],
        ..effect
    }
}

/// UGAS §9.5 rule 3: the stream of the application is drawn before the tests, whatever they say.
#[test]
fn a_failed_application_that_draws_changes_only_the_stream() {
    let strike = AbilityGrant::new(AbilityId::of("Strike"));
    let effects = vec![
        lasting("Other", 9.0),
        rolls(EffectDef {
            blocked_tags: vec![TagId::of("Team")],
            ..lasting("Blocked", 1.0)
        }),
        rolls(EffectDef {
            modifiers: vec![Modifier {
                magnitude: by_level("Lost", 1.0),
                ..add(0.0)
            }],
            ..lasting("Lost", 1.0)
        }),
        // It fails after it became active and granted its ability.
        rolls(EffectDef {
            modifiers: vec![change(Operation::Override, f64::MAX), add(f64::MAX)],
            period: Some(Period {
                seconds: 1.0,
                execute_on_application: true,
            }),
            granted_abilities: vec![strike],
            granted_tags: vec![Tag::new("State.Surge")],
            ..lasting("Overflow", 1.0)
        }),
    ];
    let hash_after = |names: &[&str]| {
        let mut world = world(effects.clone());
        let entity = spawn(&mut world);
        apply(&mut world, entity, spec("Other")).unwrap();
        for name in names {
            apply(&mut world, entity, spec(name)).unwrap_err();
        }
        world.hash().unwrap()
    };
    let one = hash_after(&["Blocked"]);
    assert_ne!(one, hash_after(&[]));
    assert_eq!(one, hash_after(&["Lost"]));
    assert_eq!(one, hash_after(&["Overflow"]));
    assert_ne!(one, hash_after(&["Overflow", "Overflow"]));
}

/// The replaced instance ends last, and the one that waited for it can't start.
#[test]
fn a_failure_at_the_end_of_an_application_undoes_all_of_it() {
    let effects = vec![
        EffectDef {
            granted_tags: vec![Tag::new("State.Wet")],
            ..lasting("Wet", 9.0)
        },
        EffectDef {
            execution_policy: ExecutionPolicy::RunInSequence,
            max_instances: Some(2),
            overflow_policy: OverflowPolicy::ReplaceOldest,
            period: Some(Period {
                seconds: 5.0,
                execute_on_application: true,
            }),
            modifiers: vec![Modifier {
                magnitude: by_level("Power", f64::MAX),
                ..add(0.0)
            }],
            granted_abilities: vec![AbilityGrant::new(AbilityId::of("Strike"))],
            remove_effects_with: vec![TagId::of("State")],
            ..lasting("Surge", 9.0)
        },
        // One more write of this size isn't finite.
        instant("Fill", vec![change(Operation::Override, f64::MAX)]),
    ];
    let content = Content::new(Definitions {
        effects,
        controllers: vec![walker(None)],
        curves: vec![curve("Power", &[(1.0, 0.0), (2.0, 1.0)])],
        abilities: vec![strike()],
        ..Definitions::default()
    });
    let mut world = World::new();
    install(&mut world, Arc::new(content.unwrap()));
    let entity = spawn(&mut world);
    let strong = EffectSpec {
        level: NonZeroU32::new(2).unwrap(),
        ..spec("Surge")
    };
    apply(&mut world, entity, spec("Fill")).unwrap();
    apply(&mut world, entity, spec("Surge")).unwrap();
    apply(&mut world, entity, strong).unwrap();
    apply(&mut world, entity, spec("Wet")).unwrap();
    let before = world.hash().unwrap();
    assert!(matches!(
        apply(&mut world, entity, spec("Surge")),
        Err(Rejected::Overflow(_))
    ));
    assert_eq!(world.hash().unwrap(), before);
}

#[test]
fn an_effect_takes_its_grants_with_it_and_nobody_else_can() {
    let strike = AbilityGrant::new(AbilityId::of("Strike"));
    let sword = EffectDef {
        granted_abilities: vec![strike],
        ..lasting("Sword", 9.0)
    };
    let mut walker = walker(None);
    walker.abilities.push(strike);
    let mut world = World::new();
    install(
        &mut world,
        Arc::new(content(vec![sword], vec![walker]).unwrap()),
    );
    let entity = spawn(&mut world);
    let sword = apply(&mut world, entity, spec("Sword")).unwrap().handle;
    let called = grant(&mut world, entity, strike).unwrap();
    let grants = view(&world, entity).unwrap().grants().to_vec();
    let sources: Vec<_> = grants.iter().map(|g| g.source).collect();
    assert_eq!(sources, [None, Some(sword), None]);

    let before = world.hash().unwrap();
    assert!(!ungrant(&mut world, entity, grants[1].handle));
    assert_eq!(world.hash().unwrap(), before);
    assert!(ungrant(&mut world, entity, called));
    assert!(!ungrant(&mut world, entity, called));
    assert!(remove(&mut world, entity, sword).unwrap());
    assert_eq!(view(&world, entity).unwrap().grants(), &grants[..1]);

    // Not even another controller gives a handle again.
    add_controller(&mut world, entity, ControllerId::of(WALKER), SEED).unwrap();
    let new = view(&world, entity).unwrap().grants()[0].handle;
    assert!(grants.iter().all(|g| g.handle < new) && called < new);
    let bare = world.spawn();
    assert_eq!(grant(&mut world, bare, strike), None);
    assert!(!ungrant(&mut world, bare, new));
}

/// The applications of an expiry come before the next expiry of the instant, so they can change it.
#[test]
fn an_expiration_effect_can_keep_or_remove_what_ends_at_that_instant() {
    let effects = vec![
        EffectDef {
            expiration_effects: ["Kept", "Cleanse", "First"].map(EffectId::of).to_vec(),
            ..lasting("First", 1.0)
        },
        EffectDef {
            execution_policy: ExecutionPolicy::RunInMerge,
            ..lasting("Kept", 1.0)
        },
        EffectDef {
            effect_tags: vec![Tag::new("Magic.Dark")],
            ..lasting("Gone", 1.0)
        },
        EffectDef {
            remove_effects_with: vec![TagId::of("Magic")],
            ..instant("Cleanse", vec![])
        },
    ];
    let mut world = world(effects);
    let entity = spawn(&mut world);
    for name in ["First", "Kept", "Gone"] {
        apply(&mut world, entity, spec(name)).unwrap();
    }
    take(&world);
    advance(&mut world, at(2.5)).unwrap();
    let events = take(&world);
    let of = |name: &str| -> Vec<_> {
        let of = events.iter().filter(|e| e.effect == EffectId::of(name));
        of.map(|e| (e.at, e.kind)).collect()
    };
    let (one, two) = (at(1.0), at(2.0));
    // At 2 s it became active before the new `First`, so it ends before that applies it again.
    assert_eq!(
        of("Kept"),
        [
            (one, EventKind::Merged),
            (two, EventKind::Expired),
            (two, EventKind::Applied)
        ]
    );
    assert_eq!(of("Gone"), [(one, EventKind::Removed)]);
    // It applies itself again, each time it ends.
    let again = [EventKind::Expired, EventKind::Applied];
    let first: Vec<_> = [one, two]
        .into_iter()
        .flat_map(|at| again.map(|kind| (at, kind)))
        .collect();
    assert_eq!(of("First"), first);
}

#[test]
fn an_expiration_effect_that_fails_changes_nothing_and_says_why() {
    let effects = vec![
        EffectDef {
            expiration_effects: ["Overflow", "Hit"].map(EffectId::of).to_vec(),
            ..lasting("Bomb", 1.0)
        },
        instant(
            "Overflow",
            vec![change(Operation::Override, f64::MAX), add(f64::MAX)],
        ),
        instant("Hit", vec![add(-1.0)]),
    ];
    let mut world = world(effects);
    let entity = spawn(&mut world);
    apply(&mut world, entity, spec("Bomb")).unwrap();
    advance(&mut world, at(1.5)).unwrap();
    assert_eq!(health(&world, entity), 99.0);
    let overflow = Overflow {
        target: entity,
        effect: EffectId::of("Overflow"),
        attribute: AttributeId::of(HEALTH),
    };
    let failed = EventKind::Rejected(Rejected::Overflow(overflow));
    assert!(take(&world).iter().any(|e| e.kind == failed));
}

#[test]
fn content_that_is_left_out_is_reported() {
    let content = Content::new(Definitions {
        effects: vec![EffectDef {
            expiration_effects: ["Nothing", "Bomb"].map(EffectId::of).to_vec(),
            ..lasting("Bomb", 1.0)
        }],
        controllers: vec![],
        curves: vec![
            curve("Fine", &[(1.0, 1.0)]),
            curve("Empty", &[]),
            curve("Level", &[(1.0, 1.0), (1.0, 2.0)]),
            curve("Endless", &[(1.0, f64::INFINITY)]),
            curve("Twice", &[(1.0, 1.0)]),
            curve("Twice", &[(1.0, 1.0)]),
        ],
        ..Definitions::default()
    })
    .unwrap();
    let names: Vec<_> = content.warnings().iter().map(|w| w.name.as_str()).collect();
    assert_eq!(
        names,
        ["Empty", "Level", "Endless", "Twice", "Twice", "Bomb"]
    );
}

#[test]
fn a_curve_without_a_finite_value_fails_the_application() {
    let hit = Modifier {
        magnitude: by_level("Steep", 2.0),
        ..add(0.0)
    };
    let content = Content::new(Definitions {
        effects: vec![instant("Hit", vec![hit])],
        controllers: vec![walker(None)],
        curves: vec![curve("Steep", &[(1.0, -f64::MAX), (3.0, f64::MAX)])],
        ..Definitions::default()
    });
    let mut world = World::new();
    install(&mut world, Arc::new(content.unwrap()));
    let entity = spawn(&mut world);
    let level = NonZeroU32::new(3).unwrap();
    let hit = EffectSpec {
        level,
        ..spec("Hit")
    };
    assert_eq!(apply(&mut world, entity, hit), Err(Rejected::Magnitude));
}

/// The value lies between two finite points, so it is finite too, whatever is calculated on the way.
#[test]
fn a_curve_between_far_points_has_a_value() {
    let max = f64::MAX;
    for (points, level, value) in [
        ([(1.0, 0.0), (5.0, 1e308)], 3, 5e307),
        ([(1.0, 1e308), (5.0, 0.0)], 2, 7.5e307),
        ([(1.0, -max), (3.0, max)], 2, 0.0),
        ([(1.0, max), (5.0, -max)], 2, max / 2.0),
        ([(1.0, -1e308), (5.0, 1e308)], 4, 5e307),
        ([(1.0, max), (4.0, max * 0.5)], 2, max / 6.0 * 5.0),
        // Here it is the levels that are far apart.
        ([(-max, 4.0), (max, 8.0)], 1, 6.0),
        // An ordinary curve keeps the bits of `y0 + (y1 - y0) * (x - x0) / (x1 - x0)`.
        ([(1.0, 0.1), (4.0, 0.7)], 2, 0.1 + (0.7 - 0.1) * 1.0 / 3.0),
    ] {
        let set = Modifier {
            magnitude: by_level("Far", 1.0),
            ..change(Operation::Override, 0.0)
        };
        let walkers = Definitions {
            controllers: vec![walker(None)],
            ..Definitions::default()
        };
        let content = Content::new(Definitions {
            effects: vec![instant("Set", vec![set])],
            curves: vec![curve("Far", &points)],
            ..walkers
        });
        let mut world = World::new();
        install(&mut world, Arc::new(content.unwrap()));
        let entity = spawn(&mut world);
        let level = NonZeroU32::new(level).unwrap();
        let set = EffectSpec {
            level,
            ..spec("Set")
        };
        apply(&mut world, entity, set).unwrap();
        let seen = view(&world, entity).unwrap().base(AttributeId::of(HEALTH));
        let seen = seen.unwrap();
        if value.abs() > 1e300 {
            assert!((seen / value - 1.0).abs() < 1e-15, "{points:?}: {seen}");
        } else {
            assert_eq!(seen, value, "{points:?}");
        }
    }
}

#[test]
fn a_curve_on_a_point_ignores_the_next_point() {
    let hit = Modifier {
        magnitude: by_level("Steep", 1.0),
        ..change(Operation::Override, 0.0)
    };
    let content = Content::new(Definitions {
        effects: vec![instant("Hit", vec![hit])],
        controllers: vec![walker(None)],
        curves: vec![curve("Steep", &[(1.0, -f64::MAX), (3.0, f64::MAX)])],
        ..Definitions::default()
    });
    let mut world = World::new();
    install(&mut world, Arc::new(content.unwrap()));
    let entity = spawn(&mut world);
    apply(&mut world, entity, spec("Hit")).unwrap();
    let health = AttributeId::of(HEALTH);
    assert_eq!(view(&world, entity).unwrap().base(health), Some(-f64::MAX));
}

#[test]
fn a_cost_is_paid_from_the_base_value_down_to_the_minimum() {
    let cost = |name: &str, magnitude| instant(name, vec![add(magnitude)]);
    let on_energy = Modifier {
        attribute: AttributeId::of("Energy"),
        ..add(-1.0)
    };
    let effects = vec![
        cost("All", -70.0),
        cost("TooMuch", -70.5),
        instant("Refunded", vec![add(-80.0), add(20.0)]),
        instant("NoEnergy", vec![on_energy]),
        EffectDef {
            modifiers: vec![add(-1.0)],
            ..lasting("Timed", 1.0)
        },
        EffectDef {
            modifiers: vec![add(500.0)],
            ..lasting("Buff", 1.0)
        },
    ];
    let mut walker = walker(None);
    walker.attribute_sets[0].attributes[0].min = Some(Bound::Attribute(AttributeId::of("Reserve")));
    walker.attribute_sets[0].attributes.push(AttributeDef {
        name: "Reserve".into(),
        base: 30.0,
        min: None,
        max: None,
    });
    let mut world = World::new();
    install(
        &mut world,
        Arc::new(content(effects, vec![walker]).unwrap()),
    );
    let entity = spawn(&mut world);
    // It raises the Current Value, which pays nothing.
    apply(&mut world, entity, spec("Buff")).unwrap();
    let view = view(&world, entity).unwrap();
    for (name, affordable) in [
        ("All", true),
        ("TooMuch", false),
        ("Refunded", true),
        ("NoEnergy", false),
        ("Timed", false),
        ("Unknown", false),
    ] {
        assert_eq!(view.affordable(spec(name)), affordable, "{name}");
    }
}

/// Takes 200 health.
#[derive(Debug)]
struct Drain;

impl Calculation for Drain {
    fn execute(&self, _: &mut Pcg32) -> Vec<Change> {
        vec![Change {
            attribute: AttributeId::of(HEALTH),
            operation: Operation::Add,
            magnitude: -200.0,
        }]
    }
}

#[test]
fn a_cost_counts_its_calculations() {
    let drain = EffectDef {
        calculations: vec![Arc::new(Drain)],
        ..instant("Drain", vec![])
    };
    let mut world = world(vec![drain, rolls(instant("Roll", vec![]))]);
    let entity = spawn(&mut world);
    let before = world.save().unwrap();
    let view = view(&world, entity).unwrap();
    assert!(!view.affordable(spec("Drain")));
    assert!(view.affordable(spec("Roll")));
    drop(view);
    assert_eq!(world.save().unwrap(), before);
}

#[test]
fn a_changed_effect_that_lacks_a_value_is_found_after_a_load() {
    let mut old = world(vec![lasting("Buff", 1.0)]);
    let entity = spawn(&mut old);
    apply(&mut old, entity, spec("Buff")).unwrap();
    let save = old.save().unwrap();
    let curved = Modifier {
        magnitude: by_level("Lost", 1.0),
        ..add(0.0)
    };
    for changed in [
        rolls(lasting("Buff", 1.0)),
        EffectDef {
            modifiers: vec![curved],
            ..lasting("Buff", 1.0)
        },
    ] {
        let mut new = world(vec![changed]);
        new.load(&save).unwrap();
        let buff = EffectId::of("Buff");
        assert_eq!(
            check(&new, None),
            Err(Unfit::Missing(MissingContent::Values(buff)))
        );
    }
}

#[test]
fn a_cost_can_be_checked_if_its_new_minimum_is_not_in_the_state() {
    let cost = || vec![instant("Cost", vec![add(-100.0)])];
    let mut old = world(cost());
    let entity = spawn(&mut old);
    let mut changed = walker(None);
    changed.attribute_sets[0].attributes[0].min =
        Some(Bound::Attribute(AttributeId::of("Reserve")));
    changed.attribute_sets[0].attributes.push(AttributeDef {
        name: "Reserve".into(),
        base: 30.0,
        min: None,
        max: None,
    });
    let mut new = World::new();
    install(&mut new, Arc::new(content(cost(), vec![changed]).unwrap()));
    new.load(&old.save().unwrap()).unwrap();
    assert!(view(&new, entity).unwrap().affordable(spec("Cost")));
}

/// Errors name what failed, so that a log says what to fix.
#[test]
fn each_error_says_what_it_is_about() {
    let invalid = InvalidContent {
        name: "Burn".into(),
        why: "the period is too short",
    };
    assert_eq!(invalid.to_string(), "`Burn`: the period is too short");

    let mut world = world(vec![]);
    let overflow = Overflow {
        target: spawn(&mut world),
        effect: EffectId::of("Burn"),
        attribute: AttributeId::of(HEALTH),
    };
    let text = format!("a Base Value would not be finite: {overflow:?}");
    assert_eq!(overflow.to_string(), text);

    for missing in [
        MissingContent::Controller(ControllerId::of(WALKER)),
        MissingContent::Effect(EffectId::of("Burn")),
    ] {
        assert_eq!(
            missing.to_string(),
            format!("the content lacks {missing:?}")
        );
        assert_eq!(Unfit::from(missing).to_string(), missing.to_string());
    }
    let expected = Unfit::Expected {
        clock: at(0.5),
        expected: at(1.0),
    };
    let text = "the UGAS clock is at 0.5 s, not at the expected 1 s";
    assert_eq!(expected.to_string(), text);
    let entity = overflow.target;
    let overdue = Unfit::Overdue {
        entity,
        at: at(1.5),
    };
    let text = format!("{entity:?} has something due at 1.5 s, that the UGAS clock has passed");
    assert_eq!(overdue.to_string(), text);
    let burn = EffectId::of("Burn");
    let window = Unfit::Window {
        entity,
        effect: burn,
    };
    let text = format!("the UGAS clock can't tell the executions of {burn:?} on {entity:?} apart");
    assert_eq!(window.to_string(), text);
    let text =
        format!("{entity:?} has an effect or an ability that is ending, which no saved state has");
    assert_eq!(Unfit::Ending { entity }.to_string(), text);
    assert_eq!(
        Rejected::Period.to_string(),
        "the clock can't tell the executions of the period apart"
    );
}

/// #412, UGAS §14.6: a tick catches up on the time from the clock to the world's tick. A world's
/// ticks move the clock along, so a clock far behind comes from bytes from outside, and a tick would
/// stall on it. The caller expects the clock at its tick.
#[test]
fn a_clock_that_is_not_at_the_expected_time_is_refused() {
    let mut world = world(vec![burn("Burn", 1.0, 0.05)]);
    let entity = spawn(&mut world);
    apply(&mut world, entity, spec("Burn")).unwrap();
    let mut ugas = Schedule::new();
    ugas.add("ugas", tick);
    for _ in 0..3 {
        ugas.tick(&mut world).unwrap();
    }
    // The first execution is due at the clock, after the third tick: that is no catch-up.
    assert_eq!(health(&world, entity), 100.0);
    let at_tick = |world: &World| Some(Time::from_ticks(world.tick()));
    assert_eq!(check(&world, at_tick(&world)), Ok(()));

    Schedule::new().tick(&mut world).unwrap();
    let behind = Unfit::Expected {
        clock: Time::from_ticks(3),
        expected: Time::from_ticks(4),
    };
    assert_eq!(check(&world, at_tick(&world)), Err(behind));
    // Without a count of its own, the caller takes the clock as it is.
    assert_eq!(check(&world, None), Ok(()));
    let ahead = Unfit::Expected {
        clock: Time::from_ticks(3),
        expected: Time::from_ticks(2),
    };
    assert_eq!(check(&world, Some(Time::from_ticks(2))), Err(ahead));
}

/// UGAS §9.1 test 6: the clock must tell the executions of a period apart where it is applied.
#[test]
fn a_period_the_clock_cannot_tell_apart_is_rejected() {
    let shortest = Time::MIN_PERIOD.seconds();
    let short = content(vec![burn("Short", 1.0, shortest / 2.0)], vec![]).unwrap();
    let warning = &short.warnings()[0];
    assert_eq!(warning.name, "Short");
    assert!(
        warning.why.starts_with("a period below 1/6000 s"),
        "{warning}"
    );
    let fine = content(vec![burn("Shortest", 1.0, shortest)], vec![]).unwrap();
    assert_eq!(fine.warnings(), []);
    let mut world = world(vec![
        burn("Short", 1.0, shortest / 2.0),
        burn("Shortest", 1.0, shortest),
        burn("Burn", 1.0, 0.5),
    ]);
    let entity = spawn(&mut world);
    let rejected = apply(&mut world, entity, spec("Short"));
    assert_eq!(rejected.unwrap_err(), Rejected::Period);
    apply(&mut world, entity, spec("Shortest")).unwrap();
    // Where the clock stops, no period is told apart.
    advance(&mut world, Time::from_seconds(1e18).unwrap()).unwrap();
    let rejected = apply(&mut world, entity, spec("Burn"));
    assert_eq!(rejected.unwrap_err(), Rejected::Period);
}

/// UGAS §9.3 rule 4: what is due at the current instant waits for the calls made at it. Here the
/// content shortened the period after a save, so executions are due even before it. `check` refuses
/// that state, but a caller that skips it must still not catch up at once.
#[test]
fn advancing_to_the_current_instant_does_nothing() {
    let mut old = world(vec![burn("Burn", 10.0, 1.0)]);
    let entity = spawn(&mut old);
    apply(&mut old, entity, spec("Burn")).unwrap();
    advance(&mut old, at(5.0)).unwrap();
    assert_eq!(health(&old, entity), 96.0);

    let mut new = world(vec![burn("Burn", 10.0, 0.25)]);
    new.load(&old.save().unwrap()).unwrap();
    let overdue = Unfit::Overdue {
        entity,
        at: at(1.25),
    };
    assert_eq!(check(&new, None), Err(overdue));
    advance(&mut new, at(5.0)).unwrap();
    assert_eq!(health(&new, entity), 96.0);
    advance(&mut new, at(5.1)).unwrap();
    assert!(health(&new, entity) < 96.0);
}
