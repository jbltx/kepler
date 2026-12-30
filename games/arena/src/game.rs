//! The running game.

use crate::behavior::Behavior;
use crate::chase::{self, Strides};
use crate::minds::{
    DEADLINE, Death, Decision, Holds, Line, MOST_WORDS, Minds, Order, RoundState, SAYS_FOR, Seen,
    Sight,
};
use crate::perception::{self, Aware, Facing, START_FACING, start_facing};
use crate::regions::{self, Applied};
use crate::rounds::{self, Down, Outcome, Respawn, Round};
use crate::{Input, Setup};
use kepler_ecs::codec::{CodecError, Reader, Writer};
use kepler_ecs::{Entity, Part, Resource, Schedule, World};
use kepler_math::{Pcg32, Transform, Vec3};
use kepler_physics::{Body, Motion, Physics, Shape};
use kepler_replay::{Game, Place, Value};
use kepler_spatial::Regions;
use kepler_ugas::save::{self, CaptureError};
use kepler_ugas::{Anchor, AttributeId, EffectId, EffectSpec, InputId, TagId, Time, View};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use xxhash_rust::xxh3::xxh3_64;

/// Metres per second. UGAS's own player for the arena uses this, and no document has another.
pub const WALK_SPEED: f32 = 5.0;

/// Everybody has the body of a character in `kepler-physics`.
pub const BODY: Shape = Shape::Capsule {
    half: 0.5,
    radius: 0.35,
};
/// From the feet to the middle of the body.
pub(crate) const MIDDLE: f32 = 0.85;

/// A floor whose top is at height 0. The documents have none.
pub const GROUND: Shape = Shape::Box {
    half: Vec3::new(500.0, 0.5, 500.0),
};
pub const GROUND_POSITION: Vec3 = Vec3::new(0.0, -0.5, 0.0);

/// Which way the player wants to walk, as in [`Input::Move`].
#[derive(Default, Serialize, Deserialize)]
struct Walk([f32; 2]);

impl Resource for Walk {
    const NAME: &str = "arena.walk";
}

/// What the systems need of the [`Setup`]. A snapshot and a hash hold nothing of it.
pub(crate) struct Rules {
    pub player: Entity,
    required: Vec<TagId>,
    blocked: Vec<TagId>,
    /// For each region what it applies, in this order.
    pub regions: Vec<Vec<EffectId>>,
    /// Of everybody who does something by itself.
    pub behaviors: BTreeMap<Entity, Behavior>,
    /// The effect that says whom somebody sees.
    pub perceiving: Option<EffectId>,
    /// What somebody gets whose Health reaches 0. Without it, nobody goes down.
    pub death: Option<EffectId>,
    /// How the player stands up again. `None` if it doesn't.
    pub respawn: Option<Respawn>,
    /// Everybody on another team than the player. The round is won when all of them are down.
    pub foes: Vec<Entity>,
    /// What the player gets when the round is won or lost.
    pub won: Option<EffectId>,
    pub lost: Option<EffectId>,
}

struct Loaded(Arc<Rules>);

impl Part for Loaded {
    fn save(&self, _: &mut Writer) -> Result<(), CodecError> {
        Ok(())
    }
    fn load(&mut self, _: &mut Reader<'_>) -> Result<(), CodecError> {
        Ok(())
    }
}

impl Rules {
    const NAME: &str = "arena.rules";

    pub fn of(world: &World) -> Arc<Self> {
        world.part::<Loaded>(Self::NAME).0.clone()
    }

    /// Whether the tags of the player let it act, as the action set says. Nobody acts while down.
    fn can_act(&self, world: &World) -> bool {
        !world.read::<Down>().contains(self.player)
            && kepler_ugas::view(world, self.player).is_some_and(|view| {
                let has = |tag: &TagId| view.all_tag_count(*tag) > 0;
                self.required.iter().all(has) && !self.blocked.iter().any(has)
            })
    }
}

/// Everybody whose team is another one than the player's. Without teams, nobody.
fn foes(setup: &Setup, entities: &[Entity]) -> Vec<Entity> {
    let placements = &setup.scene.placements;
    let Some(own) = &placements[setup.player].team else {
        return vec![];
    };
    let teams = placements.iter().map(|p| p.team.as_ref());
    let foes = teams
        .zip(entities)
        .filter(|(team, _)| team.is_some_and(|t| t != own));
    foes.map(|(_, entity)| *entity).collect()
}

/// UGAS has positions in `f64`, physics in `f32`. Those that came from physics stay the same.
pub(crate) fn to_physics([x, y, z]: [f64; 3]) -> Vec3 {
    #[expect(clippy::cast_possible_truncation, reason = "`Setup` checks the range")]
    Vec3::new(x as f32, y as f32, z as f32)
}

/// Where the body of somebody with these feet is.
pub(crate) fn middle(feet: [f64; 3]) -> Vec3 {
    to_physics(feet) + Vec3::Y * MIDDLE
}

/// An input that the game can't take.
#[derive(Clone, Debug, PartialEq)]
pub enum NotTaken {
    /// Not two numbers from -1 to 1.
    Walk([f32; 2]),
    /// No ability has this input.
    Action(String),
    /// Nobody of this name walks by itself, so nobody can decide for it.
    Undriven(String),
    /// The character doesn't see whom it should chase.
    Unseen { character: String, target: String },
    /// Whom the character should chase is down: it stands nowhere. The character may not know yet,
    /// because it looks only every few ticks.
    Down(String),
    /// Words that are too long or hold a control character, such as a line break.
    Words(String),
}

impl fmt::Display for NotTaken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Walk(value) => write!(f, "{value:?} isn't two numbers from -1 to 1"),
            Self::Action(name) => write!(f, "no ability has the input `{name}`"),
            Self::Undriven(name) => write!(
                f,
                "nobody called `{name}` walks by itself, so nobody can decide for it"
            ),
            Self::Unseen { character, target } => write!(f, "`{character}` doesn't see `{target}`"),
            Self::Down(target) => write!(f, "`{target}` is down, so nobody can chase it"),
            Self::Words(character) => write!(
                f,
                "`{character}` says at most {MOST_WORDS} bytes, without control characters"
            ),
        }
    }
}

impl std::error::Error for NotTaken {}

/// Somebody in the arena, for whoever draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct Actor<'a> {
    pub entity: Entity,
    /// Its `instanceId` in the scene.
    pub name: Option<&'a str>,
    /// The name of its controller document, such as `Goblin`.
    pub controller: &'a str,
    pub team: Option<&'a str>,
    pub shape: Shape,
    /// The middle of the shape. `None` if the scene puts it nowhere.
    pub position: Option<Vec3>,
    pub health: Option<f64>,
    pub max_health: Option<f64>,
    pub mana: Option<f64>,
    pub max_mana: Option<f64>,
    /// Whether the keys move it.
    pub is_player: bool,
    /// Whether one of its abilities runs.
    pub is_casting: bool,
    pub is_on_cooldown: bool,
    /// Whether it has enough for one of its abilities, such as Mana.
    pub can_pay: bool,
    pub is_burning: bool,
    /// Whether its Health reached 0. Its body is then a ragdoll, see [`Arena::ragdoll`], and
    /// `position` is that of the pelvis.
    pub is_down: bool,
    /// The words that it says now, as text. See [`Input::Say`].
    pub says: Option<String>,
}

/// A world without parts that has finished this many ticks. Ticking it there would take time in
/// proportion to the tick, so it loads the snapshot of that state instead.
fn empty_at(tick: u64) -> World {
    let mut snapshot = World::new().save().expect("an empty world saves");
    // A header of 16 bytes ends with the hash of the body, which starts with the tick.
    let (header, body) = snapshot.split_at_mut(16);
    let mut at = Writer::new();
    at.value(&tick).expect("a tick encodes");
    body[..at.as_bytes().len()].copy_from_slice(at.as_bytes());
    header[8..].copy_from_slice(&xxh3_64(body).to_le_bytes());
    let mut world = World::new();
    world
        .load(&snapshot)
        .expect("a world without parts loads at any tick it can reach");
    world
}

/// A running game. The [crate](crate) says what happens in a tick.
pub struct Arena {
    world: World,
    schedule: Schedule,
    setup: Arc<Setup>,
    /// Of the placements, in their order. Nobody comes or goes.
    entities: Vec<Entity>,
}

impl Arena {
    /// The scene at tick 0. All that is random follows from the seed.
    #[must_use]
    pub fn new(setup: &Arc<Setup>, seed: u64) -> Self {
        Self::at(setup, seed, 0)
    }

    /// The scene as at tick 0, but at this tick: a new round in a run that goes on.
    fn at(setup: &Arc<Setup>, seed: u64, tick: u64) -> Self {
        let mut world = empty_at(tick);
        kepler_ugas::install(&mut world, Arc::clone(&setup.content));
        // Or UGAS would catch up on every tick before, at the next one.
        kepler_ugas::advance(&mut world, Time::from_ticks(tick)).expect("nothing is due yet");
        world.set_resource(Walk::default());
        world.set_resource(Applied::default());
        world.set_resource(Aware::default());
        world.set_resource(Strides::default());
        world.set_resource(Minds::default());
        world.register::<Facing>();
        world.register::<Down>();

        let mut physics = Physics::default();
        let ground = world.spawn();
        physics.add_body(ground, Body::new(GROUND, Motion::Static, GROUND_POSITION));
        // UGAS §18.3: the regions, then the placements, then who is inside.
        let mut regions = Regions::default();
        for region in &setup.regions {
            regions.add(region.clone()).expect("`Setup` checked it");
        }
        let mut seeds = Pcg32::new(seed, 0);
        let mut entities = vec![];
        let mut behaviors = BTreeMap::new();
        for placement in &setup.scene.placements {
            let entity = world.spawn();
            let seed = seeds.derive().state();
            kepler_ugas::add_controller(&mut world, entity, placement.config, seed)
                .expect("`load` checked it");
            if let Some(position) = placement.position {
                physics.add_character(entity, middle(position));
                world.insert(entity, Anchor { position });
            }
            if let Some(behavior) = &setup.behaviors.of[entities.len()] {
                if behavior.sight_range.is_some() {
                    let facing = start_facing(placement.rotation).expect("`Setup` checked it");
                    world.insert(entity, Facing(facing));
                }
                for attack in &behavior.attacks {
                    kepler_ugas::grant(&mut world, entity, *attack).expect("`load` checked it");
                }
                behaviors.insert(entity, behavior.clone());
            }
            entities.push(entity);
        }
        world.add_part(Physics::NAME, physics);
        world.add_part(Regions::NAME, regions);
        let regions = setup.scene.regions.iter();
        let effects = regions.map(|r| r.effects.iter().copied().chain(r.tags).collect());
        let rules = Rules {
            player: entities[setup.player],
            required: setup.actions.required.clone(),
            blocked: setup.actions.blocked.clone(),
            regions: effects.collect(),
            behaviors,
            perceiving: setup.behaviors.perceiving,
            death: setup.rounds.death,
            respawn: setup.rounds.spawn.map(|feet| Respawn {
                feet,
                ticks: setup.rounds.respawn,
                config: setup.scene.placements[setup.player].config,
            }),
            foes: foes(setup, &entities),
            won: setup.rounds.won,
            lost: setup.rounds.lost,
        };
        world.set_resource(Round {
            lives: setup.rounds.lives,
            seeds,
            outcome: None,
        });
        world.add_part(Rules::NAME, Loaded(Arc::new(rules)));
        regions::update(&mut world);

        let mut schedule = Schedule::new();
        schedule
            .add("respawns", rounds::respawns)
            .add("movement", movement)
            .add("chase", chase::update)
            .add("physics", physics_step)
            .add("regions", regions::update)
            .add("perception", perception::update)
            .add("effects", kepler_ugas::tick)
            .add("deaths", rounds::deaths)
            .add("outcome", rounds::outcome);
        Self {
            world,
            schedule,
            setup: Arc::clone(setup),
            entities,
        }
    }

    #[must_use]
    pub fn setup(&self) -> &Setup {
        &self.setup
    }

    /// Everybody, in the order of the scene.
    pub fn actors(&self) -> impl Iterator<Item = Actor<'_>> {
        let placements = self.entities.iter().zip(&self.setup.scene.placements);
        placements.enumerate().map(|(i, (&entity, placement))| {
            let physics = self.world.part::<Physics>(Physics::NAME);
            let view = kepler_ugas::view(&self.world, entity);
            let value = |name| view.as_ref()?.current(AttributeId::of(name));
            let has = |tag| {
                let view = view.as_ref();
                view.is_some_and(|view| view.all_tag_count(TagId::of(tag)) > 0)
            };
            Actor {
                entity,
                name: placement.instance.as_deref(),
                controller: &placement.controller,
                team: placement.team.as_deref(),
                shape: BODY,
                position: physics.transform(entity).map(|t| t.position).or_else(|| {
                    let ragdoll = rounds::ragdoll(&self.world, entity);
                    ragdoll.first().map(|(_, at)| at.position)
                }),
                health: value("Health"),
                max_health: value("MaxHealth"),
                mana: value("Mana"),
                max_mana: self.setup.most_mana[i],
                is_player: i == self.setup.player,
                is_casting: view
                    .as_ref()
                    .is_some_and(|view| view.grants().iter().any(|g| view.is_active(g.handle))),
                can_pay: view.as_ref().is_some_and(|view| self.can_pay(view)),
                // Every cooldown gives a tag below this one.
                is_on_cooldown: has("Cooldown"),
                is_burning: has("State.Debuff.Burning"),
                is_down: self.world.read::<Down>().contains(entity),
                says: self.says(entity),
            }
        })
    }

    fn can_pay(&self, view: &View) -> bool {
        view.grants().iter().any(|grant| {
            let ability = self.setup.content.ability(grant.ability);
            ability.is_some_and(|ability| {
                ability.cost.is_none_or(|effect| {
                    view.affordable(EffectSpec {
                        level: grant.level,
                        ..EffectSpec::new(effect)
                    })
                })
            })
        })
    }

    /// Everybody with a name: the `instanceId`, or else the place in the scene, such as
    /// `placements/2`.
    pub fn names(&self) -> impl Iterator<Item = (String, Entity)> {
        let placements = self.setup.scene.placements.iter().enumerate();
        let names = placements.map(|(i, p)| {
            let name = p.instance.clone();
            name.unwrap_or_else(|| format!("placements/{i}"))
        });
        names.zip(self.entities.iter().copied())
    }

    /// The entity with one of the [`names`](Self::names).
    #[must_use]
    pub fn entity(&self, name: &str) -> Option<Entity> {
        self.names().find(|(n, _)| n == name).map(|(_, e)| e)
    }

    /// How the round ended, if it did.
    #[must_use]
    pub fn outcome(&self) -> Option<Outcome> {
        self.world.resource::<Round>().outcome
    }

    /// The shape and place of each part of somebody's ragdoll, the pelvis first. Empty while it
    /// stands.
    #[must_use]
    pub fn ragdoll(&self, entity: Entity) -> Vec<(Shape, Transform)> {
        rounds::ragdoll(&self.world, entity)
    }

    /// What UGAS knows about somebody.
    #[must_use]
    pub fn view(&self, name: &str) -> Option<View<'_>> {
        kepler_ugas::view(&self.world, self.entity(name)?)
    }

    /// The Current Value of an attribute.
    #[must_use]
    pub fn value(&self, name: &str, attribute: &str) -> Option<f64> {
        self.view(name)?.current(AttributeId::of(attribute))
    }

    /// The names of the regions that somebody is inside, in the order of the scene.
    #[must_use]
    pub fn regions_of(&self, name: &str) -> Vec<&str> {
        let Some(entity) = self.entity(name) else {
            return vec![];
        };
        let regions = self.world.part::<Regions>(Regions::NAME);
        let all = regions.ids().zip(&self.setup.scene.regions);
        all.filter(|(id, _)| regions.inside(*id).contains(&entity))
            .map(|(_, region)| &region.name[..])
            .collect()
    }

    /// Whom somebody saw when it last looked, by [`names`](Self::names), in the order of the scene.
    #[must_use]
    pub fn aware_of(&self, name: &str) -> Vec<String> {
        let Some(observer) = self.entity(name) else {
            return vec![];
        };
        let seen = self.world.resource::<Aware>().seen_by(observer);
        let names = self.names().filter(|(_, e)| seen.contains(e));
        names.map(|(name, _)| name).collect()
    }

    /// Somebody as a UGAS save document. It has none of the effects of a region: the document can't
    /// say yet which regions it is in, and a load elsewhere must not leave it burning for good. That
    /// includes an effect from elsewhere that a region's merged into: leaving would end it, too.
    ///
    /// UGAS §14.2 also wants what is due at this instant to happen first, so this can change the world.
    ///
    /// # Errors
    /// As [`save::capture_without`].
    pub fn save_document(&mut self, name: &str) -> Result<save::Snapshot, CaptureError> {
        let entity = self.entity(name).ok_or(CaptureError::NoController)?;
        let mut left_out = self.world.resource::<Applied>().to(entity);
        left_out.extend(self.world.resource::<Aware>().handles(entity));
        save::capture_without(&mut self.world, entity, name, &left_out)
    }
}

impl Arena {
    /// The character of this name, if somebody can drive it: it walks by itself.
    fn driven(&self, rules: &Rules, name: &str) -> Result<Entity, NotTaken> {
        let walks = |e: &Entity| {
            rules
                .behaviors
                .get(e)
                .is_some_and(|b| b.chase_speed.is_some())
        };
        let undriven = || NotTaken::Undriven(name.to_owned());
        self.entity(name).filter(walks).ok_or_else(undriven)
    }

    /// Starts a new round at this tick, as the scene starts. Its randomness follows from the round
    /// before, so the state alone says what comes next.
    fn restart(&mut self) {
        let seed = self.world.resource_mut::<Round>().seeds.derive().state();
        *self = Self::at(&self.setup, seed, self.world.tick());
    }

    /// The words that somebody says now.
    fn says(&self, entity: Entity) -> Option<String> {
        let minds = self.world.resource::<Minds>();
        let line = minds.0.get(&entity)?.line.as_ref()?;
        (self.world.tick() < line.until).then(|| line.words.clone())
    }

    /// Shows words above a character for [`SAYS_FOR`] ticks. Empty words end those that show.
    fn say(&self, rules: &Rules, name: &str, words: &str) -> Result<(), NotTaken> {
        let character = self.driven(rules, name)?;
        if words.len() > MOST_WORDS || words.chars().any(char::is_control) {
            return Err(NotTaken::Words(name.to_owned()));
        }
        let line = (!words.is_empty()).then(|| Line {
            words: words.to_owned(),
            until: self.world.tick().saturating_add(SAYS_FOR),
        });
        let mut minds = self.world.resource_mut::<Minds>();
        let mind = minds.0.entry(character).or_default();
        mind.line = line;
        mind.forget(self.world.tick());
        Ok(())
    }

    /// Keeps a decision for a character until the [`DEADLINE`].
    fn decide(&self, rules: &Rules, name: &str, decision: &Decision) -> Result<(), NotTaken> {
        let character = self.driven(rules, name)?;
        let order = match decision {
            Decision::Walk(way) => {
                // Also refuses a NaN.
                if !way.iter().all(|v| (-1.0..=1.0).contains(v)) {
                    return Err(NotTaken::Walk(*way));
                }
                Order::Walk(*way)
            }
            Decision::Chase(target) => {
                let seen = self.world.resource::<Aware>().seen_by(character);
                let unseen = || NotTaken::Unseen {
                    character: name.to_owned(),
                    target: target.clone(),
                };
                let named = target;
                let target = self.entity(target).filter(|t| seen.contains(t));
                let target = target.ok_or_else(unseen)?;
                // What it saw may be older than the fall. An order on a fallen target would hold
                // for its next life, which `rounds::fall` can no longer end.
                if self.world.read::<Anchor>().get(target).is_none() {
                    return Err(NotTaken::Down(named.clone()));
                }
                Order::Chase(target)
            }
            Decision::Stand => Order::Stand,
        };
        let until = self.world.tick().saturating_add(DEADLINE);
        let mut minds = self.world.resource_mut::<Minds>();
        minds.0.entry(character).or_default().holds = Some(Holds { order, until });
        Ok(())
    }

    /// What a character perceives: itself, whom it saw when it last looked, the decision that
    /// holds, the round and the deaths that it saw. Also while it is down, but then it sees nobody.
    /// Nor does it see anybody who went down since it last looked. `None` if nobody has this name.
    #[must_use]
    pub fn sight(&self, name: &str) -> Option<Sight> {
        let character = self.entity(name)?;
        let name_of = |entity: Entity| self.names().find(|(_, e)| *e == entity).map(|(n, _)| n);
        let anchor = |entity: Entity| self.world.read::<Anchor>().get(entity).map(|a| a.position);
        // Only the character itself may lie as a ragdoll: whom it saw may have gone down since.
        let seen = |entity: Entity| {
            let name = name_of(entity)?;
            let index = self.entities.iter().position(|e| *e == entity)?;
            let pelvis = || {
                if entity != character {
                    return None;
                }
                let (_, at) = *rounds::ragdoll(&self.world, entity).first()?;
                let p = at.position;
                Some([f64::from(p.x), f64::from(p.y), f64::from(p.z)])
            };
            let position = anchor(entity).or_else(pelvis)?;
            Some(Seen {
                team: self.setup.scene.placements[index].team.clone(),
                health: self.value(&name, "Health"),
                name,
                position,
            })
        };
        let me = seen(character)?;
        // What it saw is older than its fall: perception looks only when the observer is due.
        let aware = match anchor(character) {
            Some(_) => self.world.resource::<Aware>().seen_by(character),
            None => vec![],
        };
        // The lowest entity first, so in the order of the scene.
        let sees = aware.into_iter().filter_map(seen).collect();
        let facing = self
            .world
            .read::<Facing>()
            .get(character)
            .map_or(START_FACING, |f| f.0);
        let minds = self.world.resource::<Minds>();
        let falls = minds.0.get(&character).map_or(&[][..], |m| &m.falls);
        let deaths = falls
            .iter()
            .filter_map(|fall| {
                Some(Death {
                    name: name_of(fall.who)?,
                    tick: fall.tick,
                })
            })
            .collect();
        let mind = minds.0.get(&character).and_then(|m| m.holds);
        drop(minds);
        let mind = mind.filter(|m| self.world.tick() < m.until);
        let decision = mind.and_then(|m| match m.order {
            Order::Walk(way) => Some(Decision::Walk(way)),
            // Also one that is down and stands nowhere.
            Order::Chase(target) => {
                let (name, _) = self.names().find(|(_, e)| *e == target)?;
                Some(Decision::Chase(name))
            }
            Order::Stand => Some(Decision::Stand),
        });
        Some(Sight {
            tick: self.world.tick(),
            me,
            facing,
            sees,
            decision,
            until: mind.map(|m| m.until),
            round: match self.outcome() {
                None => RoundState::Running,
                Some(Outcome::Won) => RoundState::Won,
                Some(Outcome::Lost) => RoundState::Lost,
            },
            lives: self.world.resource::<Round>().lives,
            deaths,
        })
    }
}

impl Game for Arena {
    const NAME: &'static str = "arena";

    type Input = Input;
    type Error = NotTaken;

    /// While the tags of the player don't let it act, an input is taken and does nothing.
    fn input(&mut self, input: &Input) -> Result<(), NotTaken> {
        let rules = Rules::of(&self.world);
        match input {
            Input::Move(value) => {
                // Also refuses a NaN.
                if !value.iter().all(|v| (-1.0..=1.0).contains(v)) {
                    return Err(NotTaken::Walk(*value));
                }
                self.world.resource_mut::<Walk>().0 = *value;
            }
            Input::Press(action) => {
                if !self.setup.actions.presses.contains(action) {
                    return Err(NotTaken::Action(action.clone()));
                }
                if rules.can_act(&self.world) {
                    let input = InputId::of(action);
                    // An ability that can't start, such as one on cooldown, is no error.
                    kepler_ugas::trigger(&mut self.world, rules.player, input, None);
                }
            }
            Input::Decide {
                character,
                decision,
            } => self.decide(&rules, character, decision)?,
            Input::Say { character, words } => self.say(&rules, character, words)?,
            Input::Restart => self.restart(),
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

    fn check(&self) -> Result<(), String> {
        // Each tick of the world moves the clock to its end, so they must agree (UGAS §14.6).
        let expected = kepler_ugas::Time::from_ticks(self.world.tick());
        kepler_ugas::check(&self.world, Some(expected)).map_err(|unfit| unfit.to_string())
    }

    fn values(&self) -> BTreeMap<Place, Value> {
        self.readings()
    }
}

/// Stops a player who can't act. It stays there until its next [`Input::Move`], also when it can act
/// again: UGAS §11.10 wants a new press then.
fn movement(world: &mut World) {
    if !Rules::of(world).can_act(world) {
        world.resource_mut::<Walk>().0 = [0.0; 2];
    }
}

fn physics_step(world: &mut World) {
    let [right, forward] = world.resource::<Walk>().0;
    // Forward is -Z.
    let mut way = Vec3::new(right, 0.0, -forward);
    // Two keys at once don't make it faster. A stick that is pushed halfway makes it slower.
    if way.length_squared() > 1.0 {
        way = way / way.length();
    }
    let velocity = way * WALK_SPEED;
    let mut walk = world.resource::<Strides>().0.clone();
    walk.insert(Rules::of(world).player, [velocity.x, velocity.z]);
    let mut physics = world.part_mut::<Physics>(Physics::NAME);
    physics.step(&walk);
    for (entity, anchor) in world.write::<Anchor>().iter_mut() {
        let body = physics
            .transform(entity)
            .expect("who is somewhere has a body");
        let feet = body.position - Vec3::Y * MIDDLE;
        anchor.position = [feet.x, feet.y, feet.z].map(f64::from);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DOCUMENTS;

    #[test]
    fn an_empty_world_at_a_tick_is_one_that_ticked_so_often() {
        let schedule = Schedule::new();
        let mut ticked = World::new();
        for tick in 0..5 {
            let at = empty_at(tick);
            assert_eq!(at.tick(), tick);
            assert_eq!(at.save().unwrap(), ticked.save().unwrap());
            schedule.tick(&mut ticked).unwrap();
        }
    }

    /// Goblin-1, driven, after it walked until it sees the hero.
    fn goblin_that_sees_the_hero() -> Arena {
        let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        let mut arena = Arena::new(&setup, 7);
        let walk = Input::Decide {
            character: "goblin-1".into(),
            decision: Decision::Walk([-1.0, -0.6]),
        };
        arena.input(&walk).unwrap();
        while arena.sight("goblin-1").unwrap().sees.is_empty() {
            assert!(arena.world.tick() < DEADLINE, "goblin-1 never saw the hero");
            arena.tick().unwrap();
        }
        arena
    }

    fn deaths(arena: &Arena) -> Vec<String> {
        let deaths = arena.sight("goblin-1").unwrap().deaths;
        deaths.into_iter().map(|d| d.name).collect()
    }

    /// Between two looks the goblin is still aware of the hero. Once it is down, it saw nothing.
    #[test]
    fn a_goblin_that_went_down_records_no_later_death() {
        let mut arena = goblin_that_sees_the_hero();
        let goblin = arena.entity("goblin-1").unwrap();
        let hero = arena.entity("player-1").unwrap();
        rounds::fall(&mut arena.world, goblin);
        // A tick without systems, so the goblin doesn't look again.
        Schedule::new().tick(&mut arena.world).unwrap();
        rounds::fall(&mut arena.world, hero);
        assert_eq!(deaths(&arena), ["goblin-1"]);
    }

    /// Who goes down at the same tick saw the other one go down, in either order.
    #[test]
    fn a_goblin_that_goes_down_at_the_same_tick_records_the_death() {
        let mut arena = goblin_that_sees_the_hero();
        let goblin = arena.entity("goblin-1").unwrap();
        let hero = arena.entity("player-1").unwrap();
        rounds::fall(&mut arena.world, goblin);
        rounds::fall(&mut arena.world, hero);
        assert_eq!(deaths(&arena), ["goblin-1", "player-1"]);
    }

    #[test]
    fn a_restart_late_in_a_long_run_takes_no_longer() {
        // Ticking an empty world this far would take hours.
        let tick = 1 << 40;
        let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        let mut arena = Arena::at(&setup, 7, tick);
        assert_eq!(arena.world().tick(), tick);
        arena.tick().unwrap();
        assert_eq!(arena.world().tick(), tick + 1);
    }
}
