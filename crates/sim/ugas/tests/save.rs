//! What the corpus doesn't show of save documents.

use kepler_ecs::{Entity, World};
use kepler_math::Pcg32;
use kepler_ugas::content::{
    AbilityDef, AbilityGrant, AttributeDef, AttributeSet, Bound, Calculation, Change, Content,
    ControllerDef, Definitions, Duration, EffectDef, ExecutionPolicy, Magnitude, Modifier,
    Operation, Period, Tag,
};
use kepler_ugas::save::{
    CaptureError, Digits, DurationPolicy, PeriodicState, QueuePlace, Reason, Record, Refused,
    SavedAttribute, SavedGrant, SavedRegion, SavedSet, SavedStream, Snapshot, VERSION, advance,
    capture, capture_without, restore,
};
use kepler_ugas::{
    AbilityId, AttributeId, ControllerId, EffectId, EffectSpec, EventKind, Events, Handle, InputId,
    MissingContent, Overflow, TagId, Time, add_controller, apply, apply_from_world, grant, install,
    view,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::sync::Arc;

const WALKER: &str = "walker";
const HEALTH: &str = "Health";

fn lasting(name: &str, seconds: f64) -> EffectDef {
    EffectDef {
        name: name.into(),
        duration: Duration::HasDuration(Magnitude::Value(seconds)),
        ..EffectDef::default()
    }
}

/// Takes 1 of health at each execution.
fn burn(name: &str, seconds: f64, period: f64) -> EffectDef {
    EffectDef {
        period: Some(Period {
            seconds: period,
            execute_on_application: false,
        }),
        modifiers: vec![Modifier {
            attribute: AttributeId::of(HEALTH),
            operation: Operation::Add,
            magnitude: Magnitude::Value(-1.0),
            channel: None,
        }],
        ..lasting(name, seconds)
    }
}

fn queued(effect: EffectDef) -> EffectDef {
    EffectDef {
        execution_policy: ExecutionPolicy::RunInSequence,
        ..effect
    }
}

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

fn content(effects: Vec<EffectDef>) -> Content {
    let attribute = |name: &str, max| AttributeDef {
        name: name.into(),
        base: 1e6,
        min: None,
        max,
    };
    let max = Bound::Attribute(AttributeId::of("MaxHealth"));
    let set = |name: &str, attributes| AttributeSet {
        name: name.into(),
        attributes,
    };
    Content::new(Definitions {
        effects,
        controllers: vec![ControllerDef {
            name: "GC_Walker".into(),
            attribute_sets: vec![
                set("Vitals", vec![attribute(HEALTH, Some(max))]),
                set("Limits", vec![attribute("MaxHealth", None)]),
            ],
            ..ControllerDef::default()
        }],
        abilities: vec![AbilityDef {
            name: "Kick".into(),
            ..AbilityDef::default()
        }],
        inputs: vec!["Fire".into()],
        ..Definitions::default()
    })
    .unwrap()
}

/// A world with one entity.
fn world(content: Content) -> (World, Entity) {
    let mut world = World::new();
    install(&mut world, Arc::new(content));
    let entity = spawn(&mut world);
    (world, entity)
}

fn spawn(world: &mut World) -> Entity {
    let entity = world.spawn();
    add_controller(world, entity, ControllerId::of("GC_Walker"), 42).unwrap();
    entity
}

fn hit(world: &mut World, entity: Entity, name: &str) -> Handle {
    let spec = EffectSpec::new(EffectId::of(name));
    apply(world, entity, spec).unwrap().handle
}

fn at(seconds: f64) -> Time {
    Time::from_seconds(seconds).unwrap()
}

fn go_to(world: &mut World, seconds: f64) {
    kepler_ugas::advance(world, at(seconds)).unwrap();
}

fn take(world: &World) -> Vec<(Time, EventKind)> {
    let events = world.resource_mut::<Events>().take();
    events.into_iter().map(|e| (e.at, e.kind)).collect()
}

fn health(world: &World, entity: Entity) -> f64 {
    let view = view(world, entity).unwrap();
    view.base(AttributeId::of(HEALTH)).unwrap()
}

/// Most of these periods aren't a whole number of units. In the third case `f64` seconds are coarser
/// than a unit.
#[test]
fn an_effect_goes_on_in_a_new_world_where_it_was() {
    for (period, count) in [
        (1.0 / 7.0, 70),
        (0.1, 33),
        (78_747.4, 900),
        (1.0 / 6000.0, 90),
    ] {
        let length = period * f64::from(count);
        let effects = || vec![burn("Burn", length, period)];
        for part in [0.01, 0.35, 0.5, 0.99] {
            let saved_at = length * part;
            let (mut old, entity) = world(content(effects()));
            hit(&mut old, entity, "Burn");
            go_to(&mut old, saved_at);
            let document = capture(&mut old, entity, WALKER).unwrap();
            take(&old);
            go_to(&mut old, length * 2.0);
            let expected = take(&old);

            // The clock of the new world is younger than the effect.
            let (mut new, entity) = world(content(effects()));
            restore(&mut new, entity, WALKER, &document).unwrap();
            assert!(take(&new).is_empty());
            go_to(&mut new, length * 2.0);
            let seen = take(&new);
            assert_eq!(seen.len(), expected.len(), "{period}, {part}");
            for ((new, kind), (old, same)) in seen.iter().zip(&expected) {
                assert_eq!(kind, same);
                let late = old.seconds() - at(saved_at).seconds() - new.seconds();
                assert!(
                    late.abs() <= 1e-9 + length * 1e-14,
                    "{period}, {part}: {late}"
                );
            }
            assert_eq!(health(&new, entity), 1e6 - f64::from(count));
        }
    }
}

/// Each step rounds the two numbers of a record again.
#[test]
fn many_small_steps_lose_no_execution() {
    for period in [1.0 / 7.0, 1.0 / 9.0, 0.1, 2.0 / 3.0] {
        let content = content(vec![burn("Burn", period * 50.0, period)]);
        let (mut world, entity) = world(self::content(vec![burn("Burn", period * 50.0, period)]));
        hit(&mut world, entity, "Burn");
        let mut document = capture(&mut world, entity, WALKER).unwrap();
        let mut count = 0;
        while !document.active_effects.is_empty() {
            let step = advance(&content, &document, 1.0 / 60.0, None).unwrap();
            // An effect is listed only if it missed an execution.
            assert!(step.executions.iter().all(|e| e.count > 0), "{period}");
            count += step.executions.iter().map(|e| e.count).sum::<u64>();
            document = step.document;
        }
        assert_eq!(count, 50, "{period}");
    }
}

/// One entry for 90 years: nothing is performed one by one.
#[test]
fn a_long_time_away_is_counted_not_performed() {
    let seconds = 90.0 * 365.0 * 86_400.0;
    let shortest = EffectDef {
        duration: Duration::Infinite,
        ..burn("Burn", 1.0, 1.0 / 6000.0)
    };
    let effects = || vec![shortest.clone(), queued(burn("Chain", 10.0, 1.0))];
    let (mut world, entity) = world(content(effects()));
    hit(&mut world, entity, "Burn");
    for _ in 0..100 {
        hit(&mut world, entity, "Chain");
    }
    let document = capture(&mut world, entity, WALKER).unwrap();
    let away = advance(&content(effects()), &document, seconds, Some(5.0)).unwrap();
    assert_eq!(away.document.active_effects.len(), 1);
    assert_eq!(away.document.capture_timestamp, Some(5.0));
    assert_eq!(away.executions.len(), 101);
    assert_eq!(away.executions[0].count as f64, seconds * 6000.0);
    assert!(away.executions[1..].iter().all(|e| e.count == 10));
    assert_eq!(away.executions[100].first_at, 991.0);
}

/// The document lists `B` first, whose active effect is older. The state must know that `a2` came
/// before `b2`.
#[test]
fn waiting_effects_keep_the_order_of_their_applications() {
    let tagged = |name| EffectDef {
        effect_tags: vec![Tag::new("Curse")],
        ..queued(lasting(name, 9.0))
    };
    let cleanse = EffectDef {
        name: "Cleanse".into(),
        remove_effects_with: vec![TagId::of("Curse")],
        ..EffectDef::default()
    };
    let removed = |reload: bool| {
        let effects = vec![tagged("A"), tagged("B"), cleanse.clone()];
        let (mut world, entity) = world(content(effects));
        for name in ["B", "A", "A", "B", "A"] {
            hit(&mut world, entity, name);
        }
        let document = capture(&mut world, entity, WALKER).unwrap();
        let names: Vec<_> = document.active_effects.iter().collect();
        let names: Vec<_> = names.iter().map(|r| r.effect_class.as_str()).collect();
        assert_eq!(names, ["B", "A", "B", "A", "A"]);
        if reload {
            restore(&mut world, entity, WALKER, &document).unwrap();
        }
        world.resource_mut::<Events>().take();
        hit(&mut world, entity, "Cleanse");
        let events = world.resource_mut::<Events>().take();
        let removed = events.iter().filter(|e| e.kind == EventKind::Removed);
        removed.map(|e| e.handle).collect::<Vec<_>>()
    };
    assert_eq!(removed(false).len(), 5);
    assert_eq!(removed(false), removed(true));
}

#[test]
fn restored_effects_come_after_those_of_other_entities() {
    let (mut world, first) = world(content(vec![burn("Burn", 9.0, 1.0)]));
    let second = spawn(&mut world);
    hit(&mut world, first, "Burn");
    hit(&mut world, second, "Burn");
    let document = capture(&mut world, first, WALKER).unwrap();
    restore(&mut world, first, WALKER, &document).unwrap();
    world.resource_mut::<Events>().take();
    go_to(&mut world, 1.5);
    let events = world.resource_mut::<Events>().take();
    let targets: Vec<_> = events.iter().map(|e| e.target).collect();
    assert_eq!(targets, [second, first]);
}

fn one_of_everything() -> Vec<EffectDef> {
    vec![
        burn("Burn", 5.0, 1.0),
        queued(burn("Chain", 5.0, 1.0)),
        EffectDef {
            calculations: vec![Arc::new(Roll)],
            ..queued(burn("Hail", 5.0, 1.0))
        },
        EffectDef {
            granted_abilities: vec![AbilityGrant::new(AbilityId::of("Kick"))],
            ..lasting("Boots", 9.0)
        },
    ]
}

/// A document with one of everything.
fn full() -> (World, Entity, Snapshot) {
    let (mut world, entity) = world(content(one_of_everything()));
    let kick = AbilityGrant {
        input: Some(InputId::of("Fire")),
        ..AbilityGrant::new(AbilityId::of("Kick"))
    };
    grant(&mut world, entity, kick).unwrap();
    for name in ["Burn", "Chain", "Chain", "Hail", "Hail", "Boots"] {
        hit(&mut world, entity, name);
    }
    go_to(&mut world, 1.5);
    let document = capture(&mut world, entity, WALKER).unwrap();
    (world, entity, document)
}

/// Each one breaks one thing. The corpus has more.
#[test]
fn a_refused_document_changes_nothing() {
    type Break = fn(&mut Snapshot);
    let malformed: &[Break] = &[
        |d| d.attribute_sets[0].attributes[0].base_value = f64::NAN,
        |d| d.attribute_sets[0].attributes[0].current_value = Some(f64::INFINITY),
        |d| d.attribute_sets.push(d.attribute_sets[0].clone()),
        |d| {
            let twice = d.attribute_sets[0].attributes[0].clone();
            d.attribute_sets[0].attributes.push(twice);
        },
        |d| d.capture_timestamp = Some(f64::NAN),
        |d| d.active_effects[0].remaining_duration = Some(0.0),
        |d| d.active_effects[0].remaining_duration = Some(f64::INFINITY),
        |d| d.active_effects[0].remaining_duration = None,
        |d| {
            let state = d.active_effects[0].periodic_state.as_mut();
            state.unwrap().period_elapsed = -0.1;
        },
        |d| {
            let state = d.active_effects[0].periodic_state.as_mut();
            state.unwrap().execution_count = u64::MAX;
        },
        |d| d.active_effects[0].handle = Digits(0),
        // The next handle would be beyond `u64`.
        |d| d.last_effect_handle = Some(Digits(u64::MAX)),
        |d| d.last_grant_handle = Some(Digits(u64::MAX)),
        |d| {
            d.active_effects
                .iter_mut()
                .for_each(|r| r.activation_order = Some(1))
        },
        |d| d.active_effects[0].activation_order = Some(i64::MAX),
        |d| d.stream.as_mut().unwrap().increment = Digits(2),
        |d| d.stream.as_mut().unwrap().draws = u64::MAX,
        |d| {
            let hail = d.active_effects.last_mut().unwrap();
            hail.stream.as_mut().unwrap().draws = 2;
        },
        |d| {
            d.regions = vec![SavedRegion {
                region: "Acid".into(),
                applied_effects: vec![Digits(99)],
            }];
        },
    ];
    for (n, bad) in malformed.iter().enumerate() {
        let (mut world, entity, mut document) = full();
        bad(&mut document);
        let before = world.save().unwrap();
        let refused = restore(&mut world, entity, WALKER, &document).unwrap_err();
        assert_eq!(refused.reason, Reason::Malformed, "{n}: {refused}");
        assert!(world.save().unwrap() == before, "{n}: {refused}");
        let refused = advance(&content(vec![]), &document, 1.0, None).unwrap_err();
        assert_eq!(refused.reason, Reason::Malformed, "{n}: {refused}");
    }
}

#[test]
fn a_load_refuses_what_the_world_cannot_have() {
    type Break = fn(&mut Snapshot);
    let cases: &[(Reason, Break)] = &[
        (Reason::ContentMismatch, |d| {
            d.attribute_sets[0].attributes.clear();
        }),
        (Reason::UnknownReference, |d| {
            d.regions = vec![SavedRegion {
                region: "Acid".into(),
                applied_effects: vec![],
            }];
        }),
        (Reason::NotSupported, |d| {
            d.active_effects[0].instigator = Some("wizard".into());
        }),
        (Reason::UnknownReference, |d| {
            d.active_effects[0].source_ability = Some("Punch".into());
        }),
        (Reason::UnknownReference, |d| {
            d.granted_abilities[0].input_id = Some("Jump".into());
        }),
        // It would never execute again (UGAS §14.3.3).
        (Reason::ClockMismatch, |d| {
            let state = d.active_effects[0].periodic_state.as_mut();
            state.unwrap().execution_count = 1 << 61;
        }),
    ];
    for (n, (reason, bad)) in cases.iter().enumerate() {
        let (mut world, entity, mut document) = full();
        bad(&mut document);
        let before = world.save().unwrap();
        let refused = restore(&mut world, entity, WALKER, &document).unwrap_err();
        assert_eq!(refused.reason, *reason, "{n}: {refused}");
        assert!(world.save().unwrap() == before, "{n}: {refused}");
        let refused = advance(&content(one_of_everything()), &document, 1.0, None).unwrap_err();
        assert_eq!(refused.reason, *reason, "{n}: {refused}");
    }
}

/// UGAS §14.5: it changes nothing. The corpus has the case without a new timestamp.
#[test]
fn an_advance_by_zero_keeps_the_timestamp() {
    let (_, _, mut document) = full();
    let content = content(one_of_everything());
    document.capture_timestamp = Some(1000.0);
    let same = advance(&content, &document, 0.0, Some(1600.0)).unwrap();
    assert_eq!(same.document, document);
}

/// The highest number that a document may have.
const LIMIT: u64 = 1 << 62;

#[test]
fn ranks_above_the_limit_are_counted_again() {
    let effects = || {
        vec![
            queued(lasting("Chain", 5.0)),
            lasting("Short", 1.0),
            lasting("Long", 99.0),
        ]
    };
    let (mut world, entity) = world(content(effects()));
    for name in ["Short", "Chain", "Long", "Chain", "Chain"] {
        hit(&mut world, entity, name);
    }
    let mut document = capture(&mut world, entity, WALKER).unwrap();
    let limit = LIMIT as i64;
    for (record, rank) in document.active_effects.iter_mut().zip([-3, 7, limit]) {
        record.activation_order = Some(rank);
    }
    let order = |seconds| {
        let after = advance(&content(effects()), &document, seconds, None).unwrap();
        let running = after.document.active_effects.iter();
        running
            .map(|r| (r.handle.0, r.activation_order))
            .collect::<Vec<_>>()
    };
    // Nothing starts, so the ranks stay.
    let same = [(2, Some(7)), (3, Some(limit)), (4, None), (5, None)];
    assert_eq!(order(2.0), same);
    assert_eq!(order(6.0), [(3, Some(1)), (4, Some(2)), (5, None)]);
    assert_eq!(order(11.0), [(3, Some(1)), (5, Some(2))]);
    // What started is gone again.
    assert_eq!(order(16.0), [(3, Some(limit))]);
    let after = advance(&content(effects()), &document, 6.0, None).unwrap();
    restore(&mut world, entity, WALKER, &after.document).unwrap();
}

#[test]
fn an_advance_that_needs_too_many_grants_is_refused() {
    let boots = || EffectDef {
        granted_abilities: vec![AbilityGrant::new(AbilityId::of("Kick"))],
        ..queued(lasting("Boots", 5.0))
    };
    let (mut world, entity) = world(content(vec![boots()]));
    for _ in 0..3 {
        hit(&mut world, entity, "Boots");
    }
    let mut document = capture(&mut world, entity, WALKER).unwrap();
    document.last_grant_handle = Some(Digits(LIMIT - 1));
    let after = |seconds| advance(&content(vec![boots()]), &document, seconds, None);
    let last = after(6.0).unwrap().document;
    assert_eq!(last.last_grant_handle, Some(Digits(LIMIT)));
    restore(&mut world, entity, WALKER, &last).unwrap();
    // The third one needs another, also if it is gone again.
    for seconds in [11.0, 16.0] {
        assert_eq!(after(seconds).unwrap_err().reason, Reason::NotSupported);
    }
}

#[test]
fn an_effect_that_outlasts_the_clock_stops_an_advance_beyond_it() {
    let effects = || vec![lasting("Curse", 1e300), lasting("Short", 9.0)];
    let content = content(effects());
    for (name, works) in [("Curse", false), ("Short", true)] {
        let (mut world, entity) = world(self::content(effects()));
        hit(&mut world, entity, name);
        let document = capture(&mut world, entity, WALKER).unwrap();
        let away = advance(&content, &document, 1e10, None);
        assert_eq!(away.map_err(|e| e.reason).is_ok(), works, "{name}");
        advance(&content, &document, 3e9, None).unwrap();
        // The same in the world itself.
        go_to(&mut world, 1e10);
        assert_eq!(capture(&mut world, entity, WALKER).is_ok(), works, "{name}");
    }
}

/// What a world can reach after the load of a document at the limits.
#[test]
fn a_capture_refuses_what_no_load_accepts() {
    type Edit = fn(&mut Snapshot);
    type Act = fn(&mut World, Entity);
    let cases: &[(Edit, Act)] = &[
        (
            |d| d.last_effect_handle = Some(Digits(LIMIT)),
            |world, entity| {
                hit(world, entity, "Burn");
            },
        ),
        (
            |d| d.last_grant_handle = Some(Digits(LIMIT)),
            |world, entity| {
                hit(world, entity, "Boots");
            },
        ),
        (
            |d| d.stream.as_mut().unwrap().draws = LIMIT,
            |world, entity| {
                hit(world, entity, "Hail");
            },
        ),
        (
            |d| {
                let hail = d.active_effects.iter_mut().find(|r| r.stream.is_some());
                hail.unwrap().stream.as_mut().unwrap().draws = LIMIT;
            },
            |world, _| go_to(world, 3.0),
        ),
    ];
    for (n, (change, act)) in cases.iter().enumerate() {
        let (mut world, entity, mut document) = full();
        change(&mut document);
        restore(&mut world, entity, WALKER, &document).unwrap();
        assert_eq!(
            capture(&mut world, entity, WALKER).unwrap(),
            document,
            "{n}"
        );
        act(&mut world, entity);
        let error = capture(&mut world, entity, WALKER).unwrap_err();
        assert!(matches!(error, CaptureError::Refused(_)), "{n}: {error}");
    }
    // The clock ends before the second execution.
    let age = EffectDef {
        duration: Duration::Infinite,
        ..burn("Age", 1.0, 2e9)
    };
    let (mut world, entity) = world(content(vec![age]));
    hit(&mut world, entity, "Age");
    go_to(&mut world, 1e9);
    capture(&mut world, entity, WALKER).unwrap();
    go_to(&mut world, 2e9);
    let error = capture(&mut world, entity, WALKER).unwrap_err();
    assert!(matches!(error, CaptureError::Refused(_)), "{error}");
}

const CONTROLLERS: [&str; 3] = ["GC_Walker", "GC_Rider", "GC_Golem"];

/// Three controllers. `Vitals` isn't the same set in the third one.
fn three_controllers(effects: Vec<EffectDef>) -> Content {
    let set = |name: &str, attributes: &[&str]| AttributeSet {
        name: name.into(),
        attributes: attributes
            .iter()
            .map(|name| AttributeDef {
                name: (*name).into(),
                base: 100.0,
                min: None,
                max: None,
            })
            .collect(),
    };
    let sets = [
        vec![set("Vitals", &[HEALTH, "Energy"])],
        vec![
            set("Vitals", &[HEALTH, "Energy"]),
            set("Vehicle", &["Speed"]),
        ],
        vec![set("Vitals", &[HEALTH, "Armor"])],
    ];
    let controllers = CONTROLLERS.iter().zip(sets);
    Content::new(Definitions {
        effects,
        controllers: controllers
            .map(|(name, attribute_sets)| ControllerDef {
                name: (*name).into(),
                attribute_sets,
                ..ControllerDef::default()
            })
            .collect(),
        abilities: vec![AbilityDef {
            name: "Kick".into(),
            ..AbilityDef::default()
        }],
        inputs: vec!["Fire".into()],
        ..Definitions::default()
    })
    .unwrap()
}

fn saved_set(name: &str, attributes: &[&str]) -> SavedSet {
    SavedSet {
        name: name.into(),
        attributes: attributes
            .iter()
            .map(|name| SavedAttribute {
                name: (*name).into(),
                base_value: 50.0,
                current_value: None,
            })
            .collect(),
    }
}

fn empty_document(attribute_sets: Vec<SavedSet>) -> Snapshot {
    Snapshot {
        schema: None,
        kind: None,
        version: VERSION,
        owner_actor_id: WALKER.into(),
        capture_timestamp: None,
        attribute_sets,
        active_effects: vec![],
        last_effect_handle: None,
        last_grant_handle: None,
        granted_abilities: vec![],
        regions: vec![],
        stream: None,
    }
}

#[test]
fn an_advance_needs_one_controller_with_all_attributes() {
    let content = three_controllers(vec![]);
    let vitals = |names| saved_set("Vitals", names);
    let vehicle = || saved_set("Vehicle", &["Speed"]);
    let energy = [HEALTH, "Energy"];
    let armor = [HEALTH, "Armor"];
    for (sets, reason) in [
        (vec![vitals(&energy)], None),
        (vec![vehicle(), vitals(&energy)], None),
        (vec![vitals(&armor)], None),
        (vec![], Some(Reason::ContentMismatch)),
        (vec![vehicle()], Some(Reason::ContentMismatch)),
        (vec![vitals(&[HEALTH])], Some(Reason::ContentMismatch)),
        // Each name is known, but not to one controller.
        (
            vec![vitals(&armor), vehicle()],
            Some(Reason::UnknownReference),
        ),
        (
            vec![vitals(&[HEALTH, "Energy", "Armor"])],
            Some(Reason::UnknownReference),
        ),
    ] {
        let document = empty_document(sets);
        for seconds in [0.0, 1.0] {
            let advanced = advance(&content, &document, seconds, None);
            assert_eq!(advanced.err().map(|e| e.reason), reason, "{document:?}");
        }
    }
}

/// Makes documents of all kinds, most of them near a limit or with something wrong.
struct Maker {
    random: Pcg32,
    effects: Vec<EffectDef>,
}

impl Maker {
    fn below(&mut self, end: u32) -> u32 {
        self.random.next_int(0, i64::from(end)).unwrap() as u32
    }

    fn one_in(&mut self, n: u32) -> bool {
        self.below(n) == 0
    }

    fn pick<T: Clone>(&mut self, from: &[T]) -> T {
        from[self.below(from.len() as u32) as usize].clone()
    }

    fn stream(&mut self, waiting: bool) -> SavedStream {
        let draws = [0, 5, LIMIT - 1, LIMIT, LIMIT + 1];
        SavedStream {
            profile: Pcg32::PROFILE.into(),
            state: Digits(u64::from(self.below(1 << 30))),
            increment: Digits(u64::from(self.below(1 << 30)) * 2 + 1),
            draws: if waiting { 0 } else { self.pick(&draws) },
        }
    }

    fn sets(&mut self) -> Vec<SavedSet> {
        let energy = saved_set("Vitals", &[HEALTH, "Energy"]);
        let armor = saved_set("Vitals", &[HEALTH, "Armor"]);
        let vehicle = saved_set("Vehicle", &["Speed"]);
        let all = [
            vec![energy.clone()],
            vec![energy, vehicle.clone()],
            vec![armor.clone()],
            vec![armor, vehicle],
            vec![],
        ];
        // The last two fit no controller.
        let kinds = if self.one_in(10) { 5 } else { 3 };
        all[self.below(kinds) as usize].clone()
    }

    fn record(&mut self, effect: &EffectDef, place: u64) -> Record {
        let waiting = place > 0;
        let lasts = effect.duration != Duration::Infinite;
        let left = [1e-12, 0.1, 0.5, 1.0, 2.0, 5.0, 3e9, 1e300];
        let period = effect.period.map(|period| {
            let elapsed = [0.0, 0.1, period.seconds / 3.0, period.seconds.next_down()];
            let far = (3e9 / period.seconds) as u64;
            PeriodicState {
                period_elapsed: if waiting { 0.0 } else { self.pick(&elapsed) },
                execution_count: if waiting {
                    0
                } else {
                    self.pick(&[0, 0, 1, 7, far, far * 2])
                },
            }
        });
        let sequential = effect.execution_policy == ExecutionPolicy::RunInSequence;
        Record {
            handle: Digits(0),
            effect_class: effect.name.clone(),
            duration_policy: if lasts {
                DurationPolicy::HasDuration
            } else {
                DurationPolicy::Infinite
            },
            level: NonZeroU32::MIN,
            instigator: Some(if self.one_in(60) { "wizard" } else { WALKER }.into()),
            source_ability: self.one_in(60).then(|| "Kick".into()),
            remaining_duration: lasts.then(|| self.pick(&left)),
            periodic_state: period,
            execution_policy_state: sequential.then_some(QueuePlace { queue_index: place }),
            activation_order: None,
            captured_attributes: None,
            source_last_values: BTreeMap::new(),
            set_by_caller_magnitudes: BTreeMap::new(),
            custom_magnitudes: BTreeMap::new(),
            grant_handles: vec![],
            stream: (!effect.calculations.is_empty()).then(|| self.stream(waiting)),
        }
    }

    fn document(&mut self) -> Snapshot {
        let mut document = empty_document(self.sets());
        let mut waiting = vec![];
        for effect in self.effects.clone() {
            let count = match effect.execution_policy {
                ExecutionPolicy::RunInMerge => self.below(2),
                _ => self.below(4),
            };
            let records = (0..u64::from(count)).map(|n| match effect.execution_policy {
                ExecutionPolicy::RunInSequence => self.record(&effect, n),
                _ => self.record(&effect, 0),
            });
            let records: Vec<Record> = records.collect();
            let (behind, active): (Vec<_>, Vec<_>) = records
                .into_iter()
                .partition(|r| r.execution_policy_state.is_some_and(|p| p.queue_index > 0));
            document.active_effects.extend(active);
            waiting.extend(behind);
        }

        // The last numbers of a kind are at the limit, or just below it.
        let starts = [0, 0, LIMIT - 12, LIMIT - 30];
        let mut next = self.pick(&starts);
        let mut grants = self.pick(&starts);
        let first_rank = self.pick(&[-9, 0, LIMIT as i64 - 8, LIMIT as i64 - 20]);
        let has_ranks = !self.one_in(3);
        for (rank, record) in (first_rank..).zip(&mut document.active_effects) {
            record.activation_order = has_ranks.then_some(rank);
            let effect = self.effects.iter().find(|e| e.name == record.effect_class);
            for _ in &effect.unwrap().granted_abilities {
                grants += 1;
                record.grant_handles.push(Digits(grants));
            }
        }
        document.active_effects.extend(waiting);
        for record in &mut document.active_effects {
            next += 1;
            record.handle = Digits(next);
        }
        if self.one_in(2) {
            grants += 1;
            document.granted_abilities.push(SavedGrant {
                ability_class: "Kick".into(),
                level: NonZeroU32::MIN,
                input_id: self.one_in(2).then(|| "Fire".into()),
                handle: Digits(grants),
            });
        }
        let last = [None, Some(Digits(LIMIT)), Some(Digits(LIMIT - 1))];
        document.last_effect_handle = self.pick(&last);
        document.last_grant_handle = self.pick(&last);
        document.stream = self.one_in(2).then(|| self.stream(false));
        document
    }
}

type Loaded = Result<(World, Entity), Refused>;

/// Loads a document into a new entity of this controller, on a clock that shows `now`.
fn load(content: &Arc<Content>, name: &str, document: &Snapshot, now: f64) -> Loaded {
    let mut world = World::new();
    install(&mut world, content.clone());
    let entity = world.spawn();
    add_controller(&mut world, entity, ControllerId::of(name), 42).unwrap();
    go_to(&mut world, now);
    restore(&mut world, entity, WALKER, document).map(|()| (world, entity))
}

/// The rule of all three calls: what `advance` accepts could be loaded, and what `advance` and
/// `capture` return can be loaded.
#[test]
fn what_is_returned_can_be_loaded() {
    let kick = AbilityGrant::new(AbilityId::of("Kick"));
    let effects = vec![
        burn("Burn", 5.0, 1.0),
        queued(EffectDef {
            granted_abilities: vec![kick, kick],
            ..burn("Chain", 2.0, 1.0 / 7.0)
        }),
        queued(EffectDef {
            calculations: vec![Arc::new(Roll)],
            ..burn("Hail", 1.0, 0.5)
        }),
        EffectDef {
            granted_abilities: vec![kick],
            execution_policy: ExecutionPolicy::RunInMerge,
            ..lasting("Boots", 9.0)
        },
        EffectDef {
            duration: Duration::Infinite,
            ..burn("Age", 1.0, 2e9)
        },
        EffectDef {
            modifiers: vec![Modifier {
                attribute: AttributeId::of(HEALTH),
                operation: Operation::Multiply,
                magnitude: Magnitude::Value(1.5),
                channel: None,
            }],
            ..lasting("Blessing", 3.0)
        },
    ];
    let content = Arc::new(three_controllers(effects.clone()));
    let mut maker = Maker {
        random: Pcg32::new(7, 0),
        effects,
    };
    let (mut loaded, mut advanced, mut stopped, mut counted_again) = (0, 0, 0, 0);
    let (mut captured, mut uncaptured) = (0, 0);
    for n in 0..6000 {
        let mut documents = vec![maker.document()];
        let now = maker.pick(&[0.0, 0.0, 3.3, 3.07e9]);
        let mut home = None;
        for name in CONTROLLERS {
            let Ok((mut world, entity)) = load(&content, name, &documents[0], now) else {
                continue;
            };
            assert_eq!(home.replace(name), None, "{n}");
            loaded += 1;
            // One with copies of the Current Values, from a world that went on.
            go_to(&mut world, now + maker.pick(&[0.0, 0.5, 1.0, 40.0]));
            match capture(&mut world, entity, WALKER) {
                Ok(document) => {
                    load(&content, name, &document, 0.0).unwrap();
                    documents.push(document);
                    captured += 1;
                }
                Err(CaptureError::Refused(_)) => uncaptured += 1,
                Err(error) => panic!("{n}: {error}"),
            }
        }
        for document in &documents {
            for seconds in [0.0, 1e-12, 0.3, 1.0, 5.0, 1e4, 3.07e9, 1e300] {
                let away = match (home, advance(&content, document, seconds, Some(1.0))) {
                    (Some(name), Ok(away)) => {
                        let result = load(&content, name, &away.document, 0.0);
                        assert!(result.is_ok(), "{n}, {seconds} s: {:?}", result.err());
                        away.document
                    }
                    (Some(_), Err(refused)) => {
                        // Past the clock's window, or a document that no controller could load.
                        let reasons = [Reason::ClockMismatch, Reason::NotSupported];
                        assert!(reasons.contains(&refused.reason), "{n}: {refused}");
                        assert!(seconds > 0.0, "{n}: {refused}");
                        stopped += 1;
                        continue;
                    }
                    (None, Err(_)) => continue,
                    (None, Ok(_)) => panic!("{n}: no controller can load {document:?}"),
                };
                advanced += 1;
                let last = |document: &Snapshot| {
                    let ranks = document.active_effects.iter().map(|r| r.activation_order);
                    ranks.max().flatten()
                };
                counted_again += u32::from(last(&away) > Some(0) && last(&away) < last(document));
            }
        }
    }
    let seen = [
        loaded,
        6000 - loaded,
        advanced,
        stopped,
        counted_again,
        captured,
        uncaptured,
    ];
    println!("{seen:?}");
    assert!(seen.iter().all(|count| *count > 100), "{seen:?}");
}

#[test]
fn a_document_needs_an_entity_with_a_controller() {
    let (mut world, entity, document) = full();
    let bare = world.spawn();
    let refused = restore(&mut world, bare, WALKER, &document).unwrap_err();
    assert_eq!(refused.reason, Reason::UnknownReference);
    let error = capture(&mut world, bare, WALKER).unwrap_err();
    assert_eq!(error, CaptureError::NoController);
    restore(&mut world, entity, WALKER, &document).unwrap();
    assert_eq!(capture(&mut world, entity, WALKER), Ok(document));
}

#[test]
fn an_advance_by_no_time_is_refused() {
    let (_, _, document) = full();
    let content = content(vec![]);
    let reason = |seconds, timestamp| {
        let result = advance(&content, &document, seconds, timestamp);
        result.map_err(|Refused { reason, .. }| reason).unwrap_err()
    };
    for seconds in [-1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(reason(seconds, None), Reason::InvalidTime);
    }
    assert_eq!(reason(1.0, Some(f64::NAN)), Reason::InvalidTime);
}

#[test]
fn a_name_that_the_content_lacks_stops_a_capture() {
    let (mut world, entity) = world(content(vec![]));
    let kick = AbilityGrant {
        input: Some(InputId::of("Lost")),
        ..AbilityGrant::new(AbilityId::of("Kick"))
    };
    grant(&mut world, entity, kick).unwrap();
    let error = capture(&mut world, entity, WALKER).unwrap_err();
    let missing = MissingContent::Input(InputId::of("Lost"));
    assert_eq!(error, CaptureError::Missing(missing));
}

/// Where `f64` seconds are coarser than a unit, a time just below the period could be written as the
/// period itself.
#[test]
fn a_document_is_accepted_right_before_a_long_period_ends() {
    for n in 1..200 {
        let period = 1e7 + f64::from(n) / 7.0;
        let endless = || EffectDef {
            duration: Duration::Infinite,
            ..burn("Burn", 1.0, period)
        };
        let (mut world, entity) = world(content(vec![endless()]));
        hit(&mut world, entity, "Burn");
        go_to(&mut world, period);
        let document = capture(&mut world, entity, WALKER).unwrap();
        restore(&mut world, entity, WALKER, &document).unwrap();
        let before = advance(
            &content(vec![endless()]),
            &document,
            period.next_down(),
            None,
        );
        let before = before.unwrap().document;
        restore(&mut world, entity, WALKER, &before).unwrap();
    }
}

#[test]
fn json_that_is_no_document_is_not_read() {
    let (_, _, document) = full();
    let json = serde_json::to_value(&document).unwrap();
    let read = |json: &Value| serde_json::from_value::<Snapshot>(json.clone());
    assert_eq!(read(&json).unwrap(), document);
    for (field, bad) in [
        ("lastEffectHandle", json!("007")),
        ("lastEffectHandle", json!("+7")),
        ("lastEffectHandle", json!(7)),
        ("lastEffectHandle", json!("18446744073709551616")),
        ("version", json!("1")),
        ("kind", json!("WorldSave")),
        ("mood", json!("fine")),
    ] {
        let mut changed = json.clone();
        changed[field] = bad;
        assert!(read(&changed).is_err(), "{changed}");
    }
}

#[test]
fn an_effect_from_the_world_has_no_instigator() {
    let (mut world, entity) = world(content(vec![lasting("Mud", 5.0)]));
    hit(&mut world, entity, "Mud");
    apply_from_world(&mut world, entity, EffectSpec::new(EffectId::of("Mud"))).unwrap();
    let document = capture(&mut world, entity, WALKER).unwrap();
    let instigators = document
        .active_effects
        .iter()
        .map(|r| r.instigator.as_deref());
    assert_eq!(instigators.collect::<Vec<_>>(), [Some(WALKER), None]);
}

#[test]
fn a_document_can_leave_effects_out() {
    let slow = EffectDef {
        modifiers: vec![Modifier {
            attribute: AttributeId::of(HEALTH),
            operation: Operation::Multiply,
            magnitude: Magnitude::Value(0.5),
            channel: None,
        }],
        granted_abilities: vec![AbilityGrant::new(AbilityId::of("Kick"))],
        ..lasting("Slow", 5.0)
    };
    let effects = vec![slow, queued(lasting("Next", 5.0))];
    let (mut world, entity) = world(content(effects));
    let current = |world: &World| {
        let view = view(world, entity).unwrap();
        view.current(AttributeId::of(HEALTH)).unwrap()
    };
    let left_out = hit(&mut world, entity, "Slow");
    let kept = hit(&mut world, entity, "Slow");
    let first = hit(&mut world, entity, "Next");
    let second = hit(&mut world, entity, "Next");

    let mut without = |handles: &[Handle]| capture_without(&mut world, entity, WALKER, handles);
    let document = without(&[left_out, second]).unwrap();
    let handles: Vec<Digits> = document.active_effects.iter().map(|r| r.handle).collect();
    let all = without(&[]).unwrap().active_effects;
    assert_eq!(all.len(), 4);
    // The second and the third of them.
    assert_eq!(handles, [all[1].handle, all[2].handle]);
    assert_eq!(document.active_effects[0].grant_handles.len(), 1);
    // One of two halvings is left.
    assert_eq!(
        document.attribute_sets[0].attributes[0].current_value,
        Some(5e5)
    );
    // Nothing would ever start the one that waits.
    let refused = without(&[first]).unwrap_err();
    assert!(matches!(refused, CaptureError::Refused(_)), "{refused}");

    // The world still has them all.
    assert_eq!(current(&world), 2.5e5);
    assert_eq!(view(&world, entity).unwrap().grants().len(), 2);
    // And the document loads.
    restore(&mut world, entity, WALKER, &document).unwrap();
    assert_eq!(current(&world), 5e5);
    assert_eq!(view(&world, entity).unwrap().grants()[0].source, Some(kept));
}

fn attribute<'d>(document: &'d mut Snapshot, name: &str) -> &'d mut SavedAttribute {
    let sets = document.attribute_sets.iter_mut();
    let mut attributes = sets.flat_map(|s| s.attributes.iter_mut());
    attributes.find(|a| a.name == name).unwrap()
}

/// JSON readers may lose the sign of a zero, so a document has none. Here a base is a negative
/// zero, and so is a Current Value.
#[test]
fn a_document_has_no_negative_zero() {
    let void = EffectDef {
        modifiers: vec![Modifier {
            attribute: AttributeId::of(HEALTH),
            operation: Operation::Override,
            magnitude: Magnitude::Value(-0.0),
            channel: None,
        }],
        ..lasting("Void", 9.0)
    };
    let (mut world, entity) = world(content(vec![void]));
    hit(&mut world, entity, "Void");
    let mut document = capture(&mut world, entity, WALKER).unwrap();
    attribute(&mut document, "MaxHealth").base_value = -0.0;
    for attribute in document
        .attribute_sets
        .iter_mut()
        .flat_map(|s| &mut s.attributes)
    {
        attribute.current_value = None;
    }
    restore(&mut world, entity, WALKER, &document).unwrap();
    let current = view(&world, entity)
        .unwrap()
        .current(AttributeId::of(HEALTH));
    assert!(current.unwrap().is_sign_negative());
    let mut saved = capture(&mut world, entity, WALKER).unwrap();
    let max = attribute(&mut saved, "MaxHealth");
    assert!(max.base_value.is_sign_positive());
    let health = attribute(&mut saved, HEALTH).current_value.unwrap();
    assert_eq!(health, 0.0);
    assert!(health.is_sign_positive());
}

/// With one controller the detail names the attribute. With several only one is wrong for each.
#[test]
fn an_unknown_attribute_is_named_if_there_is_one_controller() {
    let (mut world, entity) = world(content(vec![]));
    let mut document = capture(&mut world, entity, WALKER).unwrap();
    attribute(&mut document, "MaxHealth").name = "Stamina".into();
    let refused = restore(&mut world, entity, WALKER, &document).unwrap_err();
    assert_eq!(refused.reason, Reason::UnknownReference);
    assert_eq!(refused.detail, "the attribute `Stamina` doesn't exist");

    let document = empty_document(vec![saved_set("Vitals", &[HEALTH, "Stamina"])]);
    let refused = advance(&three_controllers(vec![]), &document, 1.0, None).unwrap_err();
    assert_eq!(refused.reason, Reason::UnknownReference);
    assert_eq!(refused.detail, "no controller has all of its attributes");
}

/// UGAS §14.4.1: `periodElapsed` is below the period. At the period the execution was due.
#[test]
fn a_record_at_its_whole_period_is_refused() {
    let (mut world, entity, mut document) = full();
    let mut records = document.active_effects.iter_mut();
    let burn = records.find(|r| r.effect_class == "Burn").unwrap();
    burn.periodic_state.as_mut().unwrap().period_elapsed = 1.0;
    let refused = restore(&mut world, entity, WALKER, &document).unwrap_err();
    assert_eq!(refused.reason, Reason::ContentMismatch);
    assert_eq!(refused.detail, "`Burn` is further than its period");
}

/// The first execution of a period longer than the clock never comes, but nothing that ran is lost.
#[test]
fn a_period_longer_than_the_clock_is_saved_before_it_executes() {
    let endless = EffectDef {
        duration: Duration::Infinite,
        ..burn("Age", 1.0, 4e9)
    };
    let (mut world, entity) = world(content(vec![endless]));
    hit(&mut world, entity, "Age");
    go_to(&mut world, 1.0);
    let document = capture(&mut world, entity, WALKER).unwrap();
    let state = document.active_effects[0].periodic_state.unwrap();
    assert_eq!(state.execution_count, 0);
    restore(&mut world, entity, WALKER, &document).unwrap();
}

/// The ranks of restored effects are used up: an effect applied later goes after them, also on an
/// entity that comes first.
#[test]
fn an_effect_applied_after_a_load_comes_after_the_restored_one() {
    let (mut world, first) = world(content(vec![burn("Burn", 9.0, 1.0)]));
    let second = spawn(&mut world);
    hit(&mut world, second, "Burn");
    let document = capture(&mut world, second, WALKER).unwrap();
    restore(&mut world, second, WALKER, &document).unwrap();
    hit(&mut world, first, "Burn");
    world.resource_mut::<Events>().take();
    go_to(&mut world, 1.5);
    let events = world.resource_mut::<Events>().take();
    let targets: Vec<_> = events.iter().map(|e| e.target).collect();
    assert_eq!(targets, [second, first]);
}

/// UGAS §14.4.1: a Current Value may differ by a small part of itself, also if that is more than the
/// absolute tolerance.
#[test]
fn a_large_current_value_may_differ_by_a_small_part() {
    let (mut world, entity) = world(content(vec![]));
    let mut document = capture(&mut world, entity, WALKER).unwrap();
    let health = attribute(&mut document, HEALTH);
    assert_eq!(health.current_value, Some(1e6));
    health.current_value = Some(1e6 + 1e-4);
    restore(&mut world, entity, WALKER, &document).unwrap();
    attribute(&mut document, HEALTH).current_value = Some(1e6 + 1e-2);
    let refused = restore(&mut world, entity, WALKER, &document).unwrap_err();
    assert_eq!(refused.reason, Reason::ValueMismatch);
}

/// Two active records may not share an activation order. Waiting ones have none.
#[test]
fn two_records_with_the_same_activation_order_are_malformed() {
    let (mut world, entity, mut document) = full();
    let records = document.active_effects.iter_mut();
    let active = records.filter(|r| r.execution_policy_state.is_none_or(|s| s.queue_index == 0));
    let mut count = 0;
    for record in active {
        record.activation_order = Some(1);
        count += 1;
    }
    assert!(count >= 2);
    let refused = restore(&mut world, entity, WALKER, &document).unwrap_err();
    assert_eq!(refused.reason, Reason::Malformed);
    assert_eq!(
        refused.detail,
        "the activation orders don't go up, or some are missing"
    );
}

#[test]
fn each_capture_error_says_what_went_wrong() {
    let (_, entity) = world(content(vec![]));
    let missing = MissingContent::Input(InputId::of("Lost"));
    let overflow = Overflow {
        target: entity,
        effect: EffectId::of("Burn"),
        attribute: AttributeId::of(HEALTH),
    };
    let refused = Refused {
        reason: Reason::NotSupported,
        detail: "not yet".into(),
    };
    for (error, text) in [
        (
            CaptureError::NoController,
            "the entity has no controller".into(),
        ),
        (CaptureError::Missing(missing), missing.to_string()),
        (CaptureError::Overflow(overflow), overflow.to_string()),
        (
            CaptureError::Refused(refused.clone()),
            "NotSupported: not yet".into(),
        ),
    ] {
        assert_eq!(error.to_string(), text);
    }
    assert_eq!(refused.to_string(), "NotSupported: not yet");
    assert!(missing.to_string().starts_with("the content lacks "));
    assert!(
        overflow
            .to_string()
            .starts_with("a Base Value would not be finite")
    );
}

/// The highest `executionCount` is well formed. Then the clock can't reach the next execution.
#[test]
fn the_highest_execution_count_is_not_malformed() {
    let (mut world, entity, mut document) = full();
    burn_count(&mut document, LIMIT);
    let refused = restore(&mut world, entity, WALKER, &document).unwrap_err();
    assert_eq!(refused.reason, Reason::ClockMismatch, "{refused}");
    burn_count(&mut document, LIMIT + 1);
    let refused = restore(&mut world, entity, WALKER, &document).unwrap_err();
    assert_eq!(refused.reason, Reason::Malformed, "{refused}");
}

fn burn_count(document: &mut Snapshot, count: u64) {
    let mut records = document.active_effects.iter_mut();
    let burn = records.find(|r| r.effect_class == "Burn").unwrap();
    burn.periodic_state.as_mut().unwrap().execution_count = count;
}

/// UGAS §14.2 and §14.3.3: where the clock has stopped, it tells no executions apart. A capture
/// there would write what no load takes, and a load there would put an effect where it can't run.
#[test]
fn nothing_periodic_is_saved_or_loaded_where_the_clock_has_stopped() {
    // Its period is long, so that it executes only three times before the clock stops.
    let endless = || {
        content(vec![EffectDef {
            duration: Duration::Infinite,
            ..burn("Burn", 1.0, 1e9)
        }])
    };
    let stopped = Time::from_seconds(1e18).unwrap();
    let (mut live, entity) = world(endless());
    hit(&mut live, entity, "Burn");
    let document = capture(&mut live, entity, WALKER).unwrap();
    kepler_ugas::advance(&mut live, stopped).unwrap();
    let Err(CaptureError::Refused(refused)) = capture(&mut live, entity, WALKER) else {
        panic!("a capture where the clock has stopped");
    };
    assert_eq!(refused.reason, Reason::ClockMismatch, "{refused}");

    let (mut early, entity) = world(endless());
    restore(&mut early, entity, WALKER, &document).unwrap();
    let (mut late, entity) = world(endless());
    kepler_ugas::advance(&mut late, stopped).unwrap();
    let refused = restore(&mut late, entity, WALKER, &document).unwrap_err();
    assert_eq!(refused.reason, Reason::ClockMismatch, "{refused}");
}

/// UGAS §14.3.3: a record of a period that the clock doesn't tell apart is refused, active or
/// waiting. The content may have shortened it since the save.
#[test]
fn a_record_of_a_period_too_short_is_refused() {
    let (_, _, mut document) = full();
    // Else it is further than the shorter period: `content-mismatch` comes first.
    for state in document
        .active_effects
        .iter_mut()
        .filter_map(|r| r.periodic_state.as_mut())
    {
        state.period_elapsed = 0.0;
    }
    let shortest = Time::MIN_PERIOD.seconds();
    for name in ["Burn", "Chain"] {
        let mut effects = one_of_everything();
        for effect in effects.iter_mut().filter(|e| e.name == name) {
            effect.period.as_mut().unwrap().seconds = shortest / 2.0;
        }
        let (mut world, entity) = world(content(effects.clone()));
        let refused = restore(&mut world, entity, WALKER, &document).unwrap_err();
        assert_eq!(refused.reason, Reason::ClockMismatch, "{name}: {refused}");
        let refused = advance(&content(effects), &document, 1.0, None).unwrap_err();
        assert_eq!(refused.reason, Reason::ClockMismatch, "{name}: {refused}");
    }
}
