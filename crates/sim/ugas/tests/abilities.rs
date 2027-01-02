//! The yard demo's spark, and what the corpus doesn't show of abilities.

use kepler_ecs::{Entity, Schedule, World};
use kepler_math::Pcg32;
use kepler_ugas::content::{
    AbilityDef, AbilityGrant, Affiliation, AttributeDef, AttributeSet, Bound, Calculation, Change,
    Content, ControllerDef, CurveDef, Definitions, Duration, EffectDef, Magnitude, Modifier,
    Operation, Period, Tag, Task,
};
use kepler_ugas::save::{CaptureError, Reason, Snapshot, capture, restore};
use kepler_ugas::{
    AbilityEventKind as Kind, AbilityId, Anchor, AttributeId, ControllerId, CurveId, EffectId,
    EffectSpec, EventKind, Events, GrantHandle, InputId, MissingContent, NotActivated, Rejected,
    TagId, TeamId, Time, Unfit, activate, activate_by_name, add_controller, apply, cancel, grant,
    install, remove, set_team, trigger, ungrant, view,
};
use std::num::NonZeroU32;
use std::sync::Arc;

const WALKER: &str = "GC_PlayerCharacter";
const DUMMY: &str = "GC_Dummy";
const SPARK: &str = "SparkAbility";
const COOLDOWN: &str = "Cooldown.Ability.Spark";

fn add(attribute: &str, magnitude: f64) -> Modifier {
    Modifier {
        attribute: AttributeId::of(attribute),
        operation: Operation::Add,
        magnitude: Magnitude::Value(magnitude),
        channel: None,
    }
}

fn instant(name: &str, attribute: &str, magnitude: f64) -> EffectDef {
    EffectDef {
        name: name.into(),
        modifiers: vec![add(attribute, magnitude)],
        ..EffectDef::default()
    }
}

fn lasting(name: &str, seconds: f64, tag: &str) -> EffectDef {
    EffectDef {
        name: name.into(),
        duration: Duration::HasDuration(Magnitude::Value(seconds)),
        granted_tags: vec![Tag::new(tag)],
        ..EffectDef::default()
    }
}

fn to_target(effect: &str) -> Task {
    Task::ApplyEffectToTarget {
        effect: EffectId::of(effect),
        max_range: None,
        affiliation: None,
        require: vec![],
        exclude: vec![],
    }
}

fn to_owner(effect: &str) -> Task {
    Task::ApplyEffectToOwner(EffectId::of(effect))
}

/// The ability of an example in `gates/ugas/schemas/examples`, with neutral names.
fn spark() -> AbilityDef {
    let ids = |names: &[&str]| names.iter().map(|n| TagId::of(n)).collect();
    let tags = |names: &[&str]| names.iter().map(|n| Tag::new(n)).collect();
    AbilityDef {
        name: SPARK.into(),
        ability_tags: tags(&["Ability.Magic.Spark", "Ability.Offensive"]),
        required_tags: ids(&["State.CanCast"]),
        blocked_tags: ids(&[
            "State.Dead",
            "State.Silenced",
            "State.Stunned",
            "State.Disarmed.Magic",
        ]),
        owned_tags: tags(&["State.Casting", "State.Busy"]),
        cost: Some(EffectId::of("EnergyCostEffect_25")),
        cooldown: Some(EffectId::of("SparkCooldown_5s")),
        tasks: vec![
            Task::Presentation("PlayMontage".into()),
            Task::WaitDelay(0.5),
            Task::Presentation("SpawnProjectile".into()),
            Task::ApplyEffectToTarget {
                effect: EffectId::of("SimpleDamageEffect"),
                max_range: Some(20.0),
                affiliation: Some(Affiliation::Hostile),
                require: vec![],
                exclude: vec![],
            },
        ],
        ..AbilityDef::default()
    }
}

/// The controllers and effects of the same example, with neutral names.
fn yard() -> Definitions {
    let attribute = |name: &str, base, max| AttributeDef {
        name: name.into(),
        base,
        min: Some(Bound::Value(0.0)),
        max: Some(max),
    };
    let most = || Bound::Attribute(AttributeId::of("MaxHealth"));
    let sets = |health| {
        vec![AttributeSet {
            name: "Stats".into(),
            attributes: vec![
                attribute("Health", health, most()),
                attribute("MaxHealth", 100.0, Bound::Value(9999.0)),
                attribute("Energy", 100.0, Bound::Value(100.0)),
            ],
        }]
    };
    Definitions {
        effects: vec![
            instant("EnergyCostEffect_25", "Energy", -25.0),
            lasting("SparkCooldown_5s", 5.0, COOLDOWN),
            EffectDef {
                modifiers: vec![Modifier {
                    magnitude: Magnitude::Curve {
                        curve: CurveId::of("DamageByLevel"),
                        factor: -1.0,
                    },
                    ..add("Health", 0.0)
                }],
                cues: vec![Tag::new("GameplayCue.Character.Damage")],
                ..instant("SimpleDamageEffect", "Health", 0.0)
            },
            EffectDef {
                duration: Duration::Infinite,
                period: Some(Period {
                    seconds: 1.0,
                    execute_on_application: true,
                }),
                modifiers: vec![add("Health", -5.0)],
                effect_tags: vec![Tag::new("DamageType.Fire")],
                ..lasting("AcidBurnEffect", 1.0, "State.Debuff.Burning")
            },
        ],
        controllers: vec![
            ControllerDef {
                name: WALKER.into(),
                attribute_sets: sets(100.0),
                abilities: vec![AbilityGrant {
                    input: Some(InputId::of("Fire")),
                    ..AbilityGrant::new(AbilityId::of(SPARK))
                }],
                owned_tags: vec![Tag::new("State.Alive"), Tag::new("State.CanCast")],
                team: Some("Player".into()),
            },
            ControllerDef {
                name: DUMMY.into(),
                attribute_sets: sets(60.0),
                owned_tags: vec![Tag::new("State.Alive")],
                team: Some("Enemy".into()),
                ..ControllerDef::default()
            },
        ],
        curves: vec![CurveDef {
            name: "DamageByLevel".into(),
            points: vec![(1.0, 25.0), (5.0, 60.0), (10.0, 90.0)],
        }],
        abilities: vec![spark()],
        inputs: vec!["Fire".into()],
    }
}

struct Yard {
    world: World,
    walker: Entity,
    /// The first one is nearer.
    dummies: [Entity; 2],
}

fn spawn(world: &mut World, config: &str, position: [f64; 3]) -> Entity {
    let entity = world.spawn();
    add_controller(world, entity, ControllerId::of(config), 7).unwrap();
    world.insert(entity, Anchor { position });
    entity
}

fn play(definitions: Definitions) -> Yard {
    let content = Content::new(definitions).unwrap();
    assert_eq!(content.warnings(), []);
    let mut world = World::new();
    install(&mut world, Arc::new(content));
    let walker = spawn(&mut world, WALKER, [0.0, 0.0, 0.0]);
    let dummies = [[5.0, 0.0, 3.0], [-4.0, 0.0, 6.0]].map(|at| spawn(&mut world, DUMMY, at));
    Yard {
        world,
        walker,
        dummies,
    }
}

/// The yard with a walker who has one more ability, and nobody has any other effect than these.
fn with(effects: Vec<EffectDef>, abilities: Vec<AbilityDef>) -> Yard {
    let mut definitions = yard();
    let grants = abilities.iter().map(|a| AbilityId::of(&a.name));
    definitions.controllers[0]
        .abilities
        .extend(grants.map(AbilityGrant::new));
    definitions.effects.extend(effects);
    definitions.abilities.extend(abilities);
    play(definitions)
}

impl Yard {
    fn go_to(&mut self, seconds: f64) {
        kepler_ugas::advance(&mut self.world, at(seconds)).unwrap();
    }

    fn cast(&mut self, ability: &str) -> Result<GrantHandle, NotActivated> {
        activate_by_name(&mut self.world, self.walker, AbilityId::of(ability), None)
    }

    fn cast_at(&mut self, ability: &str, target: Entity) -> Result<GrantHandle, NotActivated> {
        let ability = AbilityId::of(ability);
        activate_by_name(&mut self.world, self.walker, ability, Some(target))
    }

    fn hit(&mut self, entity: Entity, effect: &str) -> kepler_ugas::Handle {
        let effect = EffectSpec::new(EffectId::of(effect));
        apply(&mut self.world, entity, effect).unwrap().handle
    }

    fn value(&self, entity: Entity, attribute: &str) -> f64 {
        let view = view(&self.world, entity).unwrap();
        view.current(AttributeId::of(attribute)).unwrap()
    }

    fn has(&self, entity: Entity, tag: &str) -> bool {
        let view = view(&self.world, entity).unwrap();
        view.tag_count(TagId::of(tag)) > 0
    }

    fn healths(&self) -> [f64; 2] {
        self.dummies.map(|dummy| self.value(dummy, "Health"))
    }

    fn is_active(&self, grant: GrantHandle) -> bool {
        view(&self.world, self.walker).unwrap().is_active(grant)
    }

    /// What abilities did since the last call.
    fn ability_events(&self) -> Vec<(Time, Kind)> {
        let events = self.world.resource_mut::<Events>().take_abilities();
        events.into_iter().map(|e| (e.at, e.kind)).collect()
    }

    fn effect_events(&self) -> Vec<(EffectId, EventKind)> {
        let events = self.world.resource_mut::<Events>().take();
        events.into_iter().map(|e| (e.effect, e.kind)).collect()
    }
}

fn at(seconds: f64) -> Time {
    Time::from_seconds(seconds).unwrap()
}

/// `playtests/cast-spark.json` of the yard sample, by 60 Hz ticks. With `reloads`, each tick
/// starts in a new world, loaded from a save.
fn cast_spark(reloads: bool) -> Vec<u64> {
    let Yard {
        mut world,
        walker,
        dummies,
    } = play(yard());
    let mut schedule = Schedule::new();
    schedule.add("ugas", kepler_ugas::tick);
    let mut hashes = vec![];
    for tick in 0..400 {
        if [6, 100, 310].contains(&tick) {
            let results = trigger(&mut world, walker, InputId::of("Fire"), None);
            let results: Vec<_> = results.into_iter().map(|(_, result)| result).collect();
            let expected = if tick == 100 {
                Err(NotActivated::OnCooldown)
            } else {
                Ok(())
            };
            assert_eq!(results, [expected], "{tick}");
        }
        if reloads {
            let save = world.save().unwrap();
            world = World::new();
            install(&mut world, Arc::new(Content::new(yard()).unwrap()));
            world.load(&save).unwrap();
            let expected = Time::from_ticks(world.tick());
            kepler_ugas::check(&world, Some(expected)).unwrap();
        }
        schedule.tick(&mut world).unwrap();
        hashes.push(world.hash().unwrap());

        let done = tick + 1;
        let value = |entity, name| {
            let view = view(&world, entity).unwrap();
            view.current(AttributeId::of(name)).unwrap()
        };
        let has = |tag| view(&world, walker).unwrap().tag_count(TagId::of(tag)) > 0;
        // What is due when a tick ends happens in the next one.
        let (casts, hits) = match done {
            ..=6 => (0.0, 0.0),
            7..37 => (1.0, 0.0),
            37..=310 => (1.0, 1.0),
            311..341 => (2.0, 1.0),
            _ => (2.0, 2.0),
        };
        assert_eq!(value(walker, "Energy"), 100.0 - 25.0 * casts, "{done}");
        assert_eq!(value(walker, "Health"), 100.0, "{done}");
        assert_eq!(value(dummies[0], "Health"), 60.0 - 25.0 * hits, "{done}");
        assert_eq!(value(dummies[1], "Health"), 60.0, "{done}");
        assert_eq!(has("State.Casting"), casts > hits, "{done}");
        let cools = (7..307).contains(&done) || done > 310;
        assert_eq!(has(COOLDOWN), cools, "{done}");
    }
    hashes
}

#[test]
fn the_walker_of_the_yard_casts_a_spark() {
    let hashes = cast_spark(false);
    assert_eq!(hashes, cast_spark(true));
}

#[test]
fn a_cast_tells_when_to_show_what() {
    let mut yard = play(yard());
    let grant = yard.cast(SPARK).unwrap();
    assert!(yard.is_active(grant));
    yard.go_to(1.0);
    assert!(!yard.is_active(grant));
    let events = yard.world.resource::<Events>().abilities().to_vec();
    assert!(
        events.iter().all(|e| {
            (e.owner, e.grant, e.ability) == (yard.walker, grant, AbilityId::of(SPARK))
        })
    );
    let hit = at(0.5);
    assert_eq!(
        yard.ability_events(),
        [
            (Time::ZERO, Kind::Activated),
            (Time::ZERO, Kind::Presentation(0)),
            (hit, Kind::Presentation(2)),
            (hit, Kind::Ended),
        ]
    );
}

/// From the cast to the last of the burn, on another entity than the caster.
#[test]
fn a_spark_can_burn() {
    let burn = EffectDef {
        period: Some(Period {
            seconds: 1.0,
            execute_on_application: false,
        }),
        modifiers: vec![add("Health", -4.0)],
        ..lasting("Burn", 3.0, "State.Debuff.Burning")
    };
    let scorch = AbilityDef {
        name: "Scorch".into(),
        tasks: vec![Task::WaitDelay(0.5), to_target("Burn")],
        ..AbilityDef::default()
    };
    let start = || {
        let mut yard = with(vec![burn.clone()], vec![scorch.clone()]);
        let far = yard.dummies[1];
        yard.cast_at("Scorch", far).unwrap();
        (yard, far)
    };
    let (mut yard, far) = start();
    for (seconds, health, burns) in [(0.4, 60.0, false), (2.6, 52.0, true), (9.0, 48.0, false)] {
        yard.go_to(seconds);
        assert_eq!(yard.healths(), [60.0, health], "{seconds}");
        assert_eq!(yard.has(far, "State.Debuff.Burning"), burns, "{seconds}");
        assert!(!yard.has(yard.walker, "State.Debuff.Burning"));
    }
    // All of it inside one call.
    let (mut yard, _) = start();
    yard.go_to(9.0);
    assert_eq!(yard.healths(), [60.0, 48.0]);
}

/// Each reason in its place among the checks, and none of them changes anything.
#[test]
fn an_ability_that_cannot_start_changes_nothing() {
    let guard = AbilityDef {
        name: "Guard".into(),
        block_abilities_with: vec![TagId::of("Ability.Magic")],
        tasks: vec![Task::WaitDelay(9.0)],
        ..AbilityDef::default()
    };
    let snipe = AbilityDef {
        name: "Snipe".into(),
        max_range: Some(5.0),
        target: Some(Affiliation::Hostile),
        ..AbilityDef::default()
    };
    // The cost is paid before the cooldown turns out to be impossible.
    let jinxed = AbilityDef {
        name: "Jinxed".into(),
        cost: Some(EffectId::of("EnergyCostEffect_25")),
        cooldown: Some(EffectId::of("Jinx")),
        ..AbilityDef::default()
    };
    let effects = vec![
        lasting("Stun", 9.0, "State.Stunned.Hard"),
        instant("Drain", "Energy", -80.0),
        EffectDef {
            blocked_tags: vec![TagId::of("State.Alive")],
            ..lasting("Jinx", 1.0, "Cooldown.Jinx")
        },
    ];
    let new = || {
        with(
            effects.clone(),
            vec![guard.clone(), snipe.clone(), jinxed.clone()],
        )
    };
    let refuse = |yard: &mut Yard, ability: &str, target, why| {
        let before = yard.world.save().unwrap();
        let owner = yard.walker;
        let result = activate_by_name(&mut yard.world, owner, AbilityId::of(ability), target);
        assert_eq!(result, Err(why));
        assert!(yard.world.save().unwrap() == before, "{why}");
    };

    let mut yard = new();
    refuse(&mut yard, "Punch", None, NotActivated::NotGranted);
    yard.cast(SPARK).unwrap();
    refuse(&mut yard, SPARK, None, NotActivated::Active);
    yard.go_to(1.0);
    refuse(&mut yard, SPARK, None, NotActivated::OnCooldown);

    let mut yard = new();
    let (walker, [near, far]) = (yard.walker, yard.dummies);
    yard.hit(walker, "Drain");
    refuse(&mut yard, SPARK, None, NotActivated::CantPay);
    yard.cast("Guard").unwrap();
    refuse(&mut yard, SPARK, None, NotActivated::BlockedByAbility);
    yard.hit(walker, "Stun");
    refuse(&mut yard, SPARK, None, NotActivated::BlockedTag);

    let ball = AbilityGrant::new(AbilityId::of(SPARK));
    let ball = grant(&mut yard.world, near, ball).unwrap();
    let result = activate(&mut yard.world, near, ball, None);
    assert_eq!(result, Err(NotActivated::MissingTag));

    refuse(&mut yard, "Snipe", Some(near), NotActivated::OutOfRange);
    refuse(&mut yard, "Snipe", Some(walker), NotActivated::WrongTarget);
    yard.world.insert(
        far,
        Anchor {
            position: [3.0, 4.0, 0.0],
        },
    );
    yard.cast_at("Snipe", far).unwrap();
    yard.world.despawn(far);
    refuse(&mut yard, "Snipe", Some(far), NotActivated::OutOfRange);

    let mut yard = new();
    let why = NotActivated::Rejected(Rejected::BlockedTag);
    refuse(&mut yard, "Jinxed", None, why);
    assert_eq!(yard.effect_events(), []);

    let mut yard = new();
    let (world, bare) = (&mut yard.world, yard.dummies[0]);
    world.remove::<Anchor>(bare);
    world.despawn(yard.walker);
    let result = activate(world, yard.walker, ball, None);
    assert_eq!(result, Err(NotActivated::NotGranted));
    assert_eq!(trigger(world, yard.walker, InputId::of("Fire"), None), []);
    assert!(!cancel(world, yard.walker, ball) && !cancel(world, bare, ball));
    assert!(!set_team(world, yard.walker, None));
}

/// Takes 1 to 60 energy, and adds as much to `MaxHealth`, which shows it without a clamp.
#[derive(Debug)]
struct Gamble;

impl Calculation for Gamble {
    fn execute(&self, random: &mut Pcg32) -> Vec<Change> {
        let stake = f64::from(random.next_int(1, 61).unwrap());
        let changes = [("Energy", -stake), ("MaxHealth", stake)];
        let changes = changes.map(|(attribute, magnitude)| Change {
            attribute: AttributeId::of(attribute),
            operation: Operation::Add,
            magnitude,
        });
        changes.to_vec()
    }
}

/// `View::affordable`, the check and the payment draw the same numbers, also after earlier casts.
#[test]
fn a_random_cost_is_the_one_that_was_shown() {
    let stake = EffectDef {
        modifiers: vec![],
        calculations: vec![Arc::new(Gamble)],
        ..instant("Stake", "Energy", 0.0)
    };
    let bet = AbilityDef {
        name: "Bet".into(),
        cost: Some(EffectId::of("Stake")),
        ..AbilityDef::default()
    };
    let mut yard = with(vec![stake], vec![bet]);
    let walker = yard.walker;
    for seed in 0..200 {
        add_controller(&mut yard.world, walker, ControllerId::of(WALKER), seed).unwrap();
        loop {
            let before = yard.world.save().unwrap();
            let stake = EffectSpec::new(EffectId::of("Stake"));
            let affordable = view(&yard.world, walker).unwrap().affordable(stake);
            let energy = yard.value(walker, "Energy");
            let result = yard.cast("Bet").map(|_| ());
            if !affordable {
                assert_eq!(result, Err(NotActivated::CantPay), "{seed}: {energy}");
                assert!(yard.world.save().unwrap() == before, "{seed}: {energy}");
                break;
            }
            assert_eq!(result, Ok(()), "{seed}: {energy}");
            // What was paid is what was checked: nothing had to be clamped.
            let paid = yard.value(walker, "MaxHealth") - 100.0;
            assert_eq!(
                yard.value(walker, "Energy"),
                100.0 - paid,
                "{seed}: {energy}"
            );
        }
    }
}

#[test]
fn every_reason_has_its_own_text() {
    let reasons = [
        NotActivated::NotGranted,
        NotActivated::Active,
        NotActivated::MissingTag,
        NotActivated::BlockedTag,
        NotActivated::BlockedByAbility,
        NotActivated::OnCooldown,
        NotActivated::CantPay,
        NotActivated::OutOfRange,
        NotActivated::WrongTarget,
        NotActivated::Rejected(Rejected::MissingTag),
        NotActivated::Rejected(Rejected::BlockedTag),
    ];
    let texts: std::collections::BTreeSet<_> = reasons.iter().map(ToString::to_string).collect();
    assert_eq!(texts.len(), reasons.len());
}

/// Something that lasts until its last task ends it.
fn channel(name: &str) -> AbilityDef {
    AbilityDef {
        name: name.into(),
        ability_tags: vec![Tag::new("Ability.Channel")],
        owned_tags: vec![Tag::new("State.Channeling")],
        cost: Some(EffectId::of("EnergyCostEffect_25")),
        tasks: vec![
            to_owner("Aura"),
            Task::WaitDelay(4.0),
            to_target("SimpleDamageEffect"),
            Task::RemoveEffectFromOwner(EffectId::of("Aura")),
        ],
        ..AbilityDef::default()
    }
}

#[test]
fn a_cancelled_ability_only_cleans_up() {
    let interrupt = AbilityDef {
        name: "Interrupt".into(),
        // It means itself too, but no ability cancels itself.
        ability_tags: vec![Tag::new("Ability.Channel.Not")],
        cancel_abilities_with: vec![TagId::of("Ability.Channel")],
        tasks: vec![Task::WaitDelay(1.0)],
        ..AbilityDef::default()
    };
    let effects = vec![lasting("Aura", 60.0, "State.Aura")];
    let mut yard = with(effects, vec![channel("Channel"), interrupt]);
    let walker = yard.walker;
    let channel = yard.cast("Channel").unwrap();
    yard.cast(SPARK).unwrap();
    assert!(yard.has(walker, "State.Aura") && yard.has(walker, "State.Channeling"));
    yard.ability_events();

    let interrupt = yard.cast("Interrupt").unwrap();
    assert!(!yard.is_active(channel) && yard.is_active(interrupt));
    assert!(!yard.has(walker, "State.Aura") && !yard.has(walker, "State.Channeling"));
    assert!(yard.has(walker, "State.Casting"), "the spark goes on");
    assert_eq!(yard.value(walker, "Energy"), 50.0, "nothing is paid back");
    let kinds: Vec<_> = yard.ability_events().into_iter().map(|e| e.1).collect();
    assert_eq!(kinds, [Kind::Activated, Kind::Cancelled]);
    yard.go_to(9.0);
    assert_eq!(yard.healths(), [35.0, 60.0], "only the spark hits");

    let channel = yard.cast("Channel").unwrap();
    assert!(cancel(&mut yard.world, walker, channel));
    assert!(!cancel(&mut yard.world, walker, channel));
    assert!(!yard.has(walker, "State.Aura"));
    let channel = yard.cast("Channel").unwrap();
    // This grant is of the configuration, and no effect holds it.
    assert!(ungrant(&mut yard.world, walker, channel));
    assert!(!yard.has(walker, "State.Aura") && !yard.has(walker, "State.Channeling"));
    assert_eq!(yard.cast("Channel"), Err(NotActivated::NotGranted));
}

/// UGAS §9.8 rule 4: the ability ends while its effect is still there, then the effect goes.
#[test]
fn an_ability_ends_with_the_effect_that_granted_it() {
    let staff = |name: &str| EffectDef {
        granted_abilities: vec![AbilityGrant::new(AbilityId::of("Channel"))],
        ..lasting(name, 2.0, "Item.Staff")
    };
    // It throws the staff away in the middle, so the hit doesn't come.
    let throw = AbilityDef {
        name: "Throw".into(),
        tasks: vec![
            Task::RemoveEffectFromOwner(EffectId::of("Rod")),
            to_target("SimpleDamageEffect"),
            Task::RemoveEffectFromOwner(EffectId::of("Aura")),
        ],
        ..AbilityDef::default()
    };
    let rod = EffectDef {
        granted_abilities: vec![AbilityGrant::new(AbilityId::of("Throw"))],
        ..lasting("Rod", 9.0, "Item.Rod")
    };
    let mut definitions = yard();
    let aura = lasting("Aura", 60.0, "State.Aura");
    definitions.effects.extend([staff("Staff"), rod, aura]);
    definitions.abilities.extend([channel("Channel"), throw]);
    let mut yard = play(definitions);
    let walker = yard.walker;

    for expires in [true, false] {
        let staff = yard.hit(walker, "Staff");
        let channel = yard.cast("Channel").unwrap();
        yard.effect_events();
        if expires {
            yard.go_to(3.0);
        } else {
            assert_eq!(remove(&mut yard.world, walker, staff), Ok(true));
        }
        let end = if expires {
            EventKind::Expired
        } else {
            EventKind::Removed
        };
        let events = yard.effect_events();
        let expected = [
            (EffectId::of("Aura"), EventKind::Removed),
            (EffectId::of("Staff"), end),
        ];
        assert_eq!(events, expected);
        assert!(!yard.is_active(channel) && !yard.has(walker, "State.Channeling"));
        assert_eq!(yard.cast("Channel"), Err(NotActivated::NotGranted));
    }

    yard.hit(walker, "Aura");
    yard.hit(walker, "Rod");
    yard.ability_events();
    yard.cast("Throw").unwrap();
    let kinds: Vec<_> = yard.ability_events().into_iter().map(|e| e.1).collect();
    assert_eq!(kinds, [Kind::Activated, Kind::Cancelled]);
    assert!(!yard.has(walker, "Item.Rod") && !yard.has(walker, "State.Aura"));
    assert_eq!(yard.healths(), [60.0, 60.0]);
}

/// UGAS §10.7 rule 8, for an execution and an expiry at once.
#[test]
fn a_wait_ends_before_the_effects_of_its_instant() {
    let shield = EffectDef {
        period: Some(Period {
            seconds: 0.5,
            execute_on_application: false,
        }),
        modifiers: vec![add("Energy", -1.0)],
        ..lasting("Shield", 1.0, "State.Shield")
    };
    let block = AbilityDef {
        name: "Block".into(),
        tasks: vec![
            to_owner("Shield"),
            // No wait at all.
            Task::WaitDelay(0.0),
            Task::WaitDelay(1.0),
            Task::RemoveEffectFromOwner(EffectId::of("Shield")),
        ],
        ..AbilityDef::default()
    };
    let mut yard = with(vec![shield], vec![block]);
    yard.cast("Block").unwrap();
    yard.go_to(5.0);
    assert_eq!(yard.value(yard.walker, "Energy"), 99.0);
    let shield = EffectId::of("Shield");
    let kinds = [EventKind::Applied, EventKind::Executed, EventKind::Removed];
    assert_eq!(yard.effect_events(), kinds.map(|kind| (shield, kind)));
}

/// Waits of one instant go on in the order they began, whoever waits.
#[test]
fn waits_keep_their_order_on_all_controllers() {
    let challenge = AbilityDef {
        name: "Challenge".into(),
        tasks: vec![Task::WaitDelay(1.0), to_target("Stun")],
        required_tags: vec![TagId::of("State.Alive")],
        ..AbilityDef::default()
    };
    let mut yard = with(vec![lasting("Stun", 9.0, "State.Stunned")], vec![challenge]);
    let (walker, dummy) = (yard.walker, yard.dummies[0]);
    let challenge = AbilityGrant::new(AbilityId::of("Challenge"));
    let of_dummy = grant(&mut yard.world, dummy, challenge).unwrap();
    activate(&mut yard.world, dummy, of_dummy, Some(walker)).unwrap();
    yard.cast_at("Challenge", dummy).unwrap();
    yard.go_to(1.5);
    let events = yard.world.resource::<Events>().as_slice().to_vec();
    let targets: Vec<_> = events.iter().map(|e| e.target).collect();
    assert_eq!(targets, [walker, dummy]);
}

#[test]
fn a_hit_that_fails_does_not_stop_the_ability() {
    let effects = vec![
        EffectDef {
            blocked_tags: vec![TagId::of("State.Alive")],
            ..instant("Smite", "Health", -50.0)
        },
        lasting("Glow", 1.0, "State.Glow"),
    ];
    let smite = AbilityDef {
        name: "Smite".into(),
        tasks: vec![to_target("Smite"), to_owner("Glow")],
        ..AbilityDef::default()
    };
    let mut yard = with(effects, vec![smite]);
    yard.cast("Smite").unwrap();
    let rejected = EventKind::Rejected(Rejected::BlockedTag);
    assert_eq!(
        yard.effect_events(),
        [
            (EffectId::of("Smite"), rejected),
            (EffectId::of("Glow"), EventKind::Applied)
        ]
    );
    assert_eq!(yard.healths(), [60.0, 60.0]);
}

#[test]
fn a_target_can_go_away_during_the_cast() {
    let mut yard = play(yard());
    let [near, far] = yard.dummies;
    let ball = yard.cast_at(SPARK, far).unwrap();
    yard.world.despawn(far);
    yard.go_to(1.0);
    assert!(!yard.is_active(ball));
    assert_eq!(yard.value(near, "Health"), 60.0, "nobody else is hit");

    // The hit looks at where they are then, not at the start.
    yard.go_to(6.0);
    yard.cast_at(SPARK, near).unwrap();
    let away = Anchor {
        position: [20.0, 0.0, 0.001],
    };
    yard.world.insert(near, away);
    yard.go_to(12.0);
    assert_eq!(yard.value(near, "Health"), 60.0);
    yard.cast(SPARK).unwrap();
    let edge = Anchor {
        position: [0.0, 12.0, 16.0],
    };
    yard.world.insert(near, edge);
    yard.go_to(18.0);
    assert_eq!(yard.value(near, "Health"), 35.0);
}

/// A range is measured from the caster, wherever it stands.
#[test]
fn a_range_starts_at_the_caster() {
    let mut yard = play(yard());
    let [near, far] = yard.dummies;
    for (entity, [x, y, z]) in [
        (yard.walker, [0.0, 0.0, 0.0]),
        (near, [5.0, 0.0, 3.0]),
        (far, [-4.0, 0.0, 6.0]),
    ] {
        let position = [x + 100.0, y - 40.0, z + 70.0];
        yard.world.insert(entity, Anchor { position });
    }
    yard.cast(SPARK).unwrap();
    yard.go_to(1.0);
    assert_eq!(yard.healths(), [35.0, 60.0]);
}

/// UGAS §10.8 rule 1: only a range or an affiliation of the ability itself stops the activation.
#[test]
fn a_target_can_be_gone_before_the_cast() {
    let doom = |name: &str, max_range, target| AbilityDef {
        name: name.into(),
        cost: Some(EffectId::of("EnergyCostEffect_25")),
        cooldown: Some(EffectId::of("Rest")),
        max_range,
        target,
        tasks: vec![
            to_target("SimpleDamageEffect"),
            Task::WaitDelay(0.5),
            to_target("SimpleDamageEffect"),
        ],
        ..AbilityDef::default()
    };
    let abilities = vec![
        doom("Near", Some(20.0), None),
        doom("Any", None, Some(Affiliation::Any)),
        doom("Free", None, None),
    ];
    let mut yard = with(vec![lasting("Rest", 5.0, "Cooldown.Rest")], abilities);
    let (walker, [near, gone]) = (yard.walker, yard.dummies);
    yard.world.despawn(gone);
    let before = yard.world.save().unwrap();
    for (ability, why) in [
        ("Near", NotActivated::OutOfRange),
        ("Any", NotActivated::WrongTarget),
    ] {
        assert_eq!(yard.cast_at(ability, gone), Err(why));
        assert!(yard.world.save().unwrap() == before, "{ability}");
    }

    let free = yard.cast_at("Free", gone).unwrap();
    assert!(yard.is_active(free));
    yard.go_to(1.0);
    assert!(!yard.is_active(free));
    assert_eq!(yard.value(walker, "Energy"), 75.0);
    assert!(yard.has(walker, "Cooldown.Rest"));
    assert_eq!(yard.value(near, "Health"), 60.0, "nobody else is hit");
}

#[test]
fn the_nearest_target_is_somewhere() {
    let poke = AbilityDef {
        name: "Poke".into(),
        tasks: vec![to_target("SimpleDamageEffect")],
        ..AbilityDef::default()
    };
    let far = [3e200, 0.0, 0.0];
    let nowhere = [f64::NAN, 0.0, 0.0];
    // Of the first and the second dummy, and who is hit.
    let cases = [
        (Some([1.0, 0.0, 0.0]), Some([0.0, 1.0, 0.0]), [35.0, 60.0]),
        (Some([1.1, 0.0, 0.0]), Some([0.0, 1.0, 0.0]), [60.0, 35.0]),
        (None, Some([0.0, 1.0, 0.0]), [60.0, 35.0]),
        (Some(nowhere), Some([0.0, 1.0, 0.0]), [60.0, 35.0]),
        (Some(nowhere), None, [60.0, 60.0]),
        (Some(far), None, [35.0, 60.0]),
    ];
    for (first, second, healths) in cases {
        let mut yard = with(vec![], vec![poke.clone()]);
        for (dummy, position) in yard.dummies.into_iter().zip([first, second]) {
            yard.world.remove::<Anchor>(dummy);
            if let Some(position) = position {
                yard.world.insert(dummy, Anchor { position });
            }
        }
        yard.cast("Poke").unwrap();
        assert_eq!(yard.healths(), healths, "{first:?} {second:?}");
    }

    // A named one can be nowhere, as long as there is no range.
    let mut yard = with(vec![], vec![poke]);
    yard.world.remove::<Anchor>(yard.walker);
    yard.cast("Poke").unwrap();
    assert_eq!(yard.healths(), [60.0, 60.0]);
    yard.cast_at("Poke", yard.dummies[1]).unwrap();
    assert_eq!(yard.healths(), [60.0, 35.0]);
}

/// UGAS §10.8: the tags drop a candidate before the nearest one is picked.
#[test]
fn the_tags_of_a_target_say_who_is_hit() {
    // What the first, nearer dummy and the second one hold, and who is hit with each filter.
    let (none, glass, thin) = (&[][..], &["Made.Glass"][..], &["Made.Glass.Thin"][..]);
    let cases = [
        // Of what is excluded: the nearer one is skipped, for a tag below it too.
        (none, none, none, glass, [35.0, 60.0]),
        (glass, none, none, glass, [60.0, 35.0]),
        (thin, none, none, glass, [60.0, 35.0]),
        (glass, none, none, thin, [35.0, 60.0]),
        (glass, glass, none, glass, [60.0, 60.0]),
        // Of what is required.
        (none, none, glass, none, [60.0, 60.0]),
        (none, glass, glass, none, [60.0, 35.0]),
        (none, thin, glass, none, [60.0, 35.0]),
        (glass, thin, thin, none, [60.0, 35.0]),
        // Of both.
        (thin, glass, glass, thin, [60.0, 35.0]),
    ];
    let hold = |yard: &mut Yard, dummy: usize, tags: &[&str]| {
        for tag in tags {
            yard.hit(yard.dummies[dummy], tag);
        }
    };
    for (first, second, require, exclude, healths) in cases {
        let ids = |tags: &[&str]| tags.iter().map(|tag| TagId::of(tag)).collect();
        let poke = AbilityDef {
            name: "Poke".into(),
            tasks: vec![Task::ApplyEffectToTarget {
                effect: EffectId::of("SimpleDamageEffect"),
                max_range: None,
                affiliation: Some(Affiliation::Hostile),
                require: ids(require),
                exclude: ids(exclude),
            }],
            ..AbilityDef::default()
        };
        let effects = ["Made.Glass", "Made.Glass.Thin"].map(|tag| lasting(tag, 9.0, tag));
        let mut yard = with(effects.to_vec(), vec![poke]);
        for (dummy, x) in yard.dummies.into_iter().zip([1.0, 2.0]) {
            let position = [x, 0.0, 0.0];
            yard.world.insert(dummy, Anchor { position });
        }
        hold(&mut yard, 0, first);
        hold(&mut yard, 1, second);
        yard.cast("Poke").unwrap();
        let case = format!("{first:?} {second:?}, {require:?} without {exclude:?}");
        assert_eq!(yard.healths(), healths, "{case}");

        // A named target is the only candidate: if its tags drop it, nobody is hit instead.
        let before = yard.healths();
        yard.cast_at("Poke", yard.dummies[0]).unwrap();
        let hit = if healths[0] == 35.0 { 25.0 } else { 0.0 };
        assert_eq!(
            yard.healths(),
            [before[0] - hit, before[1]],
            "{case}, named"
        );
    }
}

/// UGAS §17.2.
#[test]
fn an_affiliation_says_who_is_hit() {
    use Affiliation::{Allied, Any, ExcludeSelf, Hostile, Neutral, SelfOnly};
    let cases = [
        // The owner itself, the same team, another team, no team.
        (Any, [true, true, true, true]),
        (Allied, [true, true, false, false]),
        (Hostile, [false, false, true, false]),
        (Neutral, [false, false, false, true]),
        (SelfOnly, [true, false, false, false]),
        (ExcludeSelf, [false, true, true, true]),
    ];
    for (affiliation, expected) in cases {
        let poke = AbilityDef {
            name: "Poke".into(),
            target: Some(affiliation),
            ..AbilityDef::default()
        };
        let mut yard = with(vec![], vec![poke]);
        let (walker, [friend, stranger]) = (yard.walker, yard.dummies);
        let enemy = spawn(&mut yard.world, DUMMY, [9.0, 0.0, 0.0]);
        assert!(set_team(
            &mut yard.world,
            friend,
            Some(TeamId::of("Player"))
        ));
        assert!(set_team(&mut yard.world, stranger, None));
        for (target, fits) in [walker, friend, enemy, stranger].into_iter().zip(expected) {
            let result = yard.cast_at("Poke", target);
            let is_right = match result {
                Ok(_) => fits,
                Err(why) => !fits && why == NotActivated::WrongTarget,
            };
            assert!(is_right, "{affiliation:?}: {result:?}");
        }
    }
}

#[test]
fn a_view_tells_the_team_and_the_creation_order() {
    let mut yard = play(yard());
    let (walker, [dummy, _]) = (yard.walker, yard.dummies);
    assert!(set_team(&mut yard.world, dummy, Some(TeamId::of("Ogres"))));
    let gone = spawn(&mut yard.world, DUMMY, [0.0; 3]);
    assert!(yard.world.despawn(gone));
    let later = spawn(&mut yard.world, DUMMY, [0.0; 3]);
    let world = &yard.world;
    let born = |e| view(world, e).unwrap().born();
    assert!(born(walker) < born(dummy) && born(dummy) < born(later));
    let team = |e| view(world, e).unwrap().team();
    assert_eq!(team(dummy), Some(TeamId::of("Ogres")));
    assert_eq!(team(later), Some(TeamId::of("Enemy")));
}

/// How the game connects a region: `Regions::visit` of `kepler-spatial` says who entered and left,
/// and the game keeps the handle of what it applied.
#[test]
fn acid_burns_who_stands_in_it() {
    let mut yard = play(yard());
    let walker = yard.walker;
    let burn = yard.hit(walker, "AcidBurnEffect");
    assert_eq!(yard.value(walker, "Health"), 95.0);
    yard.go_to(2.5);
    assert_eq!(yard.value(walker, "Health"), 85.0);
    assert!(yard.has(walker, "State.Debuff.Burning"));
    assert_eq!(remove(&mut yard.world, walker, burn), Ok(true));
    yard.go_to(9.0);
    assert_eq!(yard.value(walker, "Health"), 85.0);
    assert!(!yard.has(walker, "State.Debuff.Burning"));
}

fn document(yard: &mut Yard, entity: Entity) -> Result<Snapshot, CaptureError> {
    capture(&mut yard.world, entity, "someone")
}

/// UGAS §14.2: as if the abilities were cancelled, but they go on.
#[test]
fn a_document_has_no_running_abilities() {
    let effects = vec![lasting("Aura", 60.0, "State.Aura")];
    let mut yard = with(effects, vec![channel("Channel")]);
    let walker = yard.walker;
    let ball = yard.cast(SPARK).unwrap();
    let channel = yard.cast("Channel").unwrap();
    yard.ability_events();
    yard.effect_events();
    let before = yard.world.save().unwrap();
    let saved = document(&mut yard, walker).unwrap();
    assert!(yard.world.save().unwrap() == before);
    let [cooldown] = &saved.active_effects[..] else {
        panic!("{:?}", saved.active_effects);
    };
    assert_eq!(cooldown.effect_class, "SparkCooldown_5s");
    assert_eq!(cooldown.instigator.as_deref(), Some("someone"));
    assert_eq!(cooldown.source_ability.as_deref(), Some(SPARK));

    restore(&mut yard.world, walker, "someone", &saved).unwrap();
    assert!(!yard.is_active(ball) && !yard.is_active(channel));
    assert!(!yard.has(walker, "State.Casting") && !yard.has(walker, "State.Aura"));
    assert_eq!(
        (yard.ability_events(), yard.effect_events()),
        (vec![], vec![])
    );
    assert_eq!(document(&mut yard, walker).unwrap(), saved);
    assert_eq!(yard.cast(SPARK), Err(NotActivated::OnCooldown));
    yard.go_to(1.0);
    assert_eq!(yard.healths(), [60.0, 60.0], "the cast is over");
    // The team is of the entity, not of the document.
    yard.go_to(6.0);
    yard.cast(SPARK).unwrap();
    yard.go_to(7.0);
    assert_eq!(yard.healths(), [35.0, 60.0]);
}

#[test]
fn a_document_cannot_name_another_entity_yet() {
    let hex = AbilityDef {
        name: "Hex".into(),
        tasks: vec![to_target("Curse")],
        ..AbilityDef::default()
    };
    let mut yard = with(vec![lasting("Curse", 9.0, "State.Cursed")], vec![hex]);
    let (walker, dummy) = (yard.walker, yard.dummies[0]);
    yard.cast("Hex").unwrap();
    match document(&mut yard, dummy) {
        Err(CaptureError::Refused(refused)) => assert_eq!(refused.reason, Reason::NotSupported),
        other => panic!("{other:?}"),
    }
    // Once the caster is gone, there is nobody to name.
    yard.world.despawn(walker);
    let saved = document(&mut yard, dummy).unwrap();
    assert_eq!(saved.active_effects[0].instigator, None);
    assert_eq!(
        saved.active_effects[0].source_ability.as_deref(),
        Some("Hex")
    );
    restore(&mut yard.world, dummy, "someone", &saved).unwrap();
    assert_eq!(document(&mut yard, dummy).unwrap(), saved);
}

/// UGAS §4.3: nobody gets it, and the rest goes on.
#[test]
fn an_ability_that_cannot_work_is_not_granted() {
    let id = |name: &str| Some(EffectId::of(name));
    let named = AbilityDef {
        name: "Bad".into(),
        ..AbilityDef::default()
    };
    let task = |task| AbilityDef {
        tasks: vec![task],
        ..named.clone()
    };
    let cost = |cost| AbilityDef {
        cost,
        ..named.clone()
    };
    let cooldown = |cooldown| AbilityDef {
        cooldown,
        ..named.clone()
    };
    let range = |range| AbilityDef {
        max_range: Some(range),
        ..named.clone()
    };
    let far = Task::ApplyEffectToTarget {
        effect: EffectId::of("SimpleDamageEffect"),
        max_range: Some(f64::INFINITY),
        affiliation: None,
        require: vec![],
        exclude: vec![],
    };
    let tagged = |effect, max_range| Task::ApplyEffectToTarget {
        effect: EffectId::of(effect),
        max_range,
        affiliation: None,
        require: vec![],
        exclude: vec![TagId::of("State")],
    };
    let bad = [
        task(tagged("SimpleDamageEffect", Some(-1.0))),
        task(tagged("Nothing", None)),
        cost(id("Nothing")),
        cost(id("Sword")),
        cost(id("Purge")),
        cooldown(id("Nothing")),
        cooldown(id("EnergyCostEffect_25")),
        cooldown(id("Sword")),
        cooldown(id("Bare")),
        cooldown(id("Restart")),
        range(-1.0),
        range(f64::NAN),
        task(far),
        task(Task::WaitDelay(-1.0)),
        task(Task::WaitDelay(f64::INFINITY)),
        task(to_owner("Nothing")),
        task(to_target("Nothing")),
        task(Task::RemoveEffectFromOwner(EffectId::of("Nothing"))),
        task(Task::Presentation("WaitGameplayEvent".into())),
    ];
    let grants = vec![
        AbilityGrant::new(AbilityId::of("Bad")),
        AbilityGrant::new(AbilityId::of(SPARK)),
    ];
    let purges = vec![TagId::of("State")];
    for ability in bad {
        let mut definitions = yard();
        definitions.effects.extend([
            EffectDef {
                granted_abilities: grants.clone(),
                ..lasting("Sword", 9.0, "Item.Sword")
            },
            EffectDef {
                remove_effects_with: purges.clone(),
                ..instant("Purge", "Energy", -1.0)
            },
            EffectDef {
                remove_effects_with: purges.clone(),
                ..lasting("Restart", 1.0, "Cooldown.Restart")
            },
            // Every cooldown would block it.
            lasting("Bare", 1.0, "Cooldown"),
        ]);
        definitions.controllers[1].abilities = grants.clone();
        definitions.abilities.push(ability.clone());
        let content = Content::new(definitions).unwrap();
        let names: Vec<_> = content.warnings().iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["Bad", "Sword", DUMMY], "{ability:?}");
        assert!(content.ability(AbilityId::of("Bad")).is_none());

        let mut world = World::new();
        install(&mut world, Arc::new(content));
        let dummy = spawn(&mut world, DUMMY, [0.0; 3]);
        apply(&mut world, dummy, EffectSpec::new(EffectId::of("Sword"))).unwrap();
        assert_eq!(grant(&mut world, dummy, grants[0]), None);
        let held = view(&world, dummy).unwrap().grants().to_vec();
        assert_eq!(held.len(), 2);
        assert!(held.iter().all(|g| g.ability == AbilityId::of(SPARK)));
    }

    let mut twice = yard();
    twice.abilities.push(spark());
    assert_eq!(Content::new(twice).unwrap_err().name, SPARK);
    let mut nameless = yard();
    nameless.controllers[0].team = Some(String::new());
    assert_eq!(Content::new(nameless).unwrap_err().name, WALKER);
}

/// A save of a cast, loaded with abilities that changed since.
#[test]
fn a_cast_needs_the_content_it_was_made_with() {
    let mut yard_world = play(yard());
    yard_world.cast(SPARK).unwrap();
    let save = yard_world.world.save().unwrap();
    let check = |definitions| {
        let mut world = World::new();
        install(&mut world, Arc::new(Content::new(definitions).unwrap()));
        world.load(&save).unwrap();
        kepler_ugas::check(&world, None)
    };
    assert_eq!(check(yard()), Ok(()));
    let ball = AbilityId::of(SPARK);
    let mut shorter = yard();
    shorter.abilities[0].tasks.remove(0);
    assert_eq!(
        check(shorter),
        Err(Unfit::Missing(MissingContent::Tasks(ball)))
    );
    let mut without = yard();
    without.abilities.clear();
    assert_eq!(
        check(without),
        Err(Unfit::Missing(MissingContent::Ability(ball)))
    );
}

/// The first grant that can start, with the level of that grant.
#[test]
fn a_name_means_any_grant_of_the_ability() {
    let slam = AbilityDef {
        name: "Slam".into(),
        tasks: vec![to_target("SimpleDamageEffect"), Task::WaitDelay(1.0)],
        ..AbilityDef::default()
    };
    let mut yard = with(vec![], vec![slam]);
    let strong = AbilityGrant {
        level: NonZeroU32::new(5).unwrap(),
        ..AbilityGrant::new(AbilityId::of("Slam"))
    };
    let strong = grant(&mut yard.world, yard.walker, strong).unwrap();
    let weak = yard.cast("Slam").unwrap();
    assert!(weak < strong);
    assert_eq!(yard.healths(), [35.0, 60.0]);
    assert_eq!(yard.cast_at("Slam", yard.dummies[1]), Ok(strong));
    assert_eq!(yard.healths(), [35.0, 0.0]);
    assert_eq!(yard.cast("Slam"), Err(NotActivated::Active));
}

/// A range of 0 sets no limit, just like none.
#[test]
fn a_range_of_zero_reaches_anywhere() {
    let touch = AbilityDef {
        name: "Touch".into(),
        max_range: Some(0.0),
        tasks: vec![to_target("SimpleDamageEffect")],
        ..AbilityDef::default()
    };
    let mut yard = with(vec![], vec![touch]);
    let far = yard.dummies[1];
    yard.cast_at("Touch", far).unwrap();
    assert_eq!(yard.healths(), [60.0, 35.0]);
}

/// As above, but the first wait is on the entity that comes first, so the order of entities
/// can't stand in for the order of waits.
#[test]
fn waits_keep_their_order_whatever_the_order_of_entities() {
    let challenge = AbilityDef {
        name: "Challenge".into(),
        tasks: vec![Task::WaitDelay(1.0), to_target("Stun")],
        ..AbilityDef::default()
    };
    let mut yard = with(vec![lasting("Stun", 9.0, "State.Stunned")], vec![challenge]);
    let (walker, dummy) = (yard.walker, yard.dummies[0]);
    yard.cast_at("Challenge", dummy).unwrap();
    let challenge = AbilityGrant::new(AbilityId::of("Challenge"));
    let of_dummy = grant(&mut yard.world, dummy, challenge).unwrap();
    activate(&mut yard.world, dummy, of_dummy, Some(walker)).unwrap();
    yard.go_to(1.5);
    let events = yard.world.resource::<Events>().as_slice().to_vec();
    let targets: Vec<_> = events.iter().map(|e| e.target).collect();
    assert_eq!(targets, [dummy, walker]);
}

/// UGAS §17.2: of two that are equally near, the one made first, even if its entity comes later.
/// Nearer still wins over older.
#[test]
fn the_nearest_target_is_the_oldest_of_the_nearest() {
    let poke = AbilityDef {
        name: "Poke".into(),
        tasks: vec![to_target("SimpleDamageEffect")],
        ..AbilityDef::default()
    };
    // Of the first and the second dummy, and who is hit.
    let cases = [
        ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [60.0, 35.0]),
        ([1.0, 0.0, 0.0], [0.0, 2.0, 0.0], [35.0, 60.0]),
    ];
    for (first, second, healths) in cases {
        let mut yard = with(vec![], vec![poke.clone()]);
        let [younger, older] = yard.dummies;
        // A new controller makes the first dummy younger than the second.
        add_controller(&mut yard.world, younger, ControllerId::of(DUMMY), 7).unwrap();
        let born = |entity| view(&yard.world, entity).unwrap().born();
        assert!(born(older) < born(younger));
        yard.world.insert(younger, Anchor { position: first });
        yard.world.insert(older, Anchor { position: second });
        yard.cast("Poke").unwrap();
        assert_eq!(yard.healths(), healths, "{first:?} {second:?}");
    }
}

/// The events of abilities, like those of effects, stay for one tick.
#[test]
fn the_ability_events_of_one_tick_stay_until_the_next() {
    let strike = AbilityDef {
        name: "Strike".into(),
        ..AbilityDef::default()
    };
    let mut yard = with(vec![], vec![strike]);
    let mut schedule = Schedule::new();
    schedule.add("ugas", kepler_ugas::tick);
    schedule.tick(&mut yard.world).unwrap();
    yard.cast("Strike").unwrap();
    schedule.tick(&mut yard.world).unwrap();
    let kinds = |yard: &Yard| {
        let events = yard.world.resource::<Events>();
        events
            .abilities()
            .iter()
            .map(|e| e.kind)
            .collect::<Vec<_>>()
    };
    assert_eq!(kinds(&yard), [Kind::Activated, Kind::Ended]);
    schedule.tick(&mut yard.world).unwrap();
    assert_eq!(kinds(&yard), []);
}
