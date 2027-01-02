//! How arena looks: simple shapes, and bars for what a player must know. All of it follows from the
//! state and the events of the ticks so far.

use crate::{
    figure::{self, Character, Characters, Posed},
    follow::{RIGHT, TO_EYE, UP},
    show::{Place, Seen, Show},
};
#[cfg(test)]
use kepler_anim::Doing;
use kepler_anim::{Animator, Ik, States, TICKS_PER_SECOND};
use kepler_arena::{
    Actor, Arena, DOCUMENTS, GROUND, GROUND_POSITION, Happened, Input, Outcome, RENDER,
    SCREEN_FLAGS, SCREEN_NUMBERS, SCREENS, Setup, on_ground,
};
use kepler_audio::{Cue, Kind, Sounds};
use kepler_ecs::Entity;
use kepler_math::{Quat, Transform, Vec3};
use kepler_render::{Shape, Thing};
use kepler_replay::{Game, Header};
use kepler_ugas::CueKind;
use kepler_ui::{Color, Edges, Names, Occlusion, Screen, Shown, Tag, Values};
use std::{
    collections::{BTreeMap, BTreeSet},
    f32::consts::{FRAC_PI_2, PI, TAU},
    sync::Arc,
};

/// Every run is the same. Nothing in the documents is random yet.
const SEED: u64 = 7;

/// What the screens of this sample can show. Its show fills them in.
pub const NAMES: Names<'static> = Names {
    numbers: &SCREEN_NUMBERS,
    flags: &SCREEN_FLAGS,
    texts: &[],
};

/// The screens of this sample.
///
/// # Errors
/// All that is wrong with them.
pub fn screens() -> Result<Vec<Screen>, String> {
    crate::hud::read(&SCREENS, "ui/", &NAMES)
}

const FLOOR: [u8; 3] = [126, 134, 128];
const FRIEND: [u8; 3] = [52, 120, 246];
const ENEMY: [u8; 3] = [206, 52, 70];
const DOWN: [u8; 3] = [92, 92, 98];
const WHITE: [u8; 3] = [255, 255, 255];
const DARK: [u8; 3] = [24, 26, 34];
const EMPTY: [u8; 3] = [150, 12, 30];
const HEALTH: [u8; 3] = [86, 214, 92];
const MANA: [u8; 3] = [92, 172, 255];
const READY: [u8; 3] = [255, 190, 40];
const NOT_READY: [u8; 3] = [150, 112, 60];
/// From the outside to the middle.
const LAVA: [[u8; 3]; 3] = [[150, 36, 16], [226, 78, 20], [255, 128, 30]];
const FIRE: [[u8; 3]; 2] = [[255, 120, 20], [255, 214, 90]];
/// Also clear in front of the lava.
const FLAMES: [[u8; 3]; 2] = [[196, 22, 12], [255, 240, 150]];

/// How long a hit can be seen, in ticks.
const HIT: u64 = 24;
/// How long somebody who lost Health is white, in ticks.
const HURT: u64 = 7;
/// How long somebody who lost Health plays the clip for a hit, in ticks.
const HIT_CLIP: u64 = 30;
/// How far somebody goes in a tick before it counts as walking, in metres: 6 cm a second.
const STEP: f32 = 0.001;
/// How long the flash of a cue lasts, in ticks.
const FLASH: u64 = 10;
/// How long an ember of the lava flies, in ticks.
const EMBER: u64 = 30;

/// Which sound each cue plays.
const SOUNDS: &str = include_str!("../../../games/arena/legacy/sounds.toml");

/// What the characters do, as far as their clips go.
const STATES: &str = include_str!("../../../games/arena/legacy/states.toml");

/// The states, from the `states.toml`.
#[must_use]
pub fn states() -> States {
    States::new(STATES).expect("the states.toml reads")
}

/// The states of the `states.toml` by their names, for tests. The show itself goes by the signs, roles and rest of
/// its table, so that a project can name its states as it likes.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Named {
    pub idle: Doing,
    pub walk: Doing,
    pub run: Doing,
    pub cast: Doing,
    pub hit: Doing,
    pub down: Doing,
    pub rise: Doing,
}

/// The states, by name.
#[cfg(test)]
pub fn named() -> Named {
    let states = states();
    let get =
        |name| (states.get(name)).unwrap_or_else(|| panic!("the states.toml has no state {name}"));
    Named {
        idle: get("idle"),
        walk: get("walk"),
        run: get("run"),
        cast: get("cast"),
        hit: get("hit"),
        down: get("down"),
        rise: get("rise"),
    }
}

/// Its post effects and quality presets, from `render/`.
#[must_use]
pub fn look() -> crate::look::Look {
    crate::look::Look::from_files(&RENDER)
}

/// The sounds, from the `sounds.toml`.
#[must_use]
pub fn sounds() -> Sounds {
    Sounds::new(SOUNDS).expect("arena's sounds.toml reads")
}

/// The cue of `lava_burn_effect.yaml`.
#[cfg(test)]
const LAVA_CUE: &str = "GameplayCue.Lava.Burn";
#[cfg(test)]
const LAVA_EFFECT: &str = "LavaBurnEffect";
/// The documents have no cue when the hero starts a cast, or when the round ends.
const CAST_CUE: &str = "GameplayCue.Fireball.Cast";
const WON_CUE: &str = "GameplayCue.Round.Won";
const LOST_CUE: &str = "GameplayCue.Round.Lost";
/// The cues that wait for [`Show::heard`]. Without a device nobody asks, and older ones go. Loops
/// wait in [`ArenaShow::loops`] instead: a lost `Remove` would never stop one.
const HEARD: usize = 256;

/// Where the tags of a character are, from the middle of its body: above its bars.
pub const TAGS: f32 = 1.75;
/// How far a bubble is above a name, in points.
pub const ABOVE_NAME: f32 = 24.0;

/// The parts of [`Seen::key`]. Each has room up to the next.
mod part {
    pub const BODY: u16 = 0;
    pub const HORNS: u16 = 1;
    pub const ORB: u16 = 3;
    pub const BARS: u16 = 10;
    pub const FLAMES: u16 = 20;
    pub const EMBERS: u16 = 32;
    pub const MARK: u16 = 40;
    pub const TRAIL: u16 = 50;
    pub const BURST: u16 = 70;
    pub const FLASH: u16 = 90;
    pub const GROUND: u16 = 100;
    /// Up to 1000 for each region.
    pub const REGIONS: u16 = 1000;
}

pub struct ArenaShow {
    setup: Arc<Setup>,
    casts: BTreeMap<Entity, Cast>,
    /// The last one. Two at once would need another cast within [`HIT`].
    hit: Option<Hit>,
    /// The Health at the last tick, and the last tick that took some of it.
    health: BTreeMap<Entity, (f64, Option<u64>)>,
    /// The last cue that executed on somebody, at this tick.
    flashes: BTreeMap<Entity, u64>,
    /// Who stands in the lava, since this tick.
    burning: BTreeMap<Entity, u64>,
    heard: Vec<Cue>,
    /// How many more `Add` than `Remove` of each looping cue since [`Show::heard`], by tag and
    /// effect. It has one entry per loop however long nobody asks.
    loops: BTreeMap<(String, String), i64>,
    /// Which cues loop, from the `sounds.toml`.
    sounds: Sounds,
    /// What its characters do, from the `states.toml`.
    states: States,
    /// How the round ended, once it did.
    outcome: Option<Outcome>,
    /// Models instead of shapes, if there are any.
    characters: Option<Characters>,
    bodies: BTreeMap<Entity, Body>,
}

/// What a model needs to know about the ticks before.
struct Body {
    animator: Animator,
    /// The place at the last tick.
    place: Vec3,
    /// Where it last walked to.
    facing: Quat,
    /// Where its planted feet are held.
    ik: Ik,
}

/// The last ability that somebody started.
struct Cast {
    tick: u64,
    seconds: f64,
    cooldown: Option<f64>,
}

struct Hit {
    tick: u64,
    from: Option<Vec3>,
    to: Vec3,
}

impl ArenaShow {
    pub fn new(setup: Arc<Setup>) -> Self {
        Self {
            setup,
            casts: BTreeMap::new(),
            hit: None,
            health: BTreeMap::new(),
            characters: None,
            bodies: BTreeMap::new(),
            flashes: BTreeMap::new(),
            burning: BTreeMap::new(),
            heard: vec![],
            loops: BTreeMap::new(),
            sounds: sounds(),
            states: states(),
            outcome: None,
        }
    }

    /// Plays the clips of these states, and not of the `states.toml` above. The characters should
    /// have their clips from the same.
    #[must_use]
    pub fn with_states(mut self, states: States) -> Self {
        self.states = states;
        self
    }

    /// Draws the characters with these models, and not as shapes.
    pub fn with_characters(mut self, characters: Option<Characters>) -> Self {
        self.characters = characters;
        self
    }

    /// Keeps a cue for [`Show::heard`].
    fn cue(&mut self, cue: Cue) {
        let looping = self.sounds.loops(&cue.tag, &cue.effect);
        let step = match cue.kind {
            Kind::Add => 1,
            Kind::Remove => -1,
            Kind::Execute => 0,
        };
        if looping && step != 0 {
            *self.loops.entry((cue.tag, cue.effect)).or_default() += step;
        } else {
            self.heard.push(cue);
        }
    }

    /// `shown` is where the others are shown, if not where the game has them.
    fn remember(&mut self, arena: &Arena, shown: &BTreeMap<Entity, Place>) {
        let tick = arena.world().tick();
        let place = |entity| arena.actors().find(|a| a.entity == entity)?.position;
        for happened in arena.happened() {
            match happened {
                Happened::Cast {
                    by,
                    seconds,
                    cooldown,
                } => {
                    if arena.actors().any(|a| a.entity == by && a.is_player) {
                        self.cue(Cue::new(CAST_CUE, "", Kind::Execute));
                    }
                    // It began when this tick did.
                    let tick = tick.saturating_sub(1);
                    self.casts.insert(
                        by,
                        Cast {
                            tick,
                            seconds,
                            cooldown,
                        },
                    );
                }
                Happened::Hit { target } => {
                    // UGAS doesn't say who hit. Only one of them can cast.
                    let from = self.casts.keys().next().and_then(|by| place(*by));
                    if let Some(to) = place(target) {
                        self.hit = Some(Hit { tick, from, to });
                    }
                }
            }
        }
        self.hit.take_if(|hit| tick - hit.tick >= HIT);
        for cued in arena.cues() {
            let kind = match cued.kind {
                CueKind::Execute => Kind::Execute,
                CueKind::Add => Kind::Add,
                CueKind::Remove => Kind::Remove,
            };
            if kind == Kind::Execute {
                self.flashes.insert(cued.target, tick);
            }
            self.cue(Cue::new(cued.tag, cued.effect, kind));
        }
        self.flashes.retain(|_, at| tick - *at < FLASH);
        let burning: BTreeSet<_> = arena
            .actors()
            .filter(|a| a.is_burning)
            .map(|a| a.entity)
            .collect();
        self.burning.retain(|e, _| burning.contains(e));
        for entity in burning {
            self.burning.entry(entity).or_insert(tick);
        }
        if let (None, Some(outcome)) = (self.outcome, arena.outcome()) {
            self.outcome = Some(outcome);
            let tag = match outcome {
                Outcome::Won => WON_CUE,
                Outcome::Lost => LOST_CUE,
            };
            self.cue(Cue::new(tag, "", Kind::Execute));
        }
        let over = self.heard.len().saturating_sub(HEARD);
        self.heard.drain(..over);
        for actor in arena.actors() {
            let health = actor.health.unwrap_or_default();
            let (before, hurt) = self.health.entry(actor.entity).or_insert((health, None));
            if health < *before {
                *hurt = Some(tick);
            }
            *before = health;
        }
        if self.characters.is_some() {
            for actor in arena.actors() {
                // The own one is never shown elsewhere.
                let place = (!actor.is_player)
                    .then(|| shown.get(&actor.entity).copied())
                    .flatten();
                self.body(actor, place, tick);
            }
        }
    }

    /// What the actor does, for the clip of its model, and where it faces. Both follow the way it
    /// is shown on, `place` if there is one: an other one shown where the server had it turns and
    /// walks as it moves there, and not as the prediction moves it.
    fn body(&mut self, actor: Actor, shown: Option<Place>, tick: u64) {
        let Some(place) = shown.map(|shown| shown.at).or(actor.position) else {
            return;
        };
        let hurt = self.health.get(&actor.entity).and_then(|(_, hurt)| *hurt);
        let down = self.states.when("down");
        let body = self.bodies.entry(actor.entity).or_insert(Body {
            animator: Animator::new(self.states.rest(), tick),
            place,
            facing: Quat::IDENTITY,
            ik: Ik::default(),
        });
        // A tick's step. One shown elsewhere moves in the time between frames, which can be more
        // or less than a tick: its way says how fast.
        let step = shown.map_or(place - body.place, |shown| shown.per_tick);
        let step = Vec3::new(step.x, 0.0, step.z);
        let is_down = is_down(&actor);
        // Up from down, the character stands somewhere else: a new life starts at the spawn point.
        let got_up = !is_down && Some(body.animator.doing()) == down;
        let is_moving = !is_down && !got_up && step.length() > STEP;
        if is_moving {
            // A glTF model faces +Z.
            let yaw = kepler_math::f32::atan2(step.x, step.z);
            body.facing = Quat::from_axis_angle(Vec3::Y, yaw);
        }
        let was_hit = hurt.is_some_and(|hurt| tick - hurt < HIT_CLIP);
        let signs = [
            ("down", is_down),
            ("hit", was_hit),
            ("casting", actor.is_casting),
            ("moving", is_moving),
        ];
        let signs: Vec<_> = (signs.iter()).filter(|s| s.1).map(|s| s.0).collect();
        let mut doing = self.states.of(&signs);
        // The walk or the run, from the speed, plays as fast as the character goes, so that its
        // feet stay put on the floor.
        let mut rate = 1.0;
        if let Some(characters) = &self.characters
            && characters.of(&actor).roles.walk == Some(doing)
        {
            let character = characters.of(&actor);
            let speed = step.length() * TICKS_PER_SECOND;
            let scale = character.scale(&actor.shape);
            doing = character.gait(speed, scale).unwrap_or(doing);
            rate = character.rate(doing, speed, scale);
        }
        if let Some(characters) = &self.characters {
            let character = characters.of(&actor);
            doing = body
                .animator
                .after(doing, &character.model, &character.clips, tick);
        }
        body.animator.update_at_rate(doing, tick, rate);
        body.place = place;
        if let Some(characters) = &self.characters {
            let character = characters.of(&actor);
            let scale = character.scale(&actor.shape);
            let at = Transform {
                position: model_at(&actor, place, character, scale),
                rotation: body.facing,
            };
            let model = &character.model;
            let (clip, seconds) = body.animator.time(model, &character.clips, tick, 0.0);
            body.ik
                .update(model, clip, seconds, &figure::place(at, scale), &[]);
        }
    }

    fn actor(&self, actor: &Actor, friends: Option<&str>, tick: u64, seen: &mut Vec<Seen>) {
        let Some(middle) = actor.position else { return };
        let entity = actor.entity;
        let kepler_physics::Shape::Capsule { half, radius } = actor.shape else {
            unreachable!("everybody in arena is a capsule");
        };
        let feet = middle - Vec3::Y * (half + radius);
        let is_down = is_down(actor);
        let is_friend = actor.is_player || actor.team == friends;
        let team = if is_friend { FRIEND } else { ENEMY };
        let hurt = self.health.get(&entity).and_then(|(_, hurt)| *hurt);

        let color = if hurt.is_some_and(|hurt| tick - hurt < HURT) {
            WHITE
        } else if is_down {
            DOWN
        } else {
            team
        };
        let mut at = Transform {
            position: middle,
            ..Transform::default()
        };
        if is_down {
            // On the back, and on the floor.
            at.position = feet + Vec3::Y * radius;
            at.rotation = Quat::from_axis_angle(Vec3::Z, FRAC_PI_2);
        }
        let body = Thing {
            shape: Shape::Capsule { half, radius },
            at,
            color,
            squares: false,
            material: kepler_render::Material::PLAIN,
            glow: 0.0,
        };
        let tags = if is_down { vec![] } else { tags(actor) };
        let model = self.characters.as_ref().zip(self.bodies.get(&entity));
        if let Some((characters, model)) = model {
            let character = characters.of(actor);
            let scale = character.scale(&actor.shape);
            let posed = Posed {
                character: character.clone(),
                animator: model.animator,
                tick,
                scale,
                stretch: crate::figure::PLAIN,
                offset: model_at(actor, middle, character, scale) - middle,
                ik: model.ik.clone(),
            };
            let place = Thing {
                at: Transform {
                    position: middle,
                    rotation: model.facing,
                },
                ..body
            };
            seen.push(Seen {
                is_focus: actor.is_player,
                figure: Some(posed),
                tags,
                ..Seen::thing(entity, part::BODY, place)
            });
        } else {
            seen.push(Seen {
                is_focus: actor.is_player,
                tags,
                ..Seen::thing(entity, part::BODY, body)
            });
        }
        // Not only the color tells an enemy.
        if !is_friend && model.is_none() {
            for (i, side) in (0..).zip([-1.0, 1.0]) {
                let local = Vec3::new(side * 0.24, half + radius, 0.0);
                let horn = Thing {
                    shape: Shape::Capsule {
                        half: 0.13,
                        radius: 0.07,
                    },
                    at: Transform {
                        position: at.apply(local),
                        rotation: at.rotation * Quat::from_axis_angle(Vec3::Z, side * -0.5),
                    },
                    color,
                    squares: false,
                    material: kepler_render::Material::PLAIN,
                    glow: 0.0,
                };
                seen.push(Seen::thing(entity, part::HORNS + i, horn));
            }
        }
        // It keeps clear of the lava, which lies on the floor too.
        let mark = feet + Vec3::Y * 0.08;
        let mark_color = mix(team, WHITE, if is_friend { 0.45 } else { 0.0 });
        seen.extend(disc(entity, part::MARK, mark, 0.62, 8, mark_color));

        self.bars(actor, middle, tick, seen);
        if actor.is_burning {
            flames(entity, feet, tick, seen);
        }
        if let Some(since) = self.burning.get(&entity) {
            embers(entity, feet, tick - since, seen);
        }
        if let Some(at) = self.flashes.get(&entity) {
            flash(entity, middle, tick - at, seen);
        }
        if let (true, Some(cast)) = (actor.is_casting, self.casts.get(&entity)) {
            // The ball that will fly grows until it does.
            let done = progress(tick - cast.tick, cast.seconds);
            let position = middle + RIGHT * 0.75 + UP * 0.35;
            for (i, (color, size)) in (0..).zip(FIRE.into_iter().zip([1.0, 0.6])) {
                // The brighter one is nearer to the eye.
                let position = position + TO_EYE * (f32::from(i) * 0.4);
                let radius = (0.1 + 0.32 * done) * size;
                seen.push(ball(entity, part::ORB + i, position, radius, color));
            }
        }
    }

    /// Above the head, from the top: Health, Mana, and how much of the cooldown is over.
    fn bars(&self, actor: &Actor, middle: Vec3, tick: u64, seen: &mut Vec<Seen>) {
        let share = |now: Option<f64>, most: Option<f64>| {
            let (now, most) = (now?, most?);
            (most > 0.0).then(|| (now / most).clamp(0.0, 1.0) as f32)
        };
        let mut bars = vec![];
        if let Some(health) = share(actor.health, actor.max_health) {
            bars.push((health, HEALTH, 0.2));
        }
        if actor.is_player {
            if let Some(mana) = share(actor.mana, actor.max_mana) {
                bars.push((mana, MANA, 0.13));
            }
            if let Some(cast) = self
                .casts
                .get(&actor.entity)
                .filter(|_| actor.is_on_cooldown)
            {
                let over = cast.cooldown.map(|s| progress(tick - cast.tick, s));
                bars.push((over.unwrap_or_default(), NOT_READY, 0.13));
            } else {
                let color = if actor.can_pay { READY } else { NOT_READY };
                bars.push((1.0, color, 0.13));
            }
        }
        let half = if actor.is_player { 0.95 } else { 0.75 };
        const EDGE: f32 = 0.05;
        // The lowest one is just above the head, and the others above that.
        let mut place = middle + UP * 1.35;
        for (i, (share, color, height)) in (0..).zip(bars).collect::<Vec<_>>().into_iter().rev() {
            place += UP * (height * 0.5);
            let back = if share > 0.0 { DARK } else { EMPTY };
            let part = part::BARS + 2 * i;
            let size = [half + EDGE, height * 0.5 + EDGE];
            seen.push(plate(actor.entity, part, place, size, back));
            if share > 0.0 {
                let left = place - RIGHT * (half * (1.0 - share)) + TO_EYE * 0.05;
                let size = [half * share, height * 0.5];
                seen.push(plate(actor.entity, part + 1, left, size, color));
            }
            place += UP * (height * 0.5 + EDGE);
        }
    }

    fn trail(&self, entity: Entity, hit: &Hit, tick: u64, seen: &mut Vec<Seen>) {
        let age = (tick - hit.tick) as f32 / HIT as f32;
        if let Some(from) = hit.from {
            // The way of the ball. It fades from the caster to the target.
            const BALLS: u16 = 14;
            for i in 1..BALLS {
                let way = f32::from(i) / f32::from(BALLS);
                let radius = 0.26 * (0.4 + 0.6 * way) * (1.0 - age * (2.0 - way)).max(0.0);
                let position = from.lerp(hit.to, way);
                let color = FIRE[usize::from(i % 2)];
                seen.push(ball(entity, part::TRAIL + i, position, radius, color));
            }
        }
        const SPARKS: u16 = 10;
        for i in 0..SPARKS {
            let (up, across) = (TAU * f32::from(i) / f32::from(SPARKS)).sin_cos();
            let away = (RIGHT * across + UP * up) * (0.5 + 1.1 * age);
            let position = hit.to + away + TO_EYE * 0.5;
            let color = FIRE[usize::from(i % 2)];
            let radius = 0.2 * (1.0 - age);
            seen.push(ball(entity, part::BURST + i, position, radius, color));
        }
    }

    fn ground(&self, entity: Entity, tick: u64, seen: &mut Vec<Seen>) {
        let kepler_physics::Shape::Box { half } = GROUND else {
            unreachable!("the ground of arena is a box");
        };
        let floor = Thing {
            shape: Shape::Box { half },
            at: Transform {
                position: GROUND_POSITION,
                ..Transform::default()
            },
            color: FLOOR,
            squares: true,
            material: kepler_render::Material::PLAIN,
            glow: 0.0,
        };
        seen.push(Seen::thing(entity, part::GROUND, floor));
        // It glows brighter and darker, once in two seconds.
        let glow = 0.5 + 0.5 * (tick as f32 / 120.0 * TAU).sin();
        for (part, region) in (part::REGIONS..)
            .step_by(1000)
            .zip(&self.setup.scene().regions)
        {
            let Some(shape) = on_ground(region) else {
                continue;
            };
            let origin = region.origin.map(|x| x as f32);
            for (i, (color, size)) in (0..).zip(LAVA.into_iter().zip([1.0, 0.94, 0.6 + 0.1 * glow]))
            {
                let place = Vec3::new(origin[0], 0.02 * f32::from(i + 1), origin[2]);
                let part = part + 100 * i;
                match shape {
                    kepler_arena::RegionShape::Sphere { radius } => {
                        let radius = radius as f32 * size;
                        seen.extend(disc(entity, part, place, radius, 24, color));
                    }
                    kepler_arena::RegionShape::Box { half_extents } => {
                        let [x, _, z] = half_extents.map(|x| x as f32 * size);
                        let half = Vec3::new(x, 0.01, z);
                        seen.push(sign(entity, part, Shape::Box { half }, place, color));
                    }
                }
            }
        }
    }
}

impl Show for ArenaShow {
    type Game = Arena;

    fn start(&mut self) -> Arena {
        self.forget();
        Arena::new(&self.setup, SEED)
    }

    fn again(&self) -> Option<Input> {
        Some(Input::Restart)
    }

    fn is_again(&self, input: &Input) -> bool {
        *input == Input::Restart
    }

    fn forget(&mut self) {
        let states = std::mem::replace(&mut self.states, states());
        *self = Self::new(self.setup.clone())
            .with_states(states)
            .with_characters(self.characters.take());
    }

    fn is_new_round(&self, arena: &Arena) -> bool {
        // A restart keeps the tick and the entities, but a new round has no outcome yet.
        self.outcome.is_some() && arena.outcome().is_none()
    }

    fn record(&self) -> Option<(Arena, Header)> {
        Some((Arena::new(&self.setup, SEED), self.setup.header(SEED)))
    }

    fn see(&mut self, arena: &Arena) -> Vec<Seen> {
        self.see_shown(arena, &BTreeMap::new())
    }

    fn see_shown(&mut self, arena: &Arena, shown: &BTreeMap<Entity, Place>) -> Vec<Seen> {
        self.remember(arena, shown);
        let tick = arena.world().tick();
        let actors: Vec<_> = arena.actors().collect();
        let mut seen = vec![];
        let player = actors.iter().find(|a| a.is_player);
        for actor in &actors {
            self.actor(actor, player.and_then(|p| p.team), tick, &mut seen);
        }
        if let Some(player) = player {
            // Nothing else has an entity to belong to.
            self.ground(player.entity, tick, &mut seen);
            if let Some(hit) = &self.hit {
                self.trail(player.entity, hit, tick, &mut seen);
            }
        }
        seen
    }

    fn places(&self, arena: &Arena) -> BTreeMap<Entity, Vec3> {
        arena
            .actors()
            .filter_map(|actor| Some((actor.entity, actor.position?)))
            .collect()
    }

    fn heard(&mut self) -> Vec<Cue> {
        let mut heard = std::mem::take(&mut self.heard);
        for ((tag, effect), step) in std::mem::take(&mut self.loops) {
            let kind = if step > 0 { Kind::Add } else { Kind::Remove };
            for _ in 0..step.unsigned_abs() {
                heard.push(Cue::new(&tag, &effect, kind));
            }
        }
        heard
    }

    fn status(&self, arena: &Arena) -> String {
        let mut parts = vec!["Arena".to_owned()];
        let of = |now: Option<f64>, most: Option<f64>| {
            let most = most.map_or(String::new(), |most| format!(" of {most:.0}"));
            now.map(|now| format!("{now:.0}{most}"))
        };
        for actor in arena.actors() {
            let name = actor.name.unwrap_or(actor.controller);
            if let Some(health) = of(actor.health, actor.max_health) {
                parts.push(format!("{name}: Health {health}"));
            }
            if !actor.is_player {
                continue;
            }
            if let Some(mana) = of(actor.mana, actor.max_mana) {
                parts.push(format!("Mana {mana}"));
            }
            let cast = self.casts.get(&actor.entity);
            let left = cast.filter(|_| actor.is_on_cooldown).map(|cast| {
                let seconds = (arena.world().tick() - cast.tick) as f64 / 60.0;
                cast.cooldown.map(|all| (all - seconds).max(0.0))
            });
            parts.push(match left {
                _ if actor.is_casting => "Fire: casting".into(),
                Some(Some(left)) => format!("Fire: in {left:.1} s"),
                Some(None) => "Fire: not yet".into(),
                None if actor.can_pay => "Fire: ready".into(),
                None => "Fire: not enough Mana".into(),
            });
            if actor.is_burning {
                parts.push("burning".into());
            }
        }
        parts.join(" | ")
    }

    fn result(&self, arena: &Arena) -> Option<String> {
        arena.outcome().map(|outcome| {
            match outcome {
                Outcome::Won => "Victory",
                Outcome::Lost => "Defeat",
            }
            .to_owned()
        })
    }

    fn values(&self, arena: &Arena) -> Values {
        let mut values = Values::default();
        let actors: Vec<_> = arena.actors().collect();
        let is_down = |actor: &Actor| actor.health.is_some_and(|health| health <= 0.0);
        let Some(player) = actors.iter().find(|a| a.is_player) else {
            return values;
        };
        let numbers = [
            ("health", player.health),
            ("maxHealth", player.max_health),
            ("mana", player.mana),
            ("maxMana", player.max_mana),
        ];
        for (name, number) in numbers {
            if let Some(number) = number {
                values.set_number(name, number);
            }
        }
        let cast = self.casts.get(&player.entity);
        let cooling = player.is_on_cooldown && !player.is_casting;
        let (left, over) = match cast.filter(|_| cooling) {
            Some(cast) => {
                let seconds = (arena.world().tick() - cast.tick) as f64 / 60.0;
                let all = cast.cooldown.unwrap_or_default();
                let over = if all > 0.0 { seconds / all } else { 1.0 };
                ((all - seconds).max(0.0), over.clamp(0.0, 1.0))
            }
            None if cooling => (0.0, 0.0),
            None => (0.0, 1.0),
        };
        values.set_number("cooldown", left);
        values.set_number("cooldownOver", over);
        values.set_flag("casting", player.is_casting);
        values.set_flag("cooling", cooling);
        values.set_flag(
            "ready",
            !player.is_on_cooldown && !player.is_casting && player.can_pay,
        );
        values.set_flag(
            "noMana",
            !player.is_on_cooldown && !player.is_casting && !player.can_pay,
        );
        values.set_flag("burning", player.is_burning);
        let friends = player.team;
        let mut enemies = actors
            .iter()
            .filter(|a| !a.is_player && (a.team.is_none() || a.team != friends))
            .peekable();
        let lost = is_down(player);
        values.set_flag("lost", lost);
        values.set_flag(
            "won",
            !lost && enemies.peek().is_some() && enemies.all(is_down),
        );
        values
    }
}

/// How much of this many seconds is over: 0 to 1.
/// Above a character that stands, from the middle of its body: the name of a goblin, and above it
/// what the character says. The name goes off the frame with the goblin and fades behind things.
/// Words stay on the frame, so that they can be read, and they are text: markup shows as it is.
fn tags(actor: &Actor) -> Vec<Tag> {
    let at = UP * TAGS;
    let mut tags = vec![];
    let name = actor.name.filter(|_| !actor.is_player);
    if let Some(name) = name {
        let mut shown = Shown::text(name, 14.0, Color([255; 4]));
        shown.padding = 3.0;
        shown.background = Some(Color([24, 26, 34, 170]));
        tags.push(Tag {
            at,
            lift: 0.0,
            wrap: 200.0,
            shown,
            edges: Edges::Hide,
            occlusion: Occlusion::Fade(0.35),
        });
    }
    if let Some(words) = &actor.says {
        tags.push(bubble(
            at,
            words,
            if name.is_some() { ABOVE_NAME } else { 0.0 },
        ));
    }
    tags
}

/// What a character says, at `at`.
pub fn bubble(at: Vec3, words: &str, lift: f32) -> Tag {
    let mut shown = Shown::text(words, 16.0, Color([24, 26, 34, 255]));
    shown.padding = 6.0;
    shown.background = Some(Color([255; 4]));
    Tag {
        at,
        lift,
        wrap: 220.0,
        shown,
        edges: Edges::Clamp { margin: 12.0 },
        occlusion: Occlusion::Ignore,
    }
}

fn progress(ticks: u64, seconds: f64) -> f32 {
    if seconds <= 0.0 {
        return 1.0;
    }
    (ticks as f64 / 60.0 / seconds).clamp(0.0, 1.0) as f32
}

fn mix(a: [u8; 3], b: [u8; 3], part: f32) -> [u8; 3] {
    std::array::from_fn(|i| (f32::from(a[i]) * (1.0 - part) + f32::from(b[i]) * part) as u8)
}

fn flames(entity: Entity, feet: Vec3, tick: u64, seen: &mut Vec<Seen>) {
    const COUNT: u16 = 12;
    const RISE: u64 = 45;
    for i in 0..COUNT {
        let share = f32::from(i) / f32::from(COUNT);
        // Each one rises again and again. It's gone at the bottom and at the top.
        let way = ((tick + u64::from(i) * 11) % RISE) as f32 / RISE as f32;
        let (z, x) = (share * 2.0 * TAU).sin_cos();
        let position = feet + Vec3::new(x * 0.45, 0.1 + way * 2.0, z * 0.45);
        let radius = 0.22 * (way * PI).sin();
        let color = FLAMES[usize::from(i % 2)];
        seen.push(ball(entity, part::FLAMES + i, position, radius, color));
    }
}

/// Sparks that jump out of the lava around somebody in it, `age` ticks after they stepped in.
fn embers(entity: Entity, feet: Vec3, age: u64, seen: &mut Vec<Seen>) {
    const COUNT: u16 = 8;
    for i in 0..COUNT {
        // Each one starts at another time and flies another way, and then again.
        let life = (age + u64::from(i) * 7) % EMBER;
        let t = life as f32 / EMBER as f32;
        let angle = TAU * (f32::from(i) * 0.618 + (age / EMBER) as f32 * 0.37);
        let (z, x) = angle.sin_cos();
        let out = 0.5 + 0.9 * t;
        // Up, and down again a bit before it's gone.
        let up = 0.1 + 2.4 * t - 1.6 * t * t;
        let position = feet + Vec3::new(x * out, up, z * out);
        let radius = 0.07 * (1.0 - t);
        let color = LAVA[2 - usize::from(i % 2)];
        seen.push(ball(entity, part::EMBERS + i, position, radius, color));
    }
}

/// A bright ball that grows and goes, `age` ticks after a cue executed on somebody.
fn flash(entity: Entity, middle: Vec3, age: u64, seen: &mut Vec<Seen>) {
    let t = age as f32 / FLASH as f32;
    let radius = (0.4 + 1.1 * t) * (1.0 - t * t);
    let color = mix(WHITE, FIRE[1], t);
    let mut flash = ball(entity, part::FLASH, middle + TO_EYE * 0.6, radius, color);
    flash.thing.glow = GLOW;
    seen.push(flash);
}

/// How much fire and the bright parts of lava shine with post effects, so that bloom spreads them.
const GLOW: f32 = 0.4;

fn sign(entity: Entity, part: u16, shape: Shape, position: Vec3, color: [u8; 3]) -> Seen {
    let thing = Thing {
        shape,
        at: Transform {
            position,
            ..Transform::default()
        },
        color,
        squares: false,
        material: kepler_render::Material::PLAIN,
        glow: if FIRE.contains(&color) || LAVA[1..].contains(&color) {
            GLOW
        } else {
            0.0
        },
    };
    Seen::sign(entity, part, thing)
}

fn ball(entity: Entity, part: u16, position: Vec3, radius: f32, color: [u8; 3]) -> Seen {
    sign(entity, part, Shape::Sphere { radius }, position, color)
}

/// A flat sign that faces the camera. `size` is half its width and half its height.
fn plate(entity: Entity, part: u16, position: Vec3, [x, y]: [f32; 2], color: [u8; 3]) -> Seen {
    let half = Vec3::new(x, y, 0.01);
    let mut plate = sign(entity, part, Shape::Box { half }, position, color);
    plate.thing.at.rotation = crate::follow::facing();
    plate
}

/// A flat circle on the floor, with `boxes` times two corners. The renderer has no such shape, but
/// boxes through the middle whose short sides are the edges of the circle cover the same.
fn disc(
    entity: Entity,
    part: u16,
    middle: Vec3,
    radius: f32,
    boxes: u16,
    color: [u8; 3],
) -> impl Iterator<Item = Seen> {
    let step = PI / f32::from(boxes);
    let (short, long) = (step * 0.5).sin_cos();
    let half = Vec3::new(radius * long, 0.01, radius * short);
    (0..boxes).map(move |i| {
        let mut side = sign(entity, part + i, Shape::Box { half }, middle, color);
        side.thing.at.rotation = Quat::from_axis_angle(Vec3::Y, step * f32::from(i));
        side
    })
}

/// Whether it has no Health left.
/// Where the feet of a character stand.
fn floor_top() -> f32 {
    let kepler_physics::Shape::Box { half } = GROUND else {
        unreachable!("the ground of arena is a box");
    };
    GROUND_POSITION.y + half.y
}

/// Where the origin of the model of `actor` is, with its middle at `middle` and `scale` metres for
/// each unit of the model: its lowest point on the floor. Down, the middle is the pelvis of the
/// ragdoll, and the clip lays the model down.
fn model_at(actor: &Actor, middle: Vec3, character: &Character, scale: f32) -> Vec3 {
    let kepler_physics::Shape::Capsule { half, radius } = actor.shape else {
        unreachable!("everybody in arena is a capsule");
    };
    let stands = if is_down(actor) {
        Vec3::new(middle.x, floor_top(), middle.z)
    } else {
        middle - Vec3::Y * (half + radius)
    };
    stands - Vec3::Y * (character.feet * scale)
}

fn is_down(actor: &Actor) -> bool {
    actor.is_down || actor.health.is_some_and(|health| health <= 0.0)
}

/// Keys of this sample, with the tick that each goes down or up before: a cast, another too early, a
/// walk into harm and out to the side, and a cast again.
pub const KEYS: [(u64, &str, bool); 12] = [
    (10, "Mouse.LeftButton", true),
    (14, "Mouse.LeftButton", false),
    (50, "Key.S", true),
    (90, "Mouse.LeftButton", true),
    (95, "Mouse.LeftButton", false),
    (150, "Key.S", false),
    (280, "Key.S", true),
    (290, "Key.D", true),
    (330, "Mouse.LeftButton", true),
    (370, "Key.S", false),
    (420, "Mouse.LeftButton", false),
    (430, "Key.D", false),
];

/// The state hash of each tick of this sample with [`KEYS`].
pub fn hashes(ticks: u64) -> crate::Result<Vec<u64>> {
    Ok(played(ticks)?.0)
}

/// The replay of the same run, to check that one build can play what another recorded.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn replay(ticks: u64) -> crate::Result<Vec<u8>> {
    played(ticks)?.1.replay()
}

/// Plays a replay of this sample again, such as one that the native player wrote. Says what
/// `kepler replay check` says, with the same state hash at the end.
///
/// # Errors
/// If it is another run, or of other documents than those of this build.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn check(bytes: &[u8]) -> crate::Result<String> {
    use kepler_replay::Replay;
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS)?);
    let replay = Replay::<Input>::from_bytes(bytes)?;
    let seed = replay.header.seed;
    replay.fits(&setup.header(seed))?;
    let fresh = || Arena::new(&setup, seed);
    kepler_replay::play(&replay, fresh(), fresh)?;
    // A replay that reads has at least one.
    let hash = replay.hashes.last().copied().unwrap_or_default();
    let (ticks, snapshots) = (replay.ticks(), replay.snapshots.len());
    Ok(format!(
        "the run is the same: {ticks} ticks, {snapshots} snapshots, state hash {hash:016x} at the end"
    ))
}

fn played(ticks: u64) -> crate::Result<(Vec<u64>, crate::player::Player<impl Show>)> {
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS)?);
    let follow = crate::follow::Follow::new(&setup);
    crate::hashes::run(ArenaShow::new(setup), follow, ticks, |tick| {
        let now = KEYS.iter().filter(|(at, ..)| *at == tick);
        Some(now.map(|(_, key, down)| (*key, *down)).collect())
    })
}

/// This sample with its characters, and the camera that follows, as the web page measures it.
#[cfg(target_arch = "wasm32")]
pub fn benched() -> crate::Result<(ArenaShow, crate::follow::Follow)> {
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS)?);
    let follow = crate::follow::Follow::new(&setup);
    let show = ArenaShow::new(setup).with_characters(Some(Characters::arena()));
    Ok((show, follow))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        follow::Follow,
        live::{Heard, Link},
        player::Player,
        show::Controls,
    };
    use kepler_replay::live::{Start, Step};
    use std::{cell::RefCell, collections::BTreeSet, rc::Rc, time::Duration};

    fn setup() -> Arc<Setup> {
        Arc::new(Setup::from_texts(&DOCUMENTS).unwrap())
    }

    /// A hero with 5 Health, which goes down at once in the lava.
    fn weak() -> Arc<Setup> {
        let scene = DOCUMENTS
            .iter()
            .find(|(name, _)| *name == "arena_scene.yaml");
        let weak = scene.unwrap().1.replacen(
            "    team: Player\n",
            "    team: Player\n    attributeOverrides:\n      Health: 5\n",
            1,
        );
        let texts = DOCUMENTS.map(|(name, text)| match name {
            "arena_scene.yaml" => (name, &weak[..]),
            _ => (name, text),
        });
        Arc::new(Setup::from_texts(&texts).unwrap())
    }

    /// Plays with keys, each with its tick, and gives what there is to see at the end.
    fn play(keys: &[(u64, &str, bool)], ticks: u64) -> (Vec<Seen>, Arena, String) {
        let setup = setup();
        let mut show = ArenaShow::new(setup.clone());
        let mut follow = Follow::new(&setup);
        let mut arena = show.start();
        let mut seen = show.see(&arena);
        for tick in 0..ticks {
            for (_, key, down) in keys.iter().filter(|(at, ..)| *at == tick) {
                for input in follow.key(key, *down) {
                    arena.input(&input).unwrap();
                }
            }
            arena.tick().unwrap();
            seen = show.see(&arena);
        }
        let status = show.status(&arena);
        (seen, arena, status)
    }

    /// What the hero does at each tick, by the clip of its model, with the keys of
    /// [`KEYS`]. Also the state hash at the end.
    fn clips(
        characters: Option<Characters>,
        states: &States,
        ticks: u64,
    ) -> (Vec<Option<Doing>>, u64) {
        let setup = setup();
        let mut show = ArenaShow::new(setup.clone())
            .with_states(states.clone())
            .with_characters(characters);
        let mut follow = Follow::new(&setup);
        let mut arena = show.start();
        let mut doing = vec![];
        for tick in 0..ticks {
            for (_, key, down) in KEYS.iter().filter(|(at, ..)| *at == tick) {
                for input in follow.key(key, *down) {
                    arena.input(&input).unwrap();
                }
            }
            arena.tick().unwrap();
            let seen = show.see(&arena);
            let hero = seen.iter().find(|s| s.is_focus).unwrap();
            doing.push(hero.figure.as_ref().map(|f| f.animator.doing()));
        }
        (doing, arena.world().hash().unwrap())
    }

    #[test]
    fn the_heros_clip_follows_what_it_does_and_no_model_changes_the_state() {
        let (doing, hash) = clips(Some(Characters::test()), &states(), 200);
        let at = |tick: usize| doing[tick - 1].unwrap();
        // Keys from `KEYS`: a cast from tick 10, and S from tick 50 into the lava, which
        // burns.
        let want = [
            (5, named().idle),
            (12, named().cast),
            (45, named().idle),
            (80, named().walk),
            (130, named().hit),
            (160, named().idle),
        ];
        for (tick, want) in want {
            assert_eq!(at(tick), want, "tick {tick}");
        }
        let (without, same) = clips(None, &states(), 200);
        assert!(without.iter().all(Option::is_none));
        assert_eq!(hash, same);
    }

    /// The show goes by the signs, roles and rest of the table, and not by the names above: a
    /// project that names and orders its states otherwise plays the same. Before, the show looked
    /// up the names above when it started, and a renamed table panicked.
    #[test]
    fn a_table_with_other_names_and_order_plays_the_same() {
        let renamed = States::new(
            r#"
            rest = "stand"
            [[state]]
            name = "stand"
            clips = ["idle"]
            loops = true
            [[state]]
            name = "get-up"
            clips = ["rise", "stand-up", "get-up"]
            after = "fallen"
            [[state]]
            name = "dash"
            clips = ["run"]
            loops = true
            otherwise = "stroll"
            role = "run"
            [[state]]
            name = "fallen"
            when = "down"
            clips = ["death", "die", "down"]
            role = "on-origin"
            [[state]]
            name = "flinch"
            when = "hit"
            clips = ["hit", "hurt"]
            [[state]]
            name = "spell"
            when = "casting"
            clips = ["cast", "attack", "claw"]
            [[state]]
            name = "stroll"
            when = "moving"
            clips = ["walk", "run"]
            loops = true
            role = "walk"
            "#,
        )
        .unwrap();
        let as_before = |name: &str| match name {
            "stand" => "idle",
            "get-up" => "rise",
            "dash" => "run",
            "fallen" => "down",
            "flinch" => "hit",
            "spell" => "cast",
            "stroll" => "walk",
            other => panic!("no state {other}"),
        };
        let names = |states: &States| {
            let model = Character::new(kepler_anim::TEST_FIGURE, None, states).unwrap();
            let (doing, _) = clips(Some(Characters::all(model)), states, 200);
            let name = |doing: Option<Doing>| states.name(doing.unwrap()).to_owned();
            doing.into_iter().map(name).collect::<Vec<_>>()
        };
        let want = names(&states());
        let got: Vec<_> = (names(&renamed).iter()).map(|n| as_before(n)).collect();
        assert_eq!(got, want);
        for name in ["idle", "cast", "walk", "hit"] {
            assert!(want.iter().any(|n| n == name), "{name}");
        }
    }

    /// With a life left, the hero gets up at the spawn point. A model with a clip for rising plays
    /// it once, then stands. The jump to the spawn point isn't a step.
    #[test]
    fn the_hero_rises_after_going_down_with_a_life_left() {
        let figure = kepler_anim::TEST_FIGURE;
        let mut character = Character::new(figure, None, &states()).unwrap();
        let cast = character.model.clip("cast").unwrap();
        character.model.clips[cast].name = "rise".into();
        character.clips = kepler_anim::Clips::fit(&mut character.model, &states());
        let mut show = ArenaShow::new(weak()).with_characters(Some(Characters::all(character)));
        let mut arena = show.start();
        let mut doing: Vec<Doing> = vec![];
        // Into the lava until it goes down.
        for at in 0..2000 {
            if at % 60 == 0 && !doing.contains(&named().down) {
                arena.input(&Input::Move([0.0, -1.0])).unwrap();
            }
            arena.tick().unwrap();
            let seen = show.see(&arena);
            let hero = seen.iter().find(|s| s.is_focus).unwrap();
            doing.push(hero.figure.as_ref().unwrap().animator.doing());
        }
        let down = doing
            .iter()
            .position(|d| *d == named().down)
            .expect("it goes down");
        let up = down
            + doing[down..]
                .iter()
                .position(|d| *d != named().down)
                .expect("it gets up");
        let rising = doing[up..]
            .iter()
            .take_while(|d| **d == named().rise)
            .count();
        // The clip is a second long.
        assert!(
            (59..=61).contains(&rising),
            "{rising}: {:?}",
            &doing[up..up + 70]
        );
        assert_eq!(doing[up + rising], named().idle);
    }

    /// At arena's speed the hero runs, and the run plays as fast as the hero goes, so that its
    /// planted feet stay put. In demo 2 the walk played at rate 1, and the feet slid.
    #[test]
    fn the_hero_runs_as_fast_as_it_goes() {
        let setup = setup();
        let characters = Characters::arena();
        let hero = characters.hero.clone();
        let mut show = ArenaShow::new(setup.clone()).with_characters(Some(characters));
        let mut follow = Follow::new(&setup);
        let mut arena = show.start();
        let mut posed = None;
        // Keys from `KEYS`: S from tick 50.
        for tick in 0..80 {
            for (_, key, down) in KEYS.iter().filter(|(at, ..)| *at == tick) {
                for input in follow.key(key, *down) {
                    arena.input(&input).unwrap();
                }
            }
            arena.tick().unwrap();
            let seen = show.see(&arena);
            let focus = seen.into_iter().find(|s| s.is_focus).unwrap();
            posed = focus.figure;
        }
        let posed = posed.unwrap();
        assert_eq!(posed.animator.doing(), named().run);
        let at = |part| {
            let (_, seconds) = posed
                .animator
                .time(&hero.model, &hero.clips, posed.tick, part);
            seconds
        };
        let rate = (at(0.5) - at(0.0)) / 0.5 * TICKS_PER_SECOND;
        let want = hero.rate(named().run, kepler_arena::WALK_SPEED, posed.scale);
        // The run is made for about this speed, so its rate is near 1, and not the walk's.
        assert!((0.7..1.5).contains(&want), "{want}");
        let walk = hero.rate(named().walk, kepler_arena::WALK_SPEED, posed.scale);
        assert!(walk > 2.0, "{walk}");
        assert!((rate - want).abs() < 0.01 * want, "{rate} {want}");
    }

    /// Another one, shown on the way between two snapshots of the server, walks as fast as that way
    /// goes, at any frame rate. Before, its speed came from the step between two frames, as if each
    /// were a tick: at 30 frames a second it went twice as fast (#861).
    #[test]
    fn an_other_one_shown_elsewhere_walks_alike_at_any_frame_rate() {
        let setup = setup();
        let walk = |frames_a_second: f32| {
            let mut show = ArenaShow::new(setup.clone()).with_characters(Some(Characters::arena()));
            let arena = show.start();
            let other = arena.actors().find(|a| !a.is_player).unwrap();
            let start = other.position.unwrap();
            let per_tick = Vec3::X * (kepler_arena::WALK_SPEED / TICKS_PER_SECOND);
            let ticks_a_frame = TICKS_PER_SECOND / frames_a_second;
            for frame in 0..20_u8 {
                let at = start + per_tick * (f32::from(frame) * ticks_a_frame);
                let shown = BTreeMap::from([(other.entity, Place { at, per_tick })]);
                show.see_shown(&arena, &shown);
            }
            let body = &show.bodies[&other.entity];
            (body.animator, body.facing)
        };
        let at_60 = walk(60.0);
        assert!([named().walk, named().run].contains(&at_60.0.doing()));
        for frames_a_second in [30.0, 144.0] {
            assert_eq!(
                walk(frames_a_second),
                at_60,
                "at {frames_a_second} frames a second"
            );
        }
    }

    /// While the hero runs, the picture holds each planted foot where it touched the floor. The
    /// run plays at the hero's speed, but alone its feet still slide 4 cm.
    #[test]
    fn the_picture_holds_the_planted_feet_of_the_run() {
        let setup = setup();
        let characters = Characters::arena();
        let hero = characters.hero.clone();
        let mut show = ArenaShow::new(setup.clone()).with_characters(Some(characters));
        let mut follow = Follow::new(&setup);
        let mut arena = show.start();
        // For each planted marker, where it was at the start of its window, with the IK and
        // without, and the most it went from there.
        let mut start: BTreeMap<String, (Vec3, Vec3)> = BTreeMap::new();
        let (mut held, mut raw) = (0.0_f32, 0.0_f32);
        let mut windows = 0;
        // Keys from `KEYS`: S from tick 50, and a hit from the lava at about 130.
        for tick in 0..125 {
            for (_, key, down) in KEYS.iter().filter(|(at, ..)| *at == tick) {
                for input in follow.key(key, *down) {
                    arena.input(&input).unwrap();
                }
            }
            arena.tick().unwrap();
            let seen = show.see(&arena);
            let focus = seen.into_iter().find(|s| s.is_focus).unwrap();
            let posed = focus.figure.unwrap();
            if tick < 60 || posed.animator.doing() != named().run {
                start.clear();
                continue;
            }
            let at = Transform {
                position: focus.thing.at.position + posed.offset,
                rotation: focus.thing.at.rotation,
            };
            let place = figure::place(at, posed.scale);
            let model = &hero.model;
            let (clip, seconds) = posed.animator.time(model, &hero.clips, tick, 0.0);
            let with = model.globals(&posed.pose(at, 1.0));
            let without = model.globals(&model.pose(clip, seconds));
            for marker in &model.clips[clip.unwrap()].markers {
                if !marker.inside(seconds) {
                    start.remove(&marker.name);
                    continue;
                }
                let world =
                    |g: &[kepler_anim::Matrix]| place.point(g[marker.bone].point(marker.offset));
                let now = (world(&with), world(&without));
                let (a, b) = *start.entry(marker.name.clone()).or_insert_with(|| {
                    windows += 1;
                    now
                });
                held = held.max((now.0 - a).length());
                raw = raw.max((now.1 - b).length());
            }
        }
        assert!(windows >= 4, "{windows}");
        assert!(raw > 0.04, "{raw}");
        // The toes miss by a few millimetres as they push off: there the leg is straight and
        // can't reach further.
        assert!(held < 0.012, "{held} {raw}");
    }

    /// A model takes the place of the body and the horns, standing on the floor and as tall.
    #[test]
    fn a_model_stands_where_the_body_is() {
        let setup = setup();
        let mut show = ArenaShow::new(setup.clone()).with_characters(Some(Characters::test()));
        let arena = show.start();
        let seen = show.see(&arena);
        let goblin = arena.entity("goblin-1").unwrap();
        let mine: Vec<_> = seen.iter().filter(|s| s.key.0 == goblin).collect();
        assert!(mine.iter().all(|s| s.key.1 != part::HORNS));
        let body = mine.iter().find(|s| s.key.1 == part::BODY).unwrap();
        let posed = body.figure.as_ref().unwrap();
        let Shape::Capsule { half, radius } = body.thing.shape else {
            panic!("a capsule");
        };
        // The test model is two metres tall and stands on its origin.
        assert!((posed.scale * 2.0 - 2.0 * (half + radius)).abs() < 1e-6);
        let feet = body.thing.at.position + posed.offset;
        assert!((body.thing.at.position.y - feet.y - (half + radius)).abs() < 1e-5);
        let figures = posed.figures(body.thing.at, 1.0);
        assert_eq!(figures.len(), 1);
        assert_eq!(figures[0].at.position, feet);
    }

    /// The parts of somebody from `first` on, that aren't too small to be seen.
    fn parts(seen: &[Seen], arena: &Arena, name: &str, first: u16, count: u16) -> Vec<Thing> {
        let entity = arena.entity(name).unwrap();
        let is_visible = |thing: &Thing| match thing.shape {
            Shape::Sphere { radius } => radius > 0.01,
            _ => true,
        };
        seen.iter()
            .filter(|s| s.key.0 == entity && (first..first + count).contains(&s.key.1))
            .map(|s| s.thing)
            .filter(is_visible)
            .collect()
    }

    /// The share of a bar that is full, from the top.
    fn bars(seen: &[Seen], arena: &Arena, name: &str) -> Vec<(f32, [u8; 3])> {
        let plates = parts(seen, arena, name, part::BARS, 10);
        let width = |t: &Thing| match t.shape {
            Shape::Box { half } => half.x,
            _ => panic!("a bar is a box"),
        };
        let mut backs: Vec<_> = plates
            .iter()
            .filter(|t| [DARK, EMPTY].contains(&t.color))
            .collect();
        backs.sort_by(|a, b| b.at.position.y.total_cmp(&a.at.position.y));
        backs
            .iter()
            .map(|back| {
                let is_on_it = |t: &&Thing| {
                    let above = (t.at.position - back.at.position).dot(UP).abs();
                    t.color != back.color && above < 0.04
                };
                let full = plates.iter().find(is_on_it);
                full.map_or((0.0, back.color), |full| {
                    // It starts at the left end, and not in the middle.
                    let left = |t: &Thing| t.at.position.x - width(t);
                    assert!((left(full) - left(back) - 0.05).abs() < 1e-3);
                    (width(full) / (width(back) - 0.05), full.color)
                })
            })
            .collect()
    }

    fn is_bars(bars: &[(f32, [u8; 3])], want: &[(f32, [u8; 3])]) -> bool {
        bars.len() == want.len()
            && bars
                .iter()
                .zip(want)
                .all(|(a, b)| (a.0 - b.0).abs() < 1e-3 && a.1 == b.1)
    }

    const FIRE_DOWN: (u64, &str, bool) = (0, "Mouse.LeftButton", true);

    /// What the screens show after these keys and ticks.
    fn values(keys: &[(u64, &str, bool)], ticks: u64) -> Values {
        let setup = setup();
        let mut show = ArenaShow::new(setup.clone());
        let mut follow = Follow::new(&setup);
        let mut arena = show.start();
        show.see(&arena);
        for tick in 0..ticks {
            for (_, key, down) in keys.iter().filter(|(at, ..)| *at == tick) {
                for input in follow.key(key, *down) {
                    arena.input(&input).unwrap();
                }
            }
            arena.tick().unwrap();
            show.see(&arena);
        }
        show.values(&arena)
    }

    fn flags(values: &Values) -> Vec<&'static str> {
        let flags = NAMES.flags.iter();
        flags.copied().filter(|flag| values.flag(flag)).collect()
    }

    #[test]
    fn the_screens_get_the_values_of_the_hero() {
        let start = values(&[], 0);
        let number = |values: &Values, name| values.number(name).unwrap();
        for (name, want) in [("health", 100.0), ("maxHealth", 100.0), ("mana", 100.0)] {
            assert_eq!(number(&start, name), want, "{name}");
        }
        assert_eq!(number(&start, "cooldownOver"), 1.0);
        assert_eq!(flags(&start), ["ready"]);

        assert_eq!(flags(&values(&[FIRE_DOWN], 10)), ["casting"]);
        let after = values(&[FIRE_DOWN], 31 + 150);
        assert_eq!(number(&after, "mana"), 75.0);
        assert!((number(&after, "cooldown") - 2.0).abs() < 0.02);
        assert!((number(&after, "cooldownOver") - 0.6).abs() < 0.01);
        assert_eq!(flags(&after), ["cooling"]);

        let keys: Vec<_> = (0..4)
            .flat_map(|i| {
                [
                    (i * 310, "Mouse.LeftButton", true),
                    (i * 310 + 5, "Mouse.LeftButton", false),
                ]
            })
            .collect();
        // One goblin is down, the other isn't: nobody won yet.
        assert_eq!(flags(&values(&keys, 1300)), ["noMana"]);
        assert_eq!(
            flags(&values(&[(0, "Key.S", true)], 100)),
            ["ready", "burning"]
        );
    }

    #[test]
    fn the_start_shows_who_is_who() {
        let (seen, arena, status) = play(&[], 0);
        let body = |name| parts(&seen, &arena, name, part::BODY, 1)[0].color;
        assert_eq!(
            ["player-1", "goblin-1", "goblin-2"].map(body),
            [FRIEND, ENEMY, ENEMY]
        );
        let horns = |name| parts(&seen, &arena, name, part::HORNS, 2).len();
        assert_eq!(["player-1", "goblin-1"].map(horns), [0, 2]);
        let hero = bars(&seen, &arena, "player-1");
        let full = [(1.0, HEALTH), (1.0, MANA), (1.0, READY)];
        assert!(is_bars(&hero, &full), "{hero:?}");
        let goblin = bars(&seen, &arena, "goblin-1");
        assert!(is_bars(&goblin, &[(0.6, HEALTH)]), "{goblin:?}");
        assert_eq!(
            status,
            "Arena | player-1: Health 100 of 100 | Mana 100 of 100 | Fire: ready | \
             goblin-1: Health 60 of 100 | goblin-2: Health 100 of 100"
        );
    }

    #[test]
    fn a_cast_grows_and_then_hits() {
        let orb = |ticks| {
            let (seen, arena, status) = play(&[FIRE_DOWN], ticks);
            assert!(status.contains("Fire: casting"), "{status}");
            assert!(parts(&seen, &arena, "player-1", part::BURST, 10).is_empty());
            match parts(&seen, &arena, "player-1", part::ORB, 1)[0].shape {
                Shape::Sphere { radius } => radius,
                _ => panic!("a ball"),
            }
        };
        // It takes half a second, which is 30 ticks.
        assert!(orb(1) < 0.15 && orb(1) < orb(15) && orb(15) < orb(29));

        // The hit is at the start of tick 31.
        let (seen, arena, status) = play(&[FIRE_DOWN], 31);
        assert!(
            status.contains("Mana 75 of 100 | Fire: in 4.5 s"),
            "{status}"
        );
        assert!(parts(&seen, &arena, "player-1", part::ORB, 2).is_empty());
        assert_eq!(
            parts(&seen, &arena, "goblin-1", part::BODY, 1)[0].color,
            WHITE
        );
        assert_eq!(
            parts(&seen, &arena, "goblin-2", part::BODY, 1)[0].color,
            ENEMY
        );
        let goblin = bars(&seen, &arena, "goblin-1");
        assert!(is_bars(&goblin, &[(0.35, HEALTH)]), "{goblin:?}");
        // The trail goes from the hero to the goblin.
        let trail = parts(&seen, &arena, "player-1", part::TRAIL, 20);
        let place = |name| parts(&seen, &arena, name, part::BODY, 1)[0].at.position;
        let (first, last) = (trail[0], trail[trail.len() - 1]);
        assert!((first.at.position - place("player-1")).length() < 1.0);
        assert!((last.at.position - place("goblin-1")).length() < 1.0);
        assert_eq!(parts(&seen, &arena, "player-1", part::BURST, 10).len(), 10);

        let (seen, arena, _) = play(&[FIRE_DOWN], 31 + HIT);
        assert!(parts(&seen, &arena, "player-1", part::TRAIL, 40).is_empty());
        assert_eq!(
            parts(&seen, &arena, "goblin-1", part::BODY, 1)[0].color,
            ENEMY
        );
    }

    #[test]
    fn the_cooldown_fills_its_bar() {
        for (ticks, want) in [
            (150, (0.5, NOT_READY)),
            (299, (299.0 / 300.0, NOT_READY)),
            (301, (1.0, READY)),
        ] {
            let (seen, arena, _) = play(&[FIRE_DOWN], ticks);
            let hero = bars(&seen, &arena, "player-1");
            assert!(is_bars(&hero[2..], &[want]), "{ticks}: {hero:?}");
        }
    }

    #[test]
    fn without_mana_nothing_looks_ready() {
        let keys: Vec<_> = (0..4)
            .flat_map(|i| {
                let tick = i * 310;
                let key = "Mouse.LeftButton";
                [(tick, key, true), (tick + 5, key, false)]
            })
            .collect();
        let (seen, arena, status) = play(&keys, 1300);
        assert!(
            status.contains("Mana 0 of 100 | Fire: not enough Mana"),
            "{status}"
        );
        let hero = bars(&seen, &arena, "player-1");
        let want = [(1.0, HEALTH), (0.0, EMPTY), (1.0, NOT_READY)];
        assert!(is_bars(&hero, &want), "{hero:?}");
        // Three hits were enough for the goblin with 60 Health.
        let goblin = bars(&seen, &arena, "goblin-1");
        assert!(is_bars(&goblin, &[(0.0, EMPTY)]), "{goblin:?}");
        let body = parts(&seen, &arena, "goblin-1", part::BODY, 1)[0];
        assert_eq!(body.color, DOWN);
        assert!(body.at.rotation.rotate(Vec3::Y).y.abs() < 1e-3, "it lies");
        assert!(body.at.position.y < 0.4, "on the floor");
    }

    #[test]
    fn who_is_in_the_lava_burns() {
        let (seen, arena, status) = play(&[(0, "Key.S", true), (90, "Key.S", false)], 100);
        assert!(
            status.contains("Health 95 of 100") && status.contains("| burning"),
            "{status}"
        );
        assert!(parts(&seen, &arena, "player-1", part::FLAMES, 12).len() > 6);
        assert!(parts(&seen, &arena, "goblin-1", part::FLAMES, 12).is_empty());
    }

    #[test]
    fn lava_in_the_air_is_not_on_the_floor() {
        let lava = |height: i32| {
            let texts = DOCUMENTS.map(|(name, text)| {
                let was = "shape: Sphere\n    origin: [0, 0, 10]\n    radius: 4\n";
                let cube = format!(
                    "shape: Box\n    origin: [0, {height}, 10]\n    halfExtents: [2, 1, 2]\n"
                );
                (name, text.replace(was, &cube))
            });
            let texts: Vec<_> = texts
                .iter()
                .map(|(name, text)| (*name, &text[..]))
                .collect();
            let mut show = ArenaShow::new(Arc::new(Setup::from_texts(&texts).unwrap()));
            let arena = show.start();
            let seen = show.see(&arena);
            parts(&seen, &arena, "player-1", part::REGIONS, 1000).len()
        };
        // One box for each of the three colors.
        assert_eq!([0, 5, -5].map(lava), [3, 0, 0]);
    }

    #[test]
    fn the_lava_ends_where_it_stops_burning() {
        let (seen, arena, _) = play(&[], 0);
        let edge = parts(&seen, &arena, "player-1", part::REGIONS, 100);
        assert_eq!(edge[0].at.position.z, 10.0);
        let corner = |thing: &Thing| match thing.shape {
            Shape::Box { half } => Vec3::new(half.x, 0.0, half.z).length(),
            _ => panic!("a box"),
        };
        assert!(edge.iter().all(|thing| (corner(thing) - 4.0).abs() < 1e-3));
        // Together they go all the way around.
        for i in 0..360_u16 {
            let (z, x) = f32::from(i).to_radians().sin_cos();
            let is_inside = |share: f32| {
                edge.iter().any(|thing| {
                    let p = Vec3::new(x, 0.0, z) * (4.0 * share);
                    let p = thing.at.rotation.conjugate().rotate(p);
                    let Shape::Box { half } = thing.shape else {
                        return false;
                    };
                    p.x.abs() <= half.x && p.z.abs() <= half.z
                })
            };
            assert!(is_inside(0.997) && !is_inside(1.001), "{i}");
        }
    }

    /// Two things with one key would swap places between two ticks.
    #[test]
    fn everything_has_its_own_key_at_any_time() {
        let setup = setup();
        let mut show = ArenaShow::new(setup.clone());
        let mut follow = Follow::new(&setup);
        let mut arena = show.start();
        let (mut hits, mut burns) = (0, 0);
        for tick in 0..600 {
            for (_, key, down) in KEYS.iter().filter(|(at, ..)| *at == tick) {
                for input in follow.key(key, *down) {
                    arena.input(&input).unwrap();
                }
            }
            arena.tick().unwrap();
            let seen = show.see(&arena);
            let keys: BTreeSet<_> = seen.iter().map(|s| s.key).collect();
            assert_eq!(keys.len(), seen.len(), "tick {tick}");
            assert_eq!(seen.iter().filter(|s| s.is_focus).count(), 1);
            let happened = arena.happened();
            hits += happened
                .iter()
                .filter(|h| matches!(h, Happened::Hit { .. }))
                .count();
            burns += usize::from(arena.actors().next().unwrap().is_burning);
        }
        // So these keys also compare something worth it in `--hashes`.
        assert_eq!(hits, 2);
        assert!((60..500).contains(&burns), "{burns}");
        assert!(!arena.actors().next().unwrap().is_burning);
    }

    /// Arena's `sounds.toml` gives each cue the sound that the engine's table gave it before it
    /// became the project's.
    #[test]
    fn arena_sounds_as_it_did_before_its_table_was_its_own() {
        use kepler_audio::Placeholder::{Drone, Knock, Noise};
        let damage = "GameplayCue.Character.Damage";
        let picks = [
            (
                damage,
                "SimpleDamageEffect",
                "fireball-impact.wav",
                Noise,
                false,
                1.05,
            ),
            (
                damage,
                "GoblinClawEffect",
                "goblin-claw.wav",
                Knock,
                false,
                0.68,
            ),
            (LAVA_CUE, LAVA_EFFECT, "lava-loop.wav", Drone, true, 2.8),
            (LAVA_CUE, "", "lava-loop.wav", Drone, true, 2.8),
            (CAST_CUE, "", "fireball-cast.wav", Noise, false, 0.72),
            (WON_CUE, "", "round-won.wav", Knock, false, 1.26),
            (LOST_CUE, "", "round-lost.wav", Knock, false, 0.95),
        ];
        let sounds = sounds();
        for (tag, effect, file, placeholder, looping, volume) in picks {
            let sound = sounds.get(tag, effect).unwrap();
            assert_eq!(
                (
                    sound.file.as_str(),
                    sound.placeholder,
                    sound.looping,
                    sound.volume
                ),
                (file, placeholder, looping, volume),
                "{tag} {effect}"
            );
        }
        assert_eq!(sounds.len(), 6);
        assert_eq!(sounds.get("GameplayCue.Nothing", ""), None);
    }

    /// The fixed keys of `--hashes` cast two fireballs and walk through the lava.
    #[test]
    fn fireball_and_lava_are_heard_and_seen() {
        use kepler_audio::{Action, Voices};
        let setup = setup();
        let mut show = ArenaShow::new(setup.clone());
        let mut follow = Follow::new(&setup);
        let mut arena = show.start();
        let (mut voices, mut actions) = (Voices::new(sounds()), vec![]);
        let (mut flashes, mut embers) = (0, 0);
        for tick in 0..600 {
            for (_, key, down) in KEYS.iter().filter(|(at, ..)| *at == tick) {
                for input in follow.key(key, *down) {
                    arena.input(&input).unwrap();
                }
            }
            arena.tick().unwrap();
            let seen = show.see(&arena);
            let heard = show.heard();
            actions.extend(heard.iter().filter_map(|cue| voices.cue(cue)));
            let goblin = parts(&seen, &arena, "goblin-1", part::FLASH, 1);
            flashes += goblin.len();
            embers += parts(&seen, &arena, "player-1", part::EMBERS, 8).len();
        }
        let sounds = sounds();
        let sound = |tag, effect| sounds.get(tag, effect).unwrap().clone();
        let fireball = sound("GameplayCue.Character.Damage", "SimpleDamageEffect");
        let lava = sound(LAVA_CUE, LAVA_EFFECT);
        assert_eq!(fireball.file, "fireball-impact.wav");
        assert_eq!(lava.file, "lava-loop.wav");
        let want = [
            Action::Play(fireball.clone()),
            Action::Start(lava.clone()),
            Action::Stop(lava.clone()),
        ];
        for action in want {
            assert!(actions.contains(&action), "{action:?} in {actions:?}");
        }
        let plays = actions
            .iter()
            .filter(|a| **a == Action::Play(fireball.clone()));
        assert_eq!(plays.count(), 2);
        let cast = sound(CAST_CUE, "");
        assert_eq!(cast.file, "fireball-cast.wav");
        let casts = actions.iter().filter(|a| **a == Action::Play(cast.clone()));
        assert_eq!(casts.count(), 2, "the hero casts twice");
        let starts = actions
            .iter()
            .filter(|a| **a == Action::Start(lava.clone()));
        assert_eq!(starts.count(), 1);
        // Each flash lasts a few ticks.
        assert!((10..=2 * FLASH as usize).contains(&flashes), "{flashes}");
        assert!(embers > 60, "{embers}");
        assert!(show.heard().is_empty(), "each cue is heard once");
    }

    /// The hero burns down twice, and the round is lost: its sound plays once.
    #[test]
    fn the_end_of_a_round_is_heard_once() {
        let text = include_str!("../../../games/arena/legacy/playtests/rounds-lost.json");
        let presses = crate::script::parse(text).unwrap();
        let setup = setup();
        let mut show = ArenaShow::new(setup.clone());
        let mut follow = Follow::new(&setup);
        let mut arena = show.start();
        let mut tags = vec![];
        // A second more after the round is over, within two minutes.
        let mut end = 2 * 60 * 60;
        for tick in 0.. {
            for press in presses.iter().filter(|p| p.tick == tick) {
                for input in follow.key(&press.key, press.down) {
                    arena.input(&input).unwrap();
                }
            }
            arena.tick().unwrap();
            show.see(&arena);
            tags.extend(show.heard().into_iter().map(|cue| cue.tag));
            if arena.outcome().is_some() {
                end = end.min(tick + 60);
            }
            if tick == end {
                break;
            }
        }
        assert_eq!(arena.outcome(), Some(Outcome::Lost));
        assert_eq!(tags.iter().filter(|t| *t == LOST_CUE).count(), 1);
        assert!(!tags.iter().any(|t| t == WON_CUE));
    }

    #[test]
    fn cues_that_nobody_hears_do_not_pile_up() {
        let mut show = ArenaShow::new(setup());
        let mut arena = show.start();
        for _ in 0..10 {
            show.cue(Cue::new(WON_CUE, "", Kind::Execute));
        }
        for _ in 0..HEARD {
            show.cue(Cue::new(LOST_CUE, "", Kind::Execute));
        }
        for _ in 0..HEARD {
            show.cue(Cue::new(LAVA_CUE, LAVA_EFFECT, Kind::Add));
            show.cue(Cue::new(LAVA_CUE, LAVA_EFFECT, Kind::Remove));
        }
        arena.tick().unwrap();
        show.see(&arena);
        let heard = show.heard();
        assert_eq!(heard.len(), HEARD);
        assert!(heard.iter().all(|cue| cue.tag == LOST_CUE));
    }

    /// More one-shot cues than [`HEARD`] come while the hero stands in the lava. Its rumble still
    /// ends.
    #[test]
    fn a_loop_ends_after_the_queue_overflows() {
        use kepler_audio::{Action, Voices};
        let lava = sounds().get(LAVA_CUE, LAVA_EFFECT).unwrap().clone();
        let mut show = ArenaShow::new(setup());
        let mut arena = show.start();
        let mut voices = Voices::new(sounds());
        let mut hear = |show: &mut ArenaShow| -> Vec<Action> {
            let heard = show.heard();
            heard.iter().filter_map(|cue| voices.cue(cue)).collect()
        };
        show.cue(Cue::new(LAVA_CUE, LAVA_EFFECT, Kind::Add));
        assert_eq!(hear(&mut show), [Action::Start(lava.clone())]);
        show.cue(Cue::new(LAVA_CUE, LAVA_EFFECT, Kind::Remove));
        for _ in 0..=HEARD {
            show.cue(Cue::new(CAST_CUE, "", Kind::Execute));
        }
        arena.tick().unwrap();
        show.see(&arena);
        let actions = hear(&mut show);
        assert!(actions.contains(&Action::Stop(lava.clone())), "{actions:?}");
        // One in, one out and in again: it goes on.
        show.cue(Cue::new(LAVA_CUE, LAVA_EFFECT, Kind::Add));
        assert_eq!(hear(&mut show), [Action::Start(lava)]);
        show.cue(Cue::new(LAVA_CUE, LAVA_EFFECT, Kind::Remove));
        show.cue(Cue::new(LAVA_CUE, LAVA_EFFECT, Kind::Add));
        assert_eq!(hear(&mut show), []);
    }

    #[test]
    fn a_view_does_not_change_the_state() {
        let setup = setup();
        let mut follow = Follow::new(&setup);
        let mut player = Player::new(ArenaShow::new(setup.clone()));
        let mut alone = Arena::new(&setup, SEED);
        for tick in 0..600 {
            for (_, key, down) in KEYS.iter().filter(|(at, ..)| *at == tick) {
                let inputs = follow.key(key, *down);
                inputs.iter().for_each(|i| alone.input(i).unwrap());
                player.input(inputs);
            }
            player.step().unwrap();
            player.picture();
            player.status();
            alone.tick().unwrap();
            assert_eq!(
                player.hash().unwrap(),
                alone.world().hash().unwrap(),
                "{tick}"
            );
        }
    }

    /// A host on the other end of a live run, played by the test.
    #[derive(Clone, Default)]
    struct Wire {
        sent: Rc<RefCell<Vec<Input>>>,
        heard: Rc<RefCell<Vec<Heard>>>,
    }

    impl Link<Input> for Wire {
        fn send(&mut self, inputs: Vec<Input>) {
            self.sent.borrow_mut().extend(inputs);
        }

        fn heard(&mut self) -> Vec<Heard> {
            self.heard.take()
        }

        fn ended(&mut self, _: u64, _: u64, _: &str) {}
    }

    #[test]
    fn enter_starts_a_live_round_again_through_the_host() {
        let setup = weak();
        let wire = Wire::default();
        let mut player = Player::live(ArenaShow::new(setup.clone()), Box::new(wire.clone()));
        let mut host = Arena::new(&setup, SEED);
        let start = Start {
            start: 0,
            hash: host.world().hash().unwrap(),
        };
        wire.heard.borrow_mut().extend([
            Heard::Text(serde_json::to_string(&start).unwrap()),
            Heard::Bytes(host.world().save().unwrap()),
        ]);
        let frame = Duration::from_nanos(1_000_000_000 / 60 + 1);
        let mut tick = |player: &mut Player<ArenaShow>| {
            let inputs = wire.sent.take();
            for input in &inputs {
                host.input(input).unwrap();
            }
            let step = Step {
                tick: host.world().tick(),
                inputs,
                hash: 0,
            };
            host.tick().unwrap();
            let step = Step {
                hash: host.world().hash().unwrap(),
                ..step
            };
            let text = serde_json::to_string(&step).unwrap();
            wire.heard.borrow_mut().push(Heard::Text(text));
            // The player checks each hash.
            player.advance(frame).unwrap();
            let lost = player.heard().into_iter().filter(|cue| cue.tag == LOST_CUE);
            (lost.count(), host.outcome())
        };
        // Into the lava, again after each new life, until no life is left.
        type Tick<'a> = dyn FnMut(&mut Player<ArenaShow>) -> (usize, Option<Outcome>) + 'a;
        let lose = |player: &mut Player<ArenaShow>, tick: &mut Tick| {
            let mut lost = 0;
            for at in 0..2000 {
                if at % 60 == 0 {
                    player.input(vec![Input::Move([0.0, -1.0])]);
                }
                let (cues, outcome) = tick(player);
                lost += cues;
                if outcome.is_some() {
                    for _ in 0..30 {
                        lost += tick(player).0;
                    }
                    return (lost, outcome);
                }
            }
            panic!("the round never ended");
        };
        assert_eq!(lose(&mut player, &mut tick), (1, Some(Outcome::Lost)));
        let ended = player.ticks();

        player.restart();
        assert_eq!(*wire.sent.borrow(), [Input::Restart], "to the host");
        tick(&mut player);
        assert_eq!(player.ticks(), ended + 1, "the tick goes on");
        assert!(
            player.status().contains("player-1: Health 5 of"),
            "{}",
            player.status()
        );
        // The page forgot the last round, so it says again that this one is lost.
        assert_eq!(lose(&mut player, &mut tick), (1, Some(Outcome::Lost)));
    }

    /// A server that sends the states of the test, played by the test.
    #[derive(Clone, Default)]
    struct Snapshots {
        states: Rc<RefCell<Vec<Vec<u8>>>>,
        watches: Rc<std::cell::Cell<bool>>,
    }

    impl crate::join::Server<Input> for Snapshots {
        fn send(&mut self, _: Vec<Input>, _: Option<u64>) -> Option<u64> {
            None
        }

        fn newest(&mut self) -> Option<Vec<u8>> {
            self.states.borrow_mut().pop()
        }

        fn over(&self) -> Option<String> {
            None
        }

        fn watches(&self) -> bool {
            self.watches.get()
        }
    }

    /// A server that lets the player drive until the test says WATCH.
    #[derive(Clone, Default)]
    struct Drives {
        states: Rc<RefCell<Vec<Vec<u8>>>>,
        ahead: Rc<std::cell::Cell<Option<u64>>>,
    }

    impl crate::join::Server<Input> for Drives {
        fn send(&mut self, _: Vec<Input>, tick: Option<u64>) -> Option<u64> {
            tick
        }

        fn newest(&mut self) -> Option<Vec<u8>> {
            self.states.borrow_mut().pop()
        }

        fn over(&self) -> Option<String> {
            None
        }

        fn ahead(&mut self) -> Option<u64> {
            self.ahead.get()
        }
    }

    /// The player predicts a fireball that hits, then watches: it shows the server's older
    /// snapshot again, and forgets the hit it predicted. Before, the show kept that hit, newer
    /// than the tick it showed, and its age overflowed (#861).
    #[test]
    fn a_player_that_stops_driving_forgets_what_it_predicted() {
        use crate::player::Owner;
        let setup = setup();
        let mut follow = Follow::new(&setup);
        let mut server = Arena::new(&setup, SEED);
        // The last key before the second hit: the fireball is on its way after it.
        let pressed = 330;
        for tick in 0..=pressed {
            for (_, key, down) in KEYS.iter().filter(|(at, ..)| *at == tick) {
                for input in follow.key(key, *down) {
                    server.input(&input).unwrap();
                }
            }
            server.tick().unwrap();
        }
        let before_hit = server.world().save().unwrap();
        let mut hit = None;
        for _ in 0..120 {
            server.tick().unwrap();
            if server
                .happened()
                .iter()
                .any(|h| matches!(h, Happened::Hit { .. }))
            {
                hit = Some(server.world().tick());
                break;
            }
        }
        let hit = hit.expect("the fireball hits");

        // A snapshot on the frame of the WATCH, and none.
        for with_snapshot in [true, false] {
            let fake = Drives::default();
            let owner = Owner::Server(Box::new(fake.clone()));
            let mut player = Player::owned(ArenaShow::new(setup.clone()), Some(owner));
            fake.states.borrow_mut().push(before_hit.clone());
            fake.ahead.set(Some(hit + 2));
            for _ in 0..60 {
                player.advance(Duration::from_millis(16)).unwrap();
            }
            assert!(player.ticks() > hit, "predicted the hit");
            fake.ahead.set(None);
            if with_snapshot {
                fake.states.borrow_mut().push(before_hit.clone());
            }
            player.advance(Duration::from_millis(16)).unwrap();
            assert_eq!(player.ticks(), pressed + 1, "the server's state");
            for _ in 0..3 {
                player.advance(Duration::from_millis(16)).unwrap();
            }
        }
    }

    /// Two players that drive get the same snapshots of a server, where a goblin chases the hero.
    /// One walks left and right, which the server refuses, the other stands. Their goblins face
    /// and walk the same: they turn and walk on the way the server had them, and never towards
    /// where the prediction moved the hero (#861).
    #[test]
    fn the_others_never_turn_to_a_move_that_the_server_refuses() {
        use crate::player::Owner;
        let setup = setup();
        let mut server = Arena::new(&setup, SEED);
        // The hero walks up to a goblin, which sees it and chases it.
        server.input(&Input::Move([0.6, -0.8])).unwrap();
        for _ in 0..80 {
            server.tick().unwrap();
        }
        let first = server.world().save().unwrap();
        let mut players = vec![];
        let mut fakes = vec![];
        for _ in 0..2 {
            let fake = Drives::default();
            let owner = Owner::Server(Box::new(fake.clone()));
            let show = ArenaShow::new(setup.clone()).with_characters(Some(Characters::test()));
            players.push(Player::owned(show, Some(owner)));
            fake.states.borrow_mut().push(first.clone());
            fakes.push(fake);
        }
        // Snapshots of every third tick, which come six frames later.
        const LATE: u64 = 6;
        let mut sent = BTreeMap::new();
        let (mut compared, mut walked) = (0, 0);
        for frame in 0..240_u64 {
            if frame == 30 {
                server.input(&Input::Move([0.0, 0.0])).unwrap();
            }
            server.tick().unwrap();
            let tick = server.world().tick();
            if tick.is_multiple_of(3) {
                sent.insert(frame + LATE, server.world().save().unwrap());
            }
            for fake in &fakes {
                if let Some(state) = sent.get(&frame) {
                    fake.states.borrow_mut().push(state.clone());
                }
                fake.ahead.set(Some(tick + LATE + 2));
            }
            if frame % 20 == 0 {
                let x = if frame % 40 == 0 { 1.0 } else { -1.0 };
                players[0].input(vec![Input::Move([x, 0.0])]);
            }
            for player in &mut players {
                player.advance(Duration::from_millis(16)).unwrap();
            }
            let (walks, stands) = (players[0].others(), players[1].others());
            assert_eq!(walks.len(), stands.len(), "frame {frame}");
            for (entity, (facing, doing)) in &walks {
                let (other, did) = &stands[entity];
                let near = facing.x * other.x
                    + facing.y * other.y
                    + facing.z * other.z
                    + facing.w * other.w;
                assert!(
                    near.abs() > 0.9999,
                    "frame {frame}: {facing:?} and {other:?}"
                );
                // When it casts follows from the prediction still (#885).
                let walks = |doing: &Option<Doing>| {
                    doing.is_some_and(|d| [named().idle, named().walk, named().run].contains(&d))
                };
                if walks(doing) && walks(did) {
                    assert_eq!(doing, did, "frame {frame}");
                }
                compared += 1;
                if doing.is_some_and(|doing| doing != named().idle) {
                    walked += 1;
                }
            }
        }
        assert!(compared > 400, "{compared} goblins compared");
        assert!(walked > 60, "the goblin chases on {walked} frames");
        assert!(players[0].ticks() > server.world().tick(), "predicts");
    }

    #[test]
    fn a_player_that_joins_sees_the_end_and_who_starts_the_next_round() {
        use crate::player::{NEW_ROUND, Owner, WAITING};
        let setup = weak();
        let mut server = Arena::new(&setup, SEED);
        let mut during = None;
        for at in 0..2000 {
            if at % 60 == 0 {
                server.input(&Input::Move([0.0, -1.0])).unwrap();
            }
            server.tick().unwrap();
            if at == 10 {
                during = Some(server.world().save().unwrap());
            }
            if server.outcome().is_some() {
                break;
            }
        }
        assert_eq!(server.outcome(), Some(Outcome::Lost));
        let end = server.world().save().unwrap();

        for watches in [false, true] {
            let snapshots = Snapshots::default();
            snapshots.watches.set(watches);
            let owner = Owner::Server(Box::new(snapshots.clone()));
            let mut player = Player::owned(ArenaShow::new(setup.clone()), Some(owner));
            let frame = Duration::from_nanos(1_000_000_000 / 60 + 1);
            player.advance(frame).unwrap();
            assert_eq!(player.round_end(), None, "nothing came yet");

            // Mid-round, nothing ends yet.
            snapshots.states.borrow_mut().push(during.clone().unwrap());
            player.advance(frame).unwrap();
            assert_eq!(player.round_end(), None);
            let others = player.picture().tags.len();

            snapshots.states.borrow_mut().push(end.clone());
            player.advance(frame).unwrap();
            let next = if watches { WAITING } else { NEW_ROUND };
            let want = format!("Defeat · {next}");
            assert_eq!(player.round_end().as_deref(), Some(&want[..]));
            assert!(player.status().ends_with(&format!(" | {want}")));
            let tags = player.picture().tags;
            assert_eq!(tags.len(), others + 1, "and the names of the goblins");
            let texts = |content: &kepler_ui::ShownContent| -> Vec<String> {
                match content {
                    kepler_ui::ShownContent::Boxes { children, .. } => children
                        .iter()
                        .map(|child| match &child.content {
                            kepler_ui::ShownContent::Text { text, .. } => text.clone(),
                            other => format!("{other:?}"),
                        })
                        .collect(),
                    _ => vec![],
                }
            };
            let shown = tags.iter().map(|tag| texts(&tag.shown.content));
            assert_eq!(shown.filter(|t| *t == ["Defeat", next]).count(), 1);
            // The game's screen would say that Enter plays again, also to one who watches.
            let values = player.values();
            assert!(!values.flag("lost") && !values.flag("won"));

            // Joined after the end: the same.
            let snapshots = Snapshots::default();
            snapshots.watches.set(watches);
            let owner = Owner::Server(Box::new(snapshots.clone()));
            let mut late = Player::owned(ArenaShow::new(setup.clone()), Some(owner));
            snapshots.states.borrow_mut().push(end.clone());
            late.advance(frame).unwrap();
            assert_eq!(late.round_end().as_deref(), Some(&want[..]));
        }
    }

    /// A driver and a watcher join a server of arena through `kepler-netsim` at 150 ms each way
    /// and 2 % loss, as `kepler serve-game --lag 150`. The driver walks now and then: its hero
    /// moves on the frame after the key, though the server runs the walk about 300 ms later. Now and
    /// then it walks forward, which the server refuses: the hero goes back a step a frame. The
    /// watcher shows only the server's snapshots, and both end with the server's state (#858).
    #[test]
    fn the_hero_of_a_joined_player_moves_on_the_next_frame() {
        use crate::join::{Remote, WATCH, tests::Sim};
        use crate::player::Owner;
        use kepler_netsim::{Chance, Impairments, Network, Side};
        use kepler_replay::Header;
        use kepler_server::{Config, Host, Player as Seat};
        use std::cell::Cell;

        const TICK: u64 = 16_667;
        const FRAME: Duration = Duration::from_micros(TICK);
        let link = Impairments {
            delay: 150_000,
            loss: Chance::percent(2),
            ..Impairments::NONE
        };
        let header = Header {
            build: 0,
            content: 0,
            scripts: 0,
            seed: SEED,
        };
        let setup = setup();
        const FORWARD: Input = Input::Move([0.0, 1.0]);
        let refuse = |_: Seat, input: &Input| *input != FORWARD;
        let mut host =
            Host::with_rules(Arena::new(&setup, SEED), header, Config::DEFAULT, refuse).unwrap();
        let clock = Rc::new(Cell::new(0_u64));
        let mut seats = vec![];
        let mut players = vec![];
        for seed in [858, 859] {
            let network = Rc::new(RefCell::new(Network::symmetric(seed, link)));
            let theirs = Sim(network.clone(), Side::A);
            let id = host.connect();
            let now = clock.clone();
            let remote = Remote::join(Sim(network.clone(), Side::B))
                .unwrap()
                .with_clock(move || now.get());
            let owner = Owner::Server(Box::new(remote));
            players.push(Player::owned(ArenaShow::new(setup.clone()), Some(owner)));
            seats.push((network, theirs, id));
        }
        let mut hashes = BTreeMap::new();
        let (mut starts, mut delays) = (0, vec![]);
        // The frame of the last walk, and where the hero was shown before it.
        let mut walked: Option<(u64, Vec3, f32)> = None;
        let mut watcher_ahead = 0;
        let (mut corrected, mut correcting) = (0, 0.0_f32);
        let step = kepler_client::Smoothing::DEFAULT.step;
        let end = 40 * 60;
        for frame in 0..end + 120 {
            // The server ticks in the middle of the client's frames.
            for t in [frame * TICK, frame * TICK + TICK / 2] {
                clock.set(t);
                for (network, _, _) in &seats {
                    network.borrow_mut().advance_to(t);
                }
                if t % TICK != 0 {
                    continue;
                }
                for (_, theirs, id) in &mut seats {
                    host.receive(*id, theirs, t).unwrap();
                }
                if frame == 60 {
                    let (_, theirs, id) = &mut seats[1];
                    host.send_reliable(*id, theirs, WATCH.to_vec()).unwrap();
                }
                host.tick(t).unwrap();
                let world = host.game().world();
                hashes.insert(world.tick(), world.hash().unwrap());
                for (_, theirs, id) in &mut seats {
                    if host.players().any(|p| p == *id) {
                        host.send(*id, theirs).unwrap();
                    }
                }
            }
            if frame >= end {
                // The players stop: the server catches up with what they predicted.
                continue;
            }
            for player in &mut players {
                player.advance(FRAME).unwrap();
            }
            // A correction never shows more than a step a frame.
            let now = players[0].correcting();
            if now > correcting + 1e-4 {
                corrected += 1;
            } else {
                assert!(correcting - now <= step + 1e-4, "{correcting} to {now}");
            }
            correcting = now;
            let shown = players[0].picture().focus;
            if let (Some((at, from, x)), Some(shown)) = (walked, shown)
                && (shown.x - from.x) * x > 0.005
            {
                delays.push(frame - at);
                walked = None;
            }
            // Walks left or right for half a second, then stands for one.
            if frame > 300 && frame % 90 == 0 && players[0].round_end().is_none() {
                let x = if (frame / 90) % 2 == 0 { 1.0 } else { -1.0 };
                players[0].input(vec![Input::Move([x, 0.0])]);
                if let (None, Some(shown)) = (walked, shown) {
                    walked = Some((frame, shown, x));
                    starts += 1;
                }
            }
            if frame > 300 && frame % 90 == 30 {
                players[0].input(vec![Input::Move([0.0, 0.0])]);
            }
            if frame > 300 && frame % 450 == 60 {
                players[0].input(vec![FORWARD]);
            }
            // Once it heard that it watches, the watcher predicts nothing.
            if frame > 120 && players[1].ticks() > host.game().world().tick() {
                watcher_ahead += 1;
            }
        }
        assert!(starts > 20, "{starts} walks");
        assert_eq!(delays.len(), starts, "walks that never showed: {delays:?}");
        assert!(
            delays.iter().all(|d| *d <= 1),
            "frames to the walk: {delays:?}"
        );
        assert_eq!(watcher_ahead, 0, "the watcher runs ahead of the server");
        assert!(corrected >= 3, "{corrected} corrections");
        // Every snapshot that a client restored or confirmed is the server's, and both end with
        // its state.
        for player in &players {
            assert!(player.restored().len() > 1000);
            for (tick, hash) in player.restored() {
                assert_eq!(hashes.get(tick), Some(hash), "tick {tick}");
            }
            let tick = player.ticks();
            assert_eq!(
                hashes.get(&tick),
                Some(&player.hash().unwrap()),
                "tick {tick}"
            );
        }
        assert!(
            players[0].ticks() > players[1].ticks() + 10,
            "the driver runs ahead of the server: {} and {}",
            players[0].ticks(),
            players[1].ticks()
        );
    }

    #[test]
    fn a_round_of_its_own_says_that_enter_starts_the_next() {
        let mut player = Player::new(ArenaShow::new(weak()));
        let tags = player.picture().tags.len();
        for at in 0..2000 {
            if player.round_end().is_some() {
                break;
            }
            if at % 60 == 0 {
                player.input(vec![Input::Move([0.0, -1.0])]);
            }
            player.step().unwrap();
        }
        assert_eq!(
            player.round_end().as_deref(),
            Some("Defeat · Enter: new round")
        );
        // Its own screen says so, and no tag repeats it.
        assert!(player.values().flag("lost"));
        assert_eq!(player.picture().tags.len(), tags);
    }

    #[test]
    fn a_restart_forgets_what_happened() {
        let mut player = Player::new(ArenaShow::new(setup()));
        let (picture, status) = (player.picture(), player.status());
        player.input(vec![kepler_arena::Input::Press("Fire".into())]);
        for _ in 0..40 {
            player.step().unwrap();
        }
        assert_ne!(player.picture(), picture);
        player.restart();
        assert_eq!((player.picture(), player.status()), (picture, status));
        assert!(player.heard().is_empty());
    }

    /// A joined player sees each round through snapshots alone. After each restart it shows the
    /// new round as one that joined then does, with as much to draw, and hears the end of each.
    #[test]
    fn a_joined_player_forgets_the_last_round_on_a_restart() {
        use crate::player::Owner;
        let setup = weak();
        let joined = |snapshots: &Snapshots| {
            let show = ArenaShow::new(setup.clone()).with_characters(Some(Characters::test()));
            Player::owned(show, Some(Owner::Server(Box::new(snapshots.clone()))))
        };
        let frame = Duration::from_nanos(1_000_000_000 / 60 + 1);
        let snapshots = Snapshots::default();
        let mut player = joined(&snapshots);
        let mut server = Arena::new(&setup, SEED);
        let mut work = vec![];
        for round in 0..4 {
            if round > 0 {
                server.input(&Input::Restart).unwrap();
            }
            let fresh = Snapshots::default();
            let mut late = joined(&fresh);
            let mut heard = vec![];
            for at in 0..2000 {
                if at % 60 == 0 {
                    server.input(&Input::Move([0.0, -1.0])).unwrap();
                }
                server.tick().unwrap();
                let state = server.world().save().unwrap();
                for (snapshots, player) in [(&snapshots, &mut player), (&fresh, &mut late)] {
                    snapshots.states.borrow_mut().push(state.clone());
                    player.advance(frame).unwrap();
                }
                // Only the first state of each round stops the sounds of the last one.
                assert_eq!(player.started_again(), at == 0, "round {round}, {at}");
                heard.extend(player.heard());
                if at == 30 {
                    let picture = player.picture();
                    assert_eq!(picture, late.picture(), "round {round}");
                    let vertices: usize = picture.figures.iter().map(|f| f.positions.len()).sum();
                    work.push((player.show().bodies.len(), picture.figures.len(), vertices));
                }
                if server.outcome().is_some() {
                    break;
                }
            }
            assert_eq!(server.outcome(), Some(Outcome::Lost));
            let lost = heard.iter().filter(|cue| cue.tag == LOST_CUE).count();
            assert_eq!(lost, 1, "round {round}");
        }
        assert!(work[0].1 > 0);
        assert!(work.iter().all(|w| *w == work[0]), "{work:?}");
    }
    #[test]
    fn a_replay_has_the_states_that_were_played() {
        use kepler_replay::Replay;
        let setup = setup();
        let replay = Replay::<Input>::from_bytes(&replay(700).unwrap()).unwrap();
        assert_eq!(replay.fits(&setup.header(7)), Ok(()));
        let mut compared = 0;
        for (tick, hash) in (1..).zip(hashes(700).unwrap()) {
            // The replay takes the hash of a tick after its inputs, and `hashes` before them.
            if replay.inputs_at(tick).count() == 0 {
                assert_eq!(replay.hashes[tick as usize], hash, "tick {tick}");
                compared += 1;
            }
        }
        assert!(compared > 680, "{compared}");
        assert_eq!(replay.snapshots.len(), 2);
        let fresh = || Arena::new(&setup, 7);
        kepler_replay::play(&replay, fresh(), fresh).unwrap();
    }

    #[test]
    fn a_replay_is_checked_here_as_natively() {
        use kepler_replay::Replay;
        let mut bytes = replay(300).unwrap();
        let said = check(&bytes).unwrap();
        let run = Replay::<Input>::from_bytes(&bytes).unwrap();
        let end = format!("state hash {:016x} at the end", run.hashes[300]);
        assert_eq!(
            said,
            format!("the run is the same: 300 ticks, 1 snapshots, {end}")
        );
        // The last byte is in the last hash.
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        assert!(check(&bytes).is_err());
    }

    #[test]
    fn a_replay_ends_where_the_player_is() {
        use kepler_replay::Replay;
        let mut player = Player::new(ArenaShow::new(setup()));
        player.input(vec![Input::Press("Fire".into())]);
        let size = |player: &Player<_>| {
            let replay = Replay::<Input>::from_bytes(&player.replay().unwrap()).unwrap();
            (replay.last(), replay.inputs.len())
        };
        // No tick applied this one yet, so it isn't part of the run.
        assert_eq!(size(&player), (0, 0));
        player.step().unwrap();
        assert_eq!(size(&player), (1, 1));
        player.restart();
        assert_eq!(size(&player), (0, 0));
        let pile = Player::new(crate::scene::Pile { bodies: 1 }).replay();
        assert_eq!(pile.unwrap_err().to_string(), "this game writes no replay");
    }

    /// The keys change the state from the first of them on.
    #[test]
    fn the_keys_change_the_state() {
        let played = hashes(20).unwrap();
        assert_eq!(played.len(), 20);
        let mut alone = Player::new(ArenaShow::new(setup()));
        for (tick, hash) in played.into_iter().enumerate() {
            alone.step().unwrap();
            assert_eq!(hash == alone.hash().unwrap(), tick < 10, "{tick}");
        }
    }
}
