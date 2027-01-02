use kepler_ecs::{Entity, Resource, Schedule, World};
use kepler_math::Pcg32;
use kepler_ugas::content::{
    AbilityDef, AbilityGrant, Affiliation, AttributeDef, AttributeSet, Bound, Calculation, Change,
    Content, ControllerDef, CurveDef, Definitions, Duration, EffectDef, ExecutionPolicy, Magnitude,
    Modifier, Operation, OverflowPolicy, Period, Tag, Task,
};
use kepler_ugas::{
    AbilityId, Anchor, AttributeId, ControllerId, CurveId, EffectId, EffectSpec, InputId, TagId,
    add_controller, apply, install, remove, trigger, view,
};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;
use std::sync::Arc;

/// Who fights, oldest first, and what the scene remembers between ticks.
#[derive(Serialize, Deserialize)]
struct Script {
    random: Pcg32,
    units: Vec<Entity>,
}

impl Resource for Script {
    const NAME: &str = "scenes.effects";
}

const ATTRIBUTES: [&str; 4] = ["Health", "MaxHealth", "Mana", "Power"];

/// Those that the script applies. Abilities and other effects apply the rest.
const APPLIED: [&str; 11] = [
    "Hit", "Heal", "Weaken", "Burn", "Poison", "Haste", "Bless", "Curse", "Cleanse", "Regrow",
    "Boots",
];

/// Damage that is rolled.
#[derive(Debug)]
struct Roll;

impl Calculation for Roll {
    fn execute(&self, random: &mut Pcg32) -> Vec<Change> {
        let roll = random.next_int(1, 7).expect("six numbers");
        vec![Change {
            attribute: AttributeId::of("Health"),
            operation: Operation::Add,
            magnitude: -f64::from(roll) / 3.0,
        }]
    }
}

fn change(attribute: &str, operation: Operation, value: f64) -> Modifier {
    Modifier {
        attribute: AttributeId::of(attribute),
        operation,
        magnitude: Magnitude::Value(value),
        channel: None,
    }
}

fn effect(name: &str, modifiers: Vec<Modifier>) -> EffectDef {
    EffectDef {
        name: name.into(),
        modifiers,
        ..EffectDef::default()
    }
}

fn lasting(name: &str, seconds: f64, modifiers: Vec<Modifier>) -> EffectDef {
    EffectDef {
        duration: Duration::HasDuration(Magnitude::Value(seconds)),
        ..effect(name, modifiers)
    }
}

fn every(seconds: f64) -> Option<Period> {
    Some(Period {
        seconds,
        execute_on_application: true,
    })
}

/// Each kind of duration, policy and operation at least once. The numbers have no exact value in
/// binary, so each step rounds.
fn effects() -> Vec<EffectDef> {
    use Operation::{Add, AddPost, Multiply, Override};
    let debuff = || vec![Tag::new("Debuff.Any")];
    vec![
        effect(
            "Hit",
            vec![Modifier {
                magnitude: Magnitude::Curve {
                    curve: CurveId::of("DamageByLevel"),
                    factor: -1.1,
                },
                ..change("Health", Add, 0.0)
            }],
        ),
        effect("Heal", vec![change("Health", Add, 17.3)]),
        effect("Weaken", vec![change("Health", Multiply, 0.97)]),
        EffectDef {
            period: every(0.35),
            granted_tags: debuff(),
            max_instances: Some(4),
            overflow_policy: OverflowPolicy::RefreshDuration,
            ..lasting("Burn", 3.1, vec![change("Health", Add, -1.7)])
        },
        EffectDef {
            period: every(0.5),
            calculations: vec![Arc::new(Roll)],
            granted_tags: debuff(),
            execution_policy: ExecutionPolicy::RunInSequence,
            max_instances: Some(5),
            ..lasting("Poison", 1.7, vec![])
        },
        EffectDef {
            execution_policy: ExecutionPolicy::RunInMerge,
            ..lasting("Haste", 2.3, vec![change("Power", AddPost, 0.7)])
        },
        EffectDef {
            duration: Duration::Infinite,
            max_instances: Some(3),
            overflow_policy: OverflowPolicy::ReplaceOldest,
            ..effect(
                "Bless",
                vec![
                    change("Power", Multiply, 1.07),
                    Modifier {
                        channel: Some("Buff".into()),
                        ..change("MaxHealth", Multiply, 1.13)
                    },
                ],
            )
        },
        EffectDef {
            priority: 1,
            granted_tags: debuff(),
            expiration_effects: vec![EffectId::of("Hit")],
            ..lasting("Curse", 4.1, vec![change("Power", Override, 0.3)])
        },
        EffectDef {
            remove_effects_with: vec![TagId::of("Debuff")],
            ..effect("Cleanse", vec![change("Mana", Add, 3.3)])
        },
        EffectDef {
            period: every(1.0 / 7.0),
            ..lasting(
                "Regrow",
                2.9,
                vec![change("Mana", Add, 0.9), change("Health", Add, 0.3)],
            )
        },
        EffectDef {
            granted_abilities: vec![AbilityGrant {
                input: Some(InputId::of("Fire")),
                ..AbilityGrant::new(AbilityId::of("Kick"))
            }],
            max_instances: Some(1),
            ..lasting("Boots", 5.3, vec![])
        },
        effect("Cost", vec![change("Mana", Add, -12.1)]),
        EffectDef {
            granted_tags: vec![Tag::new("Cooldown.Bolt")],
            ..lasting("Cooldown", 1.3, vec![])
        },
    ]
}

fn content() -> Content {
    let attribute = |name: &str, base, max| AttributeDef {
        name: name.into(),
        base,
        min: Some(Bound::Value(0.0)),
        max,
    };
    let to_target = |effect: &str| Task::ApplyEffectToTarget {
        effect: EffectId::of(effect),
        max_range: Some(9.0),
        affiliation: Some(Affiliation::Hostile),
        require: vec![],
        exclude: vec![],
    };
    let controller = |team: &str| ControllerDef {
        name: team.into(),
        attribute_sets: vec![AttributeSet {
            name: "Stats".into(),
            attributes: vec![
                attribute(
                    "Health",
                    90.1,
                    Some(Bound::Attribute(AttributeId::of("MaxHealth"))),
                ),
                attribute("MaxHealth", 100.0, None),
                attribute("Mana", 50.0, Some(Bound::Value(100.0))),
                attribute("Power", 1.1, None),
            ],
        }],
        abilities: vec![AbilityGrant {
            input: Some(InputId::of("Fire")),
            ..AbilityGrant::new(AbilityId::of("Bolt"))
        }],
        team: Some(team.into()),
        ..ControllerDef::default()
    };
    Content::new(Definitions {
        effects: effects(),
        controllers: vec![controller("Red"), controller("Blue")],
        curves: vec![CurveDef {
            name: "DamageByLevel".into(),
            points: vec![(1.0, 5.3), (5.0, 11.9), (10.0, 14.7)],
        }],
        abilities: vec![
            AbilityDef {
                name: "Bolt".into(),
                cost: Some(EffectId::of("Cost")),
                cooldown: Some(EffectId::of("Cooldown")),
                tasks: vec![
                    Task::WaitDelay(0.21),
                    to_target("Hit"),
                    Task::WaitDelay(0.4),
                    to_target("Burn"),
                ],
                ..AbilityDef::default()
            },
            AbilityDef {
                name: "Kick".into(),
                tasks: vec![to_target("Weaken")],
                ..AbilityDef::default()
            },
        ],
        inputs: vec!["Fire".into()],
    })
    .expect("the content is valid")
}

#[cfg(test)]
pub fn count() -> usize {
    effects().len()
}

pub fn empty() -> (World, Schedule) {
    let mut world = World::new();
    install(&mut world, Arc::new(content()));
    world.set_resource(Script {
        random: Pcg32::new(42, 7),
        units: vec![],
    });
    let mut schedule = Schedule::new();
    schedule
        .add("script", script)
        .add("effects", kepler_ugas::tick);
    (world, schedule)
}

pub fn fill(world: &mut World) {
    (0..8).for_each(|_| spawn(world));
}

/// The values with all active effects. The state only has what they are made from.
pub fn values(world: &World) -> Vec<u64> {
    let units = &world.resource::<Script>().units;
    let views = units.iter().map(|unit| view(world, *unit).expect("a unit"));
    views
        .flat_map(|view| ATTRIBUTES.map(|name| view.current(AttributeId::of(name))))
        .map(|value| value.expect("each unit has it").to_bits())
        .collect()
}

fn below(world: &World, n: u32) -> u32 {
    let mut script = world.resource_mut::<Script>();
    let random = script
        .random
        .next_int(0, n.into())
        .expect("n is above zero");
    random.unsigned_abs()
}

fn spawn(world: &mut World) {
    let unit = world.spawn();
    let team = ["Red", "Blue"][below(world, 2) as usize];
    let seed = below(world, 1000).into();
    add_controller(world, unit, ControllerId::of(team), seed).expect("the content has it");
    let position = [0; 3].map(|_| f64::from(below(world, 80)) / 10.0);
    world.insert(unit, Anchor { position });
    world.resource_mut::<Script>().units.push(unit);
}

fn anybody(world: &World) -> Entity {
    let at = below(world, 8) as usize;
    world.resource::<Script>().units[at]
}

fn script(world: &mut World) {
    if world.tick() % 400 == 399 {
        let oldest = world.resource_mut::<Script>().units.remove(0);
        world.despawn(oldest);
        spawn(world);
    }
    if below(world, 6) == 0 {
        let unit = anybody(world);
        let effect = APPLIED[below(world, 11) as usize];
        let level = NonZeroU32::MIN.saturating_add(below(world, 10));
        let spec = EffectSpec {
            level,
            ..EffectSpec::new(EffectId::of(effect))
        };
        // Some have too many instances already. That is a part of the scene.
        let _ = apply(world, unit, spec);
    }
    if below(world, 25) == 0 {
        // An ability that can't start is a part of it too.
        let unit = anybody(world);
        trigger(world, unit, InputId::of("Fire"), None);
    }
    if below(world, 90) == 0 {
        let unit = anybody(world);
        let oldest = view(world, unit).expect("a unit").handles().next();
        if let Some(handle) = oldest {
            remove(world, unit, handle).expect("finite numbers");
        }
    }
}
