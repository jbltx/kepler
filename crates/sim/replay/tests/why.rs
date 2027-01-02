//! Why a value is what it is. The main test checks over many random games that the parts of an answer
//! add up to the value.

use kepler_ecs::{Entity, Resource, Schedule, World};
use kepler_math::Pcg32;
use kepler_replay::ugas::{Input, Scene, Ugas, Wrong};
use kepler_replay::why::{
    Applied, Cast, Cause, Change, Clamp, Explain, Side, Source, Unexplained, Why, why,
};
use kepler_replay::{Diverged, Fork, Game, Header, Recorder, Replay, Timed};
use kepler_ugas::content::{
    AbilityDef, AbilityGrant, Affiliation, AttributeDef, AttributeSet, Bound, Content,
    ControllerDef, Definitions, Duration, EffectDef, ExecutionPolicy, Magnitude, Modifier,
    Operation, OverflowPolicy, Period, Task,
};
use kepler_ugas::{AbilityId, AttributeId, ControllerId, EffectId, EffectSpec, Handle};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;
use std::sync::Arc;

const HEADER: Header = Header {
    build: 1,
    content: 2,
    scripts: 0,
    seed: 7,
};

const ATTRIBUTES: [&str; 4] = ["Health", "MaxHealth", "Armor", "Energy"];
const ABILITIES: [&str; 2] = ["GA_Bolt", "GA_Curse"];

/// A game with all that UGAS offers. Unlike in a scene, a system can start abilities, as in a game
/// where the player presses a button.
struct Yard {
    world: World,
    schedule: Schedule,
    names: Vec<(String, Entity)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum Act {
    Apply {
        effect: String,
        to: String,
        level: u32,
    },
    Cast {
        ability: String,
        by: String,
        at: String,
    },
    /// The next tick casts it.
    Press {
        ability: String,
        by: String,
        at: String,
    },
    /// The entity gets a new controller.
    Respawn(String),
    Despawn(String),
    /// Ends the oldest active effect of an entity.
    Cleanse(String),
    /// An effect that a system applies in the next tick.
    Hazard {
        effect: String,
        to: String,
    },
}

#[derive(Default, Serialize, Deserialize)]
struct Pending {
    casts: Vec<(Entity, AbilityId, Entity)>,
    effects: Vec<(Entity, EffectId)>,
}

impl Resource for Pending {
    const NAME: &str = "test.pending";
}

fn act(world: &mut World) {
    let pending = std::mem::take(&mut *world.resource_mut::<Pending>());
    for (owner, ability, target) in pending.casts {
        let _ = kepler_ugas::activate_by_name(world, owner, ability, Some(target));
    }
    for (target, effect) in pending.effects {
        let _ = kepler_ugas::apply(world, target, EffectSpec::new(effect));
    }
}

impl Yard {
    fn new(content: &Arc<Content>) -> Self {
        let mut world = World::new();
        kepler_ugas::install(&mut world, Arc::clone(content));
        world.set_resource(Pending::default());
        let names = ["walker", "dummy", "orc"].map(|name| (name.to_owned(), world.spawn()));
        for (_, entity) in &names {
            let unit = ControllerId::of("GC_Unit");
            kepler_ugas::add_controller(&mut world, *entity, unit, 7).unwrap();
        }
        let mut schedule = Schedule::new();
        schedule.add("yard", act);
        schedule.add("ugas", kepler_ugas::tick);
        Self {
            world,
            schedule,
            names: names.into(),
        }
    }

    fn find(&self, name: &str) -> Entity {
        self.names.iter().find(|(n, _)| n == name).unwrap().1
    }
}

impl Game for Yard {
    const NAME: &'static str = "yard";

    type Input = Act;
    type Error = String;

    fn input(&mut self, input: &Act) -> Result<(), String> {
        match input {
            Act::Apply { effect, to, level } => {
                let spec = EffectSpec {
                    effect: EffectId::of(effect),
                    level: NonZeroU32::new(*level).unwrap(),
                };
                let to = self.find(to);
                let _ = kepler_ugas::apply(&mut self.world, to, spec);
            }
            Act::Cast { ability, by, at } => {
                let (by, at) = (self.find(by), self.find(at));
                let ability = AbilityId::of(ability);
                let _ = kepler_ugas::activate_by_name(&mut self.world, by, ability, Some(at));
            }
            Act::Press { ability, by, at } => {
                let cast = (self.find(by), AbilityId::of(ability), self.find(at));
                self.world.resource_mut::<Pending>().casts.push(cast);
            }
            Act::Respawn(name) => {
                let entity = self.find(name);
                if self.world.contains(entity) {
                    let unit = ControllerId::of("GC_Unit");
                    kepler_ugas::add_controller(&mut self.world, entity, unit, 7).unwrap();
                }
            }
            Act::Despawn(name) => {
                self.world.despawn(self.find(name));
            }
            Act::Cleanse(name) => {
                let entity = self.find(name);
                let view = kepler_ugas::view(&self.world, entity);
                let first = view.and_then(|view| view.effects().next());
                if let Some(first) = first {
                    let _ = kepler_ugas::remove(&mut self.world, entity, first.handle);
                }
            }
            Act::Hazard { effect, to } => {
                let effect = (self.find(to), EffectId::of(effect));
                self.world.resource_mut::<Pending>().effects.push(effect);
            }
        }
        Ok(())
    }

    fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
        self.schedule.tick(&mut self.world)
    }

    fn world(&self) -> &World {
        &self.world
    }

    fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }
}

impl Explain for Yard {
    fn entity(&self, name: &str) -> Option<Entity> {
        let mut names = self.names.iter();
        names.find(|(n, _)| n == name).map(|(_, entity)| *entity)
    }

    fn name(&self, entity: Entity) -> Option<String> {
        let mut names = self.names.iter();
        let found = names.find(|(_, e)| *e == entity && self.world.contains(entity));
        found.map(|(name, _)| name.clone())
    }

    fn behind(&self, owner: Entity, inputs: &[Timed<Act>]) -> Option<usize> {
        inputs.iter().rposition(
            |timed| matches!(&timed.input, Act::Press { by, .. } if self.find(by) == owner),
        )
    }
}

struct Dice(Pcg32);

impl Dice {
    fn below(&mut self, end: u32) -> u32 {
        self.0.next_u32() % end
    }

    fn one_in(&mut self, chances: u32) -> bool {
        self.below(chances) == 0
    }

    fn pick<T: Clone>(&mut self, from: &[T]) -> T {
        from[self.below(from.len() as u32) as usize].clone()
    }

    fn modifier(&mut self) -> Modifier {
        let attribute = self.pick(&["Health", "Health", "MaxHealth", "Armor", "Energy"]);
        let operation = self.pick(&[
            Operation::Add,
            Operation::Add,
            Operation::Multiply,
            Operation::Multiply,
            Operation::AddPost,
            Operation::Override,
        ]);
        let value = match operation {
            Operation::Multiply => 0.4 + f64::from(self.below(12)) / 10.0,
            Operation::Override => f64::from(self.below(90)) - 10.0,
            _ => (f64::from(self.below(700)) - 400.0) / 10.0,
        };
        Modifier {
            attribute: AttributeId::of(attribute),
            operation,
            magnitude: Magnitude::Value(value),
            channel: self.pick(&[None, Some("Buff".into()), Some("Aura".into())]),
        }
    }

    fn effect(&mut self, number: u32) -> EffectDef {
        let seconds = Magnitude::Value(f64::from(1 + self.below(12)) / 10.0);
        let duration = self.pick(&[
            Duration::Instant,
            Duration::Infinite,
            Duration::HasDuration(seconds),
            Duration::HasDuration(seconds),
        ]);
        let mut effect = EffectDef {
            name: format!("GE_{number}"),
            modifiers: (0..1 + self.below(3)).map(|_| self.modifier()).collect(),
            priority: i64::from(self.below(2)),
            ..EffectDef::default()
        };
        if duration != Duration::Instant {
            effect.period = self.one_in(2).then(|| Period {
                seconds: f64::from(1 + self.below(5)) / 10.0,
                execute_on_application: self.one_in(2),
            });
            effect.execution_policy = self.pick(&[
                ExecutionPolicy::RunInParallel,
                ExecutionPolicy::RunInParallel,
                ExecutionPolicy::RunInSequence,
                ExecutionPolicy::RunInMerge,
            ]);
            effect.max_instances = self.pick(&[None, Some(2)]);
            effect.overflow_policy = self.pick(&[
                OverflowPolicy::Reject,
                OverflowPolicy::RefreshDuration,
                OverflowPolicy::ReplaceOldest,
            ]);
        }
        if matches!(duration, Duration::HasDuration(_)) && self.one_in(2) {
            effect.expiration_effects = vec![self.name()];
        }
        effect.duration = duration;
        effect
    }

    /// One of the effects.
    fn name(&mut self) -> EffectId {
        EffectId::of(&format!("GE_{}", self.below(8)))
    }

    fn content(&mut self) -> Arc<Content> {
        let attribute = |name: &str, base, min, max| AttributeDef {
            name: name.into(),
            base,
            min,
            max,
        };
        let zero = Some(Bound::Value(0.0));
        let attributes = vec![
            // Sometimes it starts above its maximum.
            attribute(
                "Health",
                self.pick(&[100.0, 130.0]),
                zero,
                Some(Bound::Attribute(AttributeId::of("MaxHealth"))),
            ),
            attribute("MaxHealth", 100.0, Some(Bound::Value(1.0)), None),
            attribute(
                "Armor",
                3.0,
                Some(Bound::Value(self.pick(&[-5.0, 12.0]))),
                Some(Bound::Value(9.0)),
            ),
            attribute("Energy", 50.0, None, None),
        ];
        let cost = EffectDef {
            name: "GE_Cost".into(),
            modifiers: vec![Modifier {
                attribute: AttributeId::of("Energy"),
                operation: Operation::Add,
                magnitude: Magnitude::Value(-1.5),
                channel: None,
            }],
            ..EffectDef::default()
        };
        let abilities = ABILITIES.map(|name| {
            let target = |effect| Task::ApplyEffectToTarget {
                effect,
                max_range: None,
                affiliation: Some(Affiliation::Any),
                require: vec![],
                exclude: vec![],
            };
            AbilityDef {
                name: name.into(),
                cost: self.one_in(2).then(|| EffectId::of("GE_Cost")),
                tasks: vec![
                    target(self.name()),
                    Task::WaitDelay(f64::from(self.below(4)) / 10.0),
                    target(self.name()),
                    Task::ApplyEffectToOwner(self.name()),
                ],
                ..AbilityDef::default()
            }
        });
        let grant = |name| AbilityGrant::new(AbilityId::of(name));
        let effects = (0..8).map(|number| self.effect(number)).chain([cost]);
        let content = Content::new(Definitions {
            effects: effects.collect(),
            abilities: abilities.into(),
            controllers: vec![ControllerDef {
                name: "GC_Unit".into(),
                attribute_sets: vec![AttributeSet {
                    name: "Stats".into(),
                    attributes,
                }],
                abilities: ABILITIES.map(grant).into(),
                ..ControllerDef::default()
            }],
            ..Definitions::default()
        })
        .unwrap();
        assert_eq!(content.warnings(), []);
        Arc::new(content)
    }

    fn act(&mut self) -> Act {
        let mut unit = || self.pick(&["walker", "walker", "dummy", "orc"]).to_owned();
        let (by, at) = (unit(), unit());
        let ability = self.pick(&ABILITIES).to_owned();
        let effect = format!("GE_{}", self.below(8));
        match self.below(20) {
            0..=6 => Act::Apply {
                effect,
                to: at,
                level: 1 + self.below(2),
            },
            7..=10 => Act::Cast { ability, by, at },
            11..=14 => Act::Press { ability, by, at },
            15 => Act::Respawn(at),
            16 | 17 => Act::Cleanse(at),
            18 => Act::Hazard { effect, to: at },
            _ if self.one_in(4) => Act::Despawn("orc".into()),
            _ => Act::Cleanse(by),
        }
    }
}

/// What an attribute was while the run was recorded.
struct Seen {
    path: String,
    tick: u64,
    base: f64,
    value: f64,
}

/// Records a random run, and what some values were.
fn random_run(seed: u64) -> (Arc<Content>, Replay<Act>, Vec<Seen>) {
    let mut dice = Dice(Pcg32::new(seed, 0));
    let content = dice.content();
    let mut recorder = Recorder::new(Yard::new(&content), HEADER, 40);
    let mut seen = vec![];
    for _ in 0..12 {
        for _ in 0..dice.below(4) {
            recorder.input(dice.act()).unwrap();
        }
        let tick = recorder.tick();
        for (name, entity) in &recorder.game().names {
            let attribute = dice.pick(&ATTRIBUTES);
            let Some(view) = kepler_ugas::view(recorder.game().world(), *entity) else {
                continue;
            };
            seen.push(Seen {
                path: format!("{name}.{attribute}"),
                tick,
                base: view.base(AttributeId::of(attribute)).unwrap(),
                value: view.current(AttributeId::of(attribute)).unwrap(),
            });
        }
        recorder.advance(u64::from(1 + dice.below(14))).unwrap();
    }
    (content, recorder.finish().unwrap().0, seen)
}

/// What a clamp makes of a value. It must do something.
fn clamped(value: f64, clamp: Option<&Clamp>) -> f64 {
    clamp.map_or(value, |clamp| {
        assert_ne!(value, clamp.to);
        clamp.to
    })
}

/// Adds up the parts of an answer, with nothing but its public fields and the rules of UGAS.
#[track_caller]
fn adds_up<I>(why: &Why<I>, all: bool) {
    let mut base = why.start;
    for (i, change) in why.changes.iter().enumerate() {
        if i > 0 || all {
            assert_eq!(change.from, base);
        }
        let start = clamped(change.from, change.clamped_first.as_ref());
        let end = change
            .parts
            .iter()
            .fold(start, |base, (op, value)| match op {
                Operation::Add | Operation::AddPost => base + value,
                Operation::Multiply => base * value,
                Operation::Override => *value,
            });
        base = clamped(end, change.clamped.as_ref());
        assert_eq!(base, change.to);
        assert_ne!(change.from, change.to);
    }
    if all || !why.changes.is_empty() {
        assert_eq!(base, why.base);
    }

    let counting = why.modifiers.iter().filter(|m| m.to.is_some());
    let last = why.modifiers.last();
    let value = if last.is_some_and(|m| m.operation == Operation::Override) {
        assert_eq!(counting.count(), 1);
        last.unwrap().value
    } else {
        let (mut flat, mut factor, mut post) = (why.base, 1.0, 0.0);
        let mut channels: Vec<(&str, f64)> = vec![];
        let place = |op| match op {
            Operation::Add => 0,
            Operation::Multiply => 1,
            Operation::AddPost => 2,
            Operation::Override => 3,
        };
        assert!(why.modifiers.is_sorted_by_key(|m| place(m.operation)));
        for modifier in &why.modifiers {
            match (modifier.operation, modifier.channel.as_deref()) {
                (Operation::Add, _) => flat += modifier.value,
                (Operation::AddPost, _) => post += modifier.value,
                (Operation::Override, _) => panic!("it isn't the last one"),
                (Operation::Multiply, None) => {
                    assert!(channels.is_empty());
                    factor *= modifier.value;
                }
                (Operation::Multiply, Some(channel)) => {
                    if channels.last().is_none_or(|(name, _)| *name != channel) {
                        assert!(channels.iter().all(|(name, _)| *name != channel));
                        channels.push((channel, 0.0));
                    }
                    channels.last_mut().unwrap().1 += modifier.value - 1.0;
                }
            }
            let product = channels
                .iter()
                .fold(factor, |p, (_, bonus)| p * (1.0 + bonus));
            assert_eq!(modifier.to, Some(flat * product + post));
        }
        last.map_or(why.base, |m| m.to.unwrap())
    };
    assert_eq!(clamped(value, why.clamped.as_ref()), why.value);
}

/// How often the random games had what the answers must cover.
#[derive(Debug, Default)]
struct Covered {
    changes: u32,
    clamped_first: u32,
    clamped: u32,
    idle: u32,
    modifiers: u32,
    shared_channels: u32,
    overridden: u32,
    held: u32,
    by_attribute: u32,
    raised: u32,
    expired: u32,
    casts: u32,
    presses: u32,
    hazards: u32,
    respawns: u32,
}

impl Covered {
    /// The application must fit the input that it names.
    fn check(&mut self, by: &Applied<Act>, to: &str) {
        self.expired += u32::from(by.after.is_some());
        let tick = by.tick.expect("the replay has all of the run");
        if let Some(cast) = &by.cast {
            assert!(cast.tick.unwrap() <= tick);
        }
        match (&by.cause, &by.cast) {
            (Cause::Input(Timed { tick: at, input }), None) => {
                let Act::Apply {
                    effect,
                    to: target,
                    level,
                } = input
                else {
                    // Cleansing an effect can start one that waits, but it applies none.
                    panic!("{input:?} applied {by:?}");
                };
                assert_eq!(target, to);
                assert_eq!(*level, by.level.get());
                if by.after.is_none() {
                    assert_eq!((*at, effect), (tick, &by.effect));
                }
            }
            (Cause::Input(Timed { tick: at, input }), Some(cast)) => {
                let (ability, owner, delay) = match input {
                    Act::Cast { ability, by, .. } => (ability, by, 0),
                    Act::Press { ability, by, .. } => (ability, by, 1),
                    other => panic!("{other:?} cast {by:?}"),
                };
                assert_eq!(cast.owner.as_ref(), Some(owner));
                // Of two presses at one tick, `behind` takes the last one.
                if delay == 0 {
                    assert_eq!(&cast.ability, ability);
                }
                assert_eq!(cast.tick, Some(at + delay));
                self.casts += 1;
                self.presses += u32::from(delay == 1);
            }
            (Cause::Game, None) => self.hazards += 1,
            other => panic!("{other:?}"),
        }
    }

    fn count(&mut self, why: &Why<Act>) {
        self.changes += why.changes.len() as u32;
        self.idle += why.idle as u32;
        self.respawns += u32::from(why.since > 0);
        for change in &why.changes {
            self.clamped_first += u32::from(change.clamped_first.is_some());
            self.clamped += u32::from(change.clamped.is_some());
            assert!(why.since <= change.tick && change.tick <= why.tick);
            self.check(&change.by, &why.entity);
        }
        self.modifiers += why.modifiers.len() as u32;
        self.overridden += why.modifiers.iter().filter(|m| m.to.is_none()).count() as u32;
        let channels: Vec<_> = why
            .modifiers
            .iter()
            .filter_map(|m| m.channel.as_ref())
            .collect();
        self.shared_channels += u32::from(channels.windows(2).any(|pair| pair[0] == pair[1]));
        for modifier in &why.modifiers {
            self.check(&modifier.by, &why.entity);
        }
        if let Some(clamp) = &why.clamped {
            self.held += 1;
            if let Some(by) = &clamp.by {
                self.by_attribute += 1;
                assert_eq!(by, "MaxHealth");
            }
            self.raised += u32::from(clamp.side == Side::Min);
        }
    }
}

#[test]
fn the_parts_of_an_answer_add_up_to_the_value() {
    let mut covered = Covered::default();
    for seed in 0..40 {
        let (content, replay, seen) = random_run(seed);
        let fresh = || Yard::new(&content);
        for Seen {
            path,
            tick,
            base,
            value,
        } in seen
        {
            let all = why(&replay, fresh, &path, tick, usize::MAX).unwrap();
            assert_eq!(
                (all.base, all.value),
                (base, value),
                "{seed}: {path} @{tick}"
            );
            assert_eq!(all.earlier, 0);
            assert_eq!(format!("{}.{}", all.entity, all.attribute), path);
            adds_up(&all, true);
            covered.count(&all);

            if tick % 3 > 0 {
                continue;
            }
            let few = why(&replay, fresh, &path, tick, 2).unwrap();
            adds_up(&few, false);
            let left_out = all.changes.len().saturating_sub(2);
            assert_eq!(few.earlier, left_out as u64);
            assert_eq!(few.changes, all.changes[left_out..]);
            let whole = Why {
                earlier: 0,
                changes: all.changes.clone(),
                ..few
            };
            assert_eq!(whole, all);
        }
    }
    let Covered {
        changes,
        clamped_first,
        clamped,
        idle,
        modifiers,
        shared_channels,
        overridden,
        held,
        by_attribute,
        raised,
        expired,
        casts,
        presses,
        hazards,
        respawns,
    } = covered;
    let least = [
        changes,
        clamped_first,
        clamped,
        idle,
        modifiers,
        shared_channels,
        overridden,
        held,
        by_attribute,
        raised,
        expired,
        casts,
        presses,
        hazards,
        respawns,
    ];
    assert!(least.iter().all(|count| *count >= 10), "{covered:?}");
}

const SPARK: &str = r#"{
    "effects": [
        {"name": "GE_Damage", "modifiers": [
            {"attribute": "Health", "operation": "add", "value": -25.0}]},
        {"name": "GE_Cost", "modifiers": [
            {"attribute": "Energy", "operation": "add", "value": -10.0}]},
        {"name": "GE_Cooldown", "duration": {"seconds": 1.0},
         "granted_tags": ["Cooldown.Spark"]},
        {"name": "GE_Shield", "duration": "infinite", "modifiers": [
            {"attribute": "Health", "operation": "add", "value": 20.0},
            {"attribute": "Health", "operation": "multiply", "value": 1.5, "channel": "Big Buff"},
            {"attribute": "Health", "operation": "add_post", "value": 3.0}]},
        {"name": "GE_Fixed", "duration": "infinite", "modifiers": [
            {"attribute": "Energy", "operation": "override", "value": 5.0}]}
    ],
    "abilities": [{"name": "GA_Spark", "cost": "GE_Cost", "cooldown": "GE_Cooldown",
                   "tasks": [{"wait": 0.5}, {"apply_to_target": "GE_Damage"}]}],
    "controllers": [{"name": "GC_Unit", "abilities": ["GA_Spark"], "attributes": [
        {"name": "Health", "base": 100.0, "min": 0.0, "max": 120.0},
        {"name": "Energy", "base": 25.0, "min": 0.0}]}],
    "entities": [{"name": "walker", "controller": "GC_Unit"},
                 {"name": "dummy", "controller": "GC_Unit"}]
}"#;

fn scene() -> Scene {
    serde_json::from_str(SPARK).unwrap()
}

fn start(scene: &Scene) -> Ugas {
    Ugas::new(scene, 7).unwrap()
}

fn spark(by: &str, at: &str) -> Input {
    Input::Cast {
        ability: "GA_Spark".into(),
        by: by.into(),
        at: at.into(),
    }
}

fn effect(name: &str, to: &str, level: u32) -> Input {
    Input::Apply {
        effect: name.into(),
        to: to.into(),
        level: NonZeroU32::new(level),
    }
}

/// The dummy casts at tick 12. The run ends at tick 100.
fn exchange() -> Replay<Input> {
    let mut recorder = Recorder::new(start(&scene()), HEADER, 30);
    recorder.advance(12).unwrap();
    recorder.input(spark("dummy", "walker")).unwrap();
    assert_eq!(recorder.game().rejected(), None);
    recorder.advance(48).unwrap();
    recorder.input(effect("GE_Shield", "walker", 2)).unwrap();
    recorder.advance(40).unwrap();
    recorder.finish().unwrap().0
}

fn ask(replay: &Replay<Input>, path: &str, tick: u64) -> Why<Input> {
    why(replay, || start(&scene()), path, tick, 10).unwrap()
}

#[test]
fn a_spark_explains_itself() {
    let replay = exchange();
    let before = ask(&replay, "walker.Health", 42);
    assert_eq!(
        before.to_string(),
        "walker.Health is 100 at tick 42\n\
         base value 100, the same since tick 0\n\
         no active effect modifies it"
    );
    let after = ask(&replay, "walker.Health", 43);
    assert_eq!(
        after.to_string(),
        "walker.Health is 75 at tick 43\n\
         base value 75, from 100 at tick 0:\n  \
         tick 43: -25 from GE_Damage, applied by GA_Spark of dummy, cast at tick 12 by an \
         input -> 75\n\
         no active effect modifies it"
    );
    let by = Applied {
        effect: "GE_Damage".into(),
        level: NonZeroU32::MIN,
        tick: Some(43),
        after: None,
        cast: Some(Cast {
            ability: "GA_Spark".into(),
            owner: Some("dummy".into()),
            tick: Some(12),
        }),
        cause: Cause::Input(Timed {
            tick: 12,
            input: spark("dummy", "walker"),
        }),
        source: None,
    };
    let change = Change {
        tick: 43,
        from: 100.0,
        clamped_first: None,
        parts: vec![(Operation::Add, -25.0)],
        clamped: None,
        to: 75.0,
        by,
    };
    assert_eq!(after.changes, [change]);
    // The answer for the base value is the whole one.
    assert_eq!(ask(&replay, "walker.Health.base", 43), after);

    let shielded = ask(&replay, "walker.Health", 60).to_string();
    let (_, modifiers) = shielded.split_once("an input -> 75\n").unwrap();
    assert_eq!(
        modifiers,
        "active modifiers, in the order they count:\n  \
         +20 from GE_Shield level 2, applied at tick 60 by an input -> 95\n  \
         x1.5 in channel \"Big Buff\" from GE_Shield level 2, applied at tick 60 by an input -> \
         142.5\n  \
         +3 after multiplying from GE_Shield level 2, applied at tick 60 by an input -> 145.5\n\
         held at the maximum 120"
    );
    let cost = ask(&replay, "dummy.Energy", 12).to_string();
    assert!(
        cost.contains("tick 12: -10 from GE_Cost, applied by GA_Spark of dummy, cast at"),
        "{cost}"
    );
}

#[test]
fn a_long_history_stays_short() {
    let mut recorder = Recorder::new(start(&scene()), HEADER, 0);
    recorder.input(effect("GE_Fixed", "walker", 1)).unwrap();
    recorder.input(effect("GE_Fixed", "dummy", 1)).unwrap();
    for _ in 0..6 {
        recorder.input(effect("GE_Damage", "walker", 1)).unwrap();
        recorder.input(effect("GE_Cost", "walker", 1)).unwrap();
        recorder.advance(1).unwrap();
    }
    let (replay, _) = recorder.finish().unwrap();
    let few = |path, most| {
        let answer = why(&replay, || start(&scene()), path, 6, most);
        answer.unwrap().to_string()
    };
    assert_eq!(
        few("walker.Health", 1),
        "walker.Health is 0 at tick 6\n\
         base value 0, from 100 at tick 0:\n  \
         3 earlier changes -> 25\n  \
         tick 3: -25 from GE_Damage, applied at tick 3 by an input -> 0\n  \
         2 more executions left it as it was\n\
         no active effect modifies it"
    );
    assert_eq!(
        few("walker.Energy", 0),
        "walker.Energy is 5 at tick 6\n\
         base value 0, from 25 at tick 0:\n  \
         3 earlier changes -> 0\n  \
         3 more executions left it as it was\n\
         active modifiers, in the order they count:\n  \
         set to 5 from GE_Fixed, applied at tick 0 by an input -> 5"
    );
    let last = few("walker.Energy", 1);
    assert!(
        last.contains(
            "tick 2: -10 from GE_Cost, applied at tick 2 by an input -> 0, held at the minimum 0\n"
        ),
        "{last}"
    );
}

#[test]
fn what_came_before_a_branch_is_unknown() {
    let (scene, replay) = (scene(), exchange());
    let branch = |tick| {
        let fork = Fork::new(&replay, start(&scene), tick).unwrap();
        let mut recorder = fork.start(start(&scene), HEADER, 0).unwrap();
        recorder.follow(&replay).unwrap();
        recorder.finish().unwrap().0
    };
    // The spark is on its way.
    let flying = ask(&branch(20), "walker.Health", 50);
    assert_eq!((flying.start, flying.since), (100.0, 20));
    let by = &flying.changes[0].by;
    assert_eq!(
        by.to_string(),
        "GE_Damage, applied by GA_Spark of dummy, cast before the replay begins"
    );
    assert_eq!((by.tick, by.cast.as_ref().unwrap().tick), (Some(43), None));
    // The shield is there already. The state knows that no ability applied it.
    let shielded = ask(&branch(70), "walker.Health", 80);
    assert_eq!((shielded.start, shielded.since), (75.0, 70));
    assert_eq!(shielded.modifiers.len(), 3);
    let by = &shielded.modifiers[0].by;
    assert_eq!(
        (by.tick, &by.cast, &by.cause),
        (None, &None, &Cause::Before)
    );
    assert_eq!(
        by.to_string(),
        "GE_Shield level 2, applied before the replay begins"
    );
    adds_up(&shielded, true);
}

#[test]
fn there_is_no_answer_without_a_value_a_tick_or_the_same_run() {
    let replay = exchange();
    let fail = |replay: &Replay<Input>, path: &str, tick| {
        why(replay, || start(&scene()), path, tick, 10).unwrap_err()
    };
    for path in ["walker", "walker.Armor", "walker.Armor.base"] {
        let wrong = Wrong::NoValue(path.into());
        assert_eq!(fail(&replay, path, 50), Unexplained::Path(wrong));
    }
    let nobody = fail(&replay, "ada.Health", 50);
    assert_eq!(nobody.to_string(), "no entity is named `ada`");
    let late = fail(&replay, "walker.Health", 101);
    assert_eq!(
        late.to_string(),
        "the run has no tick 101: it goes from tick 0 to 100"
    );
    // After the last snapshot, so that only the second way through the run meets it.
    let mut changed = replay.clone();
    changed.hashes[20] ^= 1;
    assert!(matches!(
        fail(&changed, "walker.Health", 95),
        Unexplained::Diverged(Diverged::Hash { tick: 20, .. })
    ));
}

/// A yard with these effects and one bolt that applies `effects[0]` after 0.1 s.
fn yard(effects: Vec<EffectDef>) -> Arc<Content> {
    let attribute = |name: &str| AttributeDef {
        name: name.into(),
        base: 100.0,
        min: None,
        max: None,
    };
    let bolt = AbilityDef {
        name: "GA_Bolt".into(),
        tasks: vec![
            Task::WaitDelay(0.1),
            Task::ApplyEffectToTarget {
                effect: EffectId::of(&effects[0].name),
                max_range: None,
                affiliation: Some(Affiliation::Any),
                require: vec![],
                exclude: vec![],
            },
        ],
        ..AbilityDef::default()
    };
    let content = Content::new(Definitions {
        effects,
        abilities: vec![bolt],
        controllers: vec![ControllerDef {
            name: "GC_Unit".into(),
            attribute_sets: vec![AttributeSet {
                name: "Stats".into(),
                attributes: vec![attribute("Health")],
            }],
            abilities: vec![AbilityGrant::new(AbilityId::of("GA_Bolt"))],
            ..ControllerDef::default()
        }],
        ..Definitions::default()
    });
    Arc::new(content.unwrap())
}

fn on_health(name: &str, seconds: Option<f64>, value: f64) -> EffectDef {
    EffectDef {
        name: name.into(),
        duration: seconds.map_or(Duration::Instant, |seconds| {
            Duration::HasDuration(Magnitude::Value(seconds))
        }),
        modifiers: vec![Modifier {
            attribute: AttributeId::of("Health"),
            operation: Operation::Add,
            magnitude: Magnitude::Value(value),
            channel: None,
        }],
        ..EffectDef::default()
    }
}

/// A fuse of 0.1 s, and what it sets off.
fn fuse() -> Arc<Content> {
    let fuse = EffectDef {
        expiration_effects: vec![EffectId::of("GE_Bang")],
        ..on_health("GE_Fuse", Some(0.1), 1.0)
    };
    yard(vec![fuse, on_health("GE_Bang", None, -30.0)])
}

fn press(by: &str) -> Act {
    Act::Press {
        ability: "GA_Bolt".into(),
        by: by.into(),
        at: "walker".into(),
    }
}

/// Plays these acts at their ticks, 30 ticks in all.
fn play_acts(content: &Arc<Content>, acts: &[(u64, Act)]) -> Replay<Act> {
    let mut recorder = Recorder::new(Yard::new(content), HEADER, 0);
    for (tick, act) in acts {
        let ticks = tick - recorder.tick();
        recorder.advance(ticks).unwrap();
        recorder.input(act.clone()).unwrap();
    }
    let ticks = 30 - recorder.tick();
    recorder.advance(ticks).unwrap();
    recorder.finish().unwrap().0
}

/// What is behind the last change of the walker's health at the end.
fn behind_last(content: &Arc<Content>, acts: &[(u64, Act)]) -> String {
    let replay = play_acts(content, acts);
    let why = why(&replay, || Yard::new(content), "walker.Health", 30, 1).unwrap();
    why.changes[0].by.to_string()
}

#[test]
fn the_chain_goes_through_what_an_effect_leaves_behind() {
    let content = fuse();
    assert_eq!(
        behind_last(&content, &[(3, press("dummy"))]),
        "GE_Bang, applied when GE_Fuse ended, which was applied by GA_Bolt of dummy, cast at tick \
         4 by an input of tick 3"
    );
    let light = |to: &str| Act::Apply {
        effect: "GE_Fuse".into(),
        to: to.into(),
        level: 1,
    };
    assert_eq!(
        behind_last(&content, &[(3, light("walker")), (5, light("dummy"))]),
        "GE_Bang, applied when GE_Fuse ended, which was applied by an input of tick 3"
    );
    let hazard = |effect: &str| Act::Hazard {
        effect: effect.into(),
        to: "walker".into(),
    };
    assert_eq!(
        behind_last(&content, &[(3, hazard("GE_Fuse"))]),
        "GE_Bang, applied when GE_Fuse ended, which was applied by the game"
    );
    assert_eq!(
        behind_last(&content, &[(3, hazard("GE_Bang"))]),
        "GE_Bang, applied at tick 4 by the game"
    );
}

#[test]
fn a_press_is_the_last_one_before_the_cast() {
    let content = yard(vec![on_health("GE_Hit", None, -1.0)]);
    // The bolt of the press at tick 8 is noted at tick 9, but the press there came after it. That one
    // does nothing, because the bolt still flies.
    let acts = [(2, press("dummy")), (8, press("orc")), (9, press("orc"))];
    let replay = play_acts(&content, &acts);
    let why = why(&replay, || Yard::new(&content), "walker.Health", 30, 9).unwrap();
    let changes = why.changes.iter();
    let presses = changes.map(|change| match &change.by.cause {
        Cause::Input(timed) => timed.tick,
        other => panic!("{other:?}"),
    });
    assert_eq!(presses.collect::<Vec<_>>(), [2, 8]);
}

#[test]
fn an_owner_that_is_gone_keeps_its_name() {
    let content = yard(vec![on_health("GE_Glow", Some(9.0), 5.0)]);
    let acts = [(0, press("orc")), (12, Act::Despawn("orc".into()))];
    let replay = play_acts(&content, &acts);
    let fresh = || Yard::new(&content);
    let whole = why(&replay, fresh, "walker.Health", 30, 9).unwrap();
    assert_eq!(
        whole.modifiers[0].by.to_string(),
        "GE_Glow, applied by GA_Bolt of orc, cast at tick 1 by an input of tick 0"
    );
    // In a branch that begins later, only the state can tell.
    let branch = |tick| {
        let fork = Fork::new(&replay, fresh(), tick).unwrap();
        let mut recorder = fork.start(fresh(), HEADER, 0).unwrap();
        recorder.follow(&replay).unwrap();
        let (branch, _) = recorder.finish().unwrap();
        let answer = why(&branch, fresh, "walker.Health", 30, 9).unwrap();
        answer.modifiers[0].by.to_string()
    };
    assert_eq!(
        branch(11),
        "GE_Glow, applied by GA_Bolt of orc, cast before the replay begins"
    );
    assert_eq!(
        branch(20),
        "GE_Glow, applied by GA_Bolt of an entity without a name, cast before the replay begins"
    );
}

/// The other entities have the same handles, so a mix-up would show.
#[test]
fn a_new_controller_starts_a_new_history() {
    let content = yard(vec![on_health("GE_Hit", None, -1.0)]);
    let hit = |to: &str| Act::Apply {
        effect: "GE_Hit".into(),
        to: to.into(),
        level: 1,
    };
    let acts = [
        (1, hit("walker")),
        (5, Act::Respawn("walker".into())),
        (7, hit("walker")),
        (9, Act::Respawn("dummy".into())),
    ];
    let replay = play_acts(&content, &acts);
    let why = why(&replay, || Yard::new(&content), "walker.Health", 30, 0).unwrap();
    assert_eq!((why.start, why.since, why.earlier), (100.0, 5, 1));
    assert_eq!((why.base, why.idle), (99.0, 0));
}

#[test]
fn a_bound_can_be_an_attribute_with_an_odd_name() {
    let clamp = |side, by: Option<&str>| Clamp {
        side,
        to: 2.5,
        by: by.map(Into::into),
    };
    assert_eq!(
        clamp(Side::Max, Some("Max Health")).to_string(),
        "held at the maximum 2.5 by \"Max Health\""
    );
    assert_eq!(
        clamp(Side::Min, None).to_string(),
        "held at the minimum 2.5"
    );
}

#[test]
fn a_write_shows_all_of_its_steps() {
    let text = SPARK
        .replace(
            r#""operation": "add", "value": -25.0}"#,
            r#""operation": "add", "value": -25.0},
            {"attribute": "Health", "operation": "multiply", "value": 0.5},
            {"attribute": "Health", "operation": "add_post", "value": 2.0},
            {"attribute": "Health", "operation": "override", "value": 7.0}"#,
        )
        .replace(r#""base": 100.0"#, r#""base": 150.0"#);
    let scene: Scene = serde_json::from_str(&text).unwrap();
    let mut recorder = Recorder::new(start(&scene), HEADER, 0);
    recorder.input(effect("GE_Damage", "walker", 1)).unwrap();
    let (replay, _) = recorder.finish().unwrap();
    let why = why(&replay, || start(&scene), "walker.Health", 0, 9).unwrap();
    let text = why.to_string();
    assert!(
        text.contains(
            "tick 0: held at the maximum 120, then -25, x0.5, +2, set to 7 from GE_Damage, applied \
             at tick 0 by an input -> 7\n"
        ),
        "{text}"
    );
}

#[test]
fn an_overridden_modifier_does_not_count() {
    let text = SPARK.replace(
        r#""attribute": "Energy", "operation": "override""#,
        r#""attribute": "Health", "operation": "override""#,
    );
    let scene: Scene = serde_json::from_str(&text).unwrap();
    let mut recorder = Recorder::new(start(&scene), HEADER, 0);
    recorder.input(effect("GE_Fixed", "walker", 1)).unwrap();
    recorder.input(effect("GE_Shield", "walker", 1)).unwrap();
    let (replay, _) = recorder.finish().unwrap();
    let why = why(&replay, || start(&scene), "walker.Health", 0, 9).unwrap();
    let to: Vec<_> = why.modifiers.iter().map(|m| m.to).collect();
    assert_eq!(to, [None, None, None, Some(5.0)]);
    let text = why.to_string();
    let line = "+20 from GE_Shield, applied at tick 0 by an input, doesn't count: the value is \
                overridden\n";
    assert!(text.contains(line), "{text}");
}

/// This test fails if the scene drops the tags that an effect grants: only the tag of the cooldown
/// stops the second cast.
#[test]
fn a_cooldown_stops_the_next_cast() {
    let mut recorder = Recorder::new(start(&scene()), HEADER, 0);
    let mut cast = |ticks| {
        recorder.advance(ticks).unwrap();
        recorder.input(spark("dummy", "dummy")).unwrap();
        let refusal = recorder.game().rejected();
        refusal.map(|refusal| refusal.to_string())
    };
    assert_eq!(cast(0), None);
    assert_eq!(cast(1).as_deref(), Some("the ability runs already"));
    assert_eq!(cast(39).as_deref(), Some("the ability is on cooldown"));
    // The cooldown ends at tick 60, after the inputs of that tick.
    assert_eq!(cast(21), None);
    let (replay, game) = recorder.finish().unwrap();
    // It hit itself once, and paid twice.
    assert_eq!(game.observe("dummy.Health").unwrap(), 75.0);
    assert_eq!(game.observe("dummy.Energy").unwrap(), 5.0);
    assert_eq!(replay.inputs.len(), 4);
}

#[test]
fn a_cast_needs_its_names() {
    let mut game = start(&scene());
    let mut fail = |input| game.input(&input).unwrap_err().to_string();
    assert_eq!(fail(spark("ada", "walker")), "no entity is named `ada`");
    assert_eq!(fail(spark("walker", "bob")), "no entity is named `bob`");
    let unknown = Input::Cast {
        ability: "GA_Gone".into(),
        by: "walker".into(),
        at: "walker".into(),
    };
    assert_eq!(fail(unknown), "no ability is named `GA_Gone`");
}

#[test]
fn a_scene_with_an_ability_that_cannot_work_is_refused() {
    let fail = |from: &str, to: &str| {
        let text = SPARK.replacen(from, to, 1);
        assert_ne!(text, SPARK);
        let scene: Scene = serde_json::from_str(&text).unwrap();
        Ugas::new(&scene, 7).err().unwrap().to_string()
    };
    assert_eq!(
        fail(
            r#""granted_tags": ["Cooldown.Spark"]"#,
            r#""granted_tags": []"#
        ),
        "the content is wrong: `GA_Spark`: its cooldown grants no tag below `Cooldown`"
    );
    assert_eq!(
        fail(
            r#""abilities": ["GA_Spark"]"#,
            r#""abilities": ["GA_Gone"]"#
        ),
        "the content is wrong: `GC_Unit`: an ability that it grants doesn't exist or can't work, so \
         it is left out"
    );
}

/// The grants are in the state.
#[test]
fn a_branch_cannot_change_who_has_an_ability() {
    let before = scene();
    let mut faster = before.clone();
    faster.abilities[0].tasks.remove(0);
    faster.can_follow(&before).unwrap();
    let mut without = before.clone();
    without.controllers[0].abilities.clear();
    assert_eq!(
        without.can_follow(&before),
        Err(Wrong::InState("the abilities of `GC_Unit`".into()))
    );
}

/// Two channels take turns, and the first modifier has a channel that means nothing for it.
#[test]
fn modifiers_of_a_channel_stand_together() {
    let modifier = |operation, value, channel: &str| Modifier {
        attribute: AttributeId::of("Health"),
        operation,
        magnitude: Magnitude::Value(value),
        channel: Some(channel.into()),
    };
    let mixed = EffectDef {
        modifiers: vec![
            modifier(Operation::Add, 4.0, "Aura"),
            modifier(Operation::Multiply, 1.5, "Buff"),
            modifier(Operation::Multiply, 2.0, "Aura"),
            modifier(Operation::Multiply, 1.25, "Buff"),
        ],
        ..on_health("GE_Mixed", Some(9.0), 0.0)
    };
    let content = yard(vec![mixed]);
    let act = Act::Apply {
        effect: "GE_Mixed".into(),
        to: "walker".into(),
        level: 1,
    };
    let replay = play_acts(&content, &[(0, act)]);
    let why = why(&replay, || Yard::new(&content), "walker.Health", 30, 9).unwrap();
    let steps: Vec<_> = why.modifiers.iter().map(|m| (m.value, m.to)).collect();
    assert_eq!(
        steps,
        [
            (4.0, Some(104.0)),
            (1.5, Some(156.0)),
            (1.25, Some(182.0)),
            (2.0, Some(364.0))
        ]
    );
    assert_eq!(why.value, 364.0);
}

/// Implements a game that behaves as the yard in it.
macro_rules! same_game {
    ($name:ident) => {
        impl Game for $name {
            const NAME: &'static str = "yard";

            type Input = Act;
            type Error = String;

            fn input(&mut self, input: &Act) -> Result<(), String> {
                self.0.input(input)
            }

            fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
                self.0.tick()
            }

            fn world(&self) -> &World {
                self.0.world()
            }

            fn world_mut(&mut self) -> &mut World {
                self.0.world_mut()
            }
        }
    };
}

/// A yard that doesn't say which input is behind an ability.
struct Silent(Yard);

same_game!(Silent);

impl Explain for Silent {
    fn entity(&self, name: &str) -> Option<Entity> {
        self.0.entity(name)
    }

    fn name(&self, entity: Entity) -> Option<String> {
        self.0.name(entity)
    }
}

#[test]
fn a_cast_without_a_known_input_is_by_the_game() {
    let content = fuse();
    let replay = play_acts(&content, &[(1, press("orc")), (3, press("dummy"))]);
    let fresh = || Silent(Yard::new(&content));
    let why = why(&replay, fresh, "walker.Health", 30, 9).unwrap();
    let last = why.changes.last().unwrap();
    assert_eq!(
        last.by.to_string(),
        "GE_Bang, applied when GE_Fuse ended, which was applied by GA_Bolt of dummy, cast at tick \
         4 by the game"
    );
    // That of the bang itself, not that of the fuse.
    assert_eq!(last.by.tick, Some(last.tick));
}

/// A yard that says of every active effect, whoever applied it, that it is from a trap with the name
/// of the effect.
struct Trapped(Yard);

same_game!(Trapped);

impl Explain for Trapped {
    fn entity(&self, name: &str) -> Option<Entity> {
        self.0.entity(name)
    }

    fn name(&self, entity: Entity) -> Option<String> {
        self.0.name(entity)
    }

    fn source(&self, target: Entity, effect: Handle) -> Option<Source> {
        let view = kepler_ugas::view(self.world(), target)?;
        let active = view.effects().find(|active| active.handle == effect)?;
        let content = kepler_ugas::content_of(self.world());
        Some(Source {
            kind: "trap",
            name: content.effect(active.effect)?.name.clone(),
        })
    }
}

#[test]
fn a_game_names_what_applied_an_effect() {
    let content = yard(vec![
        on_health("GE_Oil", Some(9.0), 1.0),
        on_health("GE_Hot tar", Some(9.0), 2.0),
        EffectDef {
            expiration_effects: vec![EffectId::of("GE_Bang")],
            ..on_health("GE_Fuse", Some(0.1), 1.0)
        },
        on_health("GE_Bang", None, -30.0),
    ]);
    let hazard = |effect: &str| Act::Hazard {
        effect: effect.into(),
        to: "walker".into(),
    };
    let by_input = Act::Apply {
        effect: "GE_Oil".into(),
        to: "walker".into(),
        level: 1,
    };
    let acts = [
        (0, by_input),
        (1, press("dummy")),
        (2, hazard("GE_Hot tar")),
        (3, hazard("GE_Fuse")),
    ];
    let replay = play_acts(&content, &acts);
    let fresh = || Trapped(Yard::new(&content));
    let ask = |replay: &Replay<Act>| {
        let why = why(replay, fresh, "walker.Health", 30, 9).unwrap();
        let modifiers = why.modifiers.iter().map(|m| m.by.to_string());
        let changes = why.changes.iter().map(|c| c.by.to_string());
        changes.chain(modifiers).collect::<Vec<_>>()
    };
    assert_eq!(
        ask(&replay),
        [
            "GE_Bang, applied when GE_Fuse ended, which was applied by trap GE_Fuse",
            "GE_Oil, applied at tick 0 by an input",
            "\"GE_Hot tar\", applied at tick 3 by trap \"GE_Hot tar\"",
            "GE_Oil, applied by GA_Bolt of dummy, cast at tick 2 by the game",
        ]
    );
    let fork = Fork::new(&replay, fresh(), 20).unwrap();
    let mut branch = fork.start(fresh(), HEADER, 0).unwrap();
    branch.follow(&replay).unwrap();
    assert_eq!(
        ask(&branch.finish().unwrap().0),
        [
            // The state only knows that no ability applied it.
            "GE_Oil, applied by trap GE_Oil before the replay begins",
            "\"GE_Hot tar\", applied by trap \"GE_Hot tar\" before the replay begins",
            "GE_Oil, applied by GA_Bolt of dummy, cast before the replay begins",
        ]
    );
}
