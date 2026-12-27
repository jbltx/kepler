//! What the corpus doesn't show of save documents.

use kepler_ecs::{Entity, World};
use kepler_math::Pcg32;
use kepler_ugas::content::{
    AbilityGrant, AttributeDef, AttributeSet, Bound, Calculation, Change, Content, ControllerDef,
    Definitions, Duration, EffectDef, ExecutionPolicy, Magnitude, Modifier, Operation, Period, Tag,
};
use kepler_ugas::save::{
    CaptureError, Digits, Reason, Refused, SavedRegion, Snapshot, advance, capture, restore,
};
use kepler_ugas::{
    AbilityId, AttributeId, ControllerId, EffectId, EffectSpec, EventKind, Events, Handle, InputId,
    MissingContent, TagId, Time, add_controller, apply, grant, install, view,
};
use serde_json::{Value, json};
use std::sync::Arc;

const HERO: &str = "hero";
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
            name: "GC_Hero".into(),
            attribute_sets: vec![
                set("Vitals", vec![attribute(HEALTH, Some(max))]),
                set("Limits", vec![attribute("MaxHealth", None)]),
            ],
            ..ControllerDef::default()
        }],
        abilities: vec!["Kick".into()],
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
    add_controller(world, entity, ControllerId::of("GC_Hero"), 42).unwrap();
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
            let document = capture(&mut old, entity, HERO).unwrap();
            take(&old);
            go_to(&mut old, length * 2.0);
            let expected = take(&old);

            // The clock of the new world is younger than the effect.
            let (mut new, entity) = world(content(effects()));
            restore(&mut new, entity, HERO, &document).unwrap();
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
        let mut document = capture(&mut world, entity, HERO).unwrap();
        let mut count = 0;
        while !document.active_effects.is_empty() {
            let step = advance(&content, &document, 1.0 / 60.0, None).unwrap();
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
    let document = capture(&mut world, entity, HERO).unwrap();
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
        let document = capture(&mut world, entity, HERO).unwrap();
        let names: Vec<_> = document.active_effects.iter().collect();
        let names: Vec<_> = names.iter().map(|r| r.effect_class.as_str()).collect();
        assert_eq!(names, ["B", "A", "B", "A", "A"]);
        if reload {
            restore(&mut world, entity, HERO, &document).unwrap();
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
    let document = capture(&mut world, first, HERO).unwrap();
    restore(&mut world, first, HERO, &document).unwrap();
    world.resource_mut::<Events>().take();
    go_to(&mut world, 1.5);
    let events = world.resource_mut::<Events>().take();
    let targets: Vec<_> = events.iter().map(|e| e.target).collect();
    assert_eq!(targets, [second, first]);
}

/// A document with one of everything.
fn full() -> (World, Entity, Snapshot) {
    let effects = vec![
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
    ];
    let (mut world, entity) = world(content(effects));
    let kick = AbilityGrant {
        input: Some(InputId::of("Fire")),
        ..AbilityGrant::new(AbilityId::of("Kick"))
    };
    grant(&mut world, entity, kick).unwrap();
    for name in ["Burn", "Chain", "Chain", "Hail", "Hail", "Boots"] {
        hit(&mut world, entity, name);
    }
    go_to(&mut world, 1.5);
    let document = capture(&mut world, entity, HERO).unwrap();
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
                region: "Lava".into(),
                applied_effects: vec![Digits(99)],
            }];
        },
    ];
    for (n, bad) in malformed.iter().enumerate() {
        let (mut world, entity, mut document) = full();
        bad(&mut document);
        let before = world.save().unwrap();
        let refused = restore(&mut world, entity, HERO, &document).unwrap_err();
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
                region: "Lava".into(),
                applied_effects: vec![],
            }];
        }),
        (Reason::NotSupported, |d| {
            d.active_effects[0].instigator = Some("wizard".into());
        }),
        (Reason::NotSupported, |d| {
            d.active_effects[0].instigator = None;
        }),
        (Reason::NotSupported, |d| {
            d.active_effects[0].source_ability = Some("Kick".into());
        }),
        (Reason::UnknownReference, |d| {
            d.granted_abilities[0].input_id = Some("Jump".into());
        }),
        // It would never execute again.
        (Reason::NotSupported, |d| {
            let state = d.active_effects[0].periodic_state.as_mut();
            state.unwrap().execution_count = 1 << 61;
        }),
    ];
    for (n, (reason, bad)) in cases.iter().enumerate() {
        let (mut world, entity, mut document) = full();
        bad(&mut document);
        let before = world.save().unwrap();
        let refused = restore(&mut world, entity, HERO, &document).unwrap_err();
        assert_eq!(refused.reason, *reason, "{n}: {refused}");
        assert!(world.save().unwrap() == before, "{n}: {refused}");
    }
}

#[test]
fn a_document_needs_an_entity_with_a_controller() {
    let (mut world, entity, document) = full();
    let bare = world.spawn();
    let refused = restore(&mut world, bare, HERO, &document).unwrap_err();
    assert_eq!(refused.reason, Reason::UnknownReference);
    let error = capture(&mut world, bare, HERO).unwrap_err();
    assert_eq!(error, CaptureError::NoController);
    restore(&mut world, entity, HERO, &document).unwrap();
    assert_eq!(capture(&mut world, entity, HERO), Ok(document));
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
    let grant_of = |ability, input| AbilityGrant {
        input: Some(InputId::of(input)),
        ..AbilityGrant::new(AbilityId::of(ability))
    };
    for (ability, missing) in [
        (
            grant_of("Lost", "Fire"),
            MissingContent::Ability(AbilityId::of("Lost")),
        ),
        (
            grant_of("Kick", "Lost"),
            MissingContent::Input(InputId::of("Lost")),
        ),
    ] {
        let (mut world, entity) = world(content(vec![]));
        grant(&mut world, entity, ability).unwrap();
        let error = capture(&mut world, entity, HERO).unwrap_err();
        assert_eq!(error, CaptureError::Missing(missing));
    }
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
        let document = capture(&mut world, entity, HERO).unwrap();
        restore(&mut world, entity, HERO, &document).unwrap();
        let before = advance(
            &content(vec![endless()]),
            &document,
            period.next_down(),
            None,
        );
        let before = before.unwrap().document;
        restore(&mut world, entity, HERO, &before).unwrap();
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
