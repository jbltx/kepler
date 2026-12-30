//! Who is down: Health reached 0, and the body fell as a ragdoll. The player stands up again while
//! it has lives left.

use crate::game::{MIDDLE, Rules, middle};
use crate::minds::{Fall, Minds, Order};
use crate::perception::Aware;
use crate::regions;
use kepler_ecs::{Component, Entity, Resource, World};
use kepler_math::{Pcg32, Transform, Vec3};
use kepler_physics::{Body, Joint, Motion, Physics, Shape};
use kepler_ugas::{Anchor, AttributeId, ControllerId, EffectSpec};
use serde::{Deserialize, Serialize};

/// What a round has come to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Round {
    /// How often the player can still go down.
    pub lives: u32,
    /// For the controller that each new life gets.
    pub seeds: Pcg32,
    /// How the round ended. Nothing changes it after that.
    pub outcome: Option<Outcome>,
}

/// How a round ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    /// Everybody on another team than the player's is down.
    Won,
    /// The player is down, with no life left.
    Lost,
}

impl Resource for Round {
    const NAME: &str = "arena.round";
}

/// Where and how the player stands up again.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Respawn {
    pub feet: [f64; 3],
    pub ticks: u64,
    /// Of its placement: a new life starts as the scene does.
    pub config: ControllerId,
}

/// Somebody whose Health reached 0. It has no character and no [`Anchor`] any more, so it walks
/// nowhere, no region holds it, and no ability finds it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Down {
    /// The tick at whose end it went down.
    pub since: u64,
    /// The bodies of its ragdoll, in the order of [`PARTS`]. The first is the pelvis.
    pub parts: Vec<Entity>,
    /// The tick at whose start it stands up again. `None` if it stays down.
    pub stands_at: Option<u64>,
}

impl Component for Down {
    const NAME: &str = "arena.down";
}

/// A part of the ragdoll. The pelvis is the first, and each other one hangs on its parent.
struct Limb {
    parent: usize,
    shape: Shape,
    /// From the pelvis, standing.
    center: Vec3,
    /// Where it hangs on its parent, from the pelvis.
    joint: Vec3,
    cone: f32,
    twist: [f32; 2],
}

/// A shape, from the pelvis: where its middle is and where it hangs on its parent, standing.
type Part = (usize, Shape, [f32; 3], [f32; 3], f32, [f32; 2]);

/// Eleven parts and ten joints: the ragdoll of `gates/scenes`, which drops eight of them. Plain data:
/// a `const fn` would only run while it compiles, and coverage would count its lines as missed.
#[rustfmt::skip]
const PARTS: [Part; 11] = [
    (0, Shape::Box { half: Vec3::new(0.17, 0.10, 0.11) }, [0.0, 0.0, 0.0], [0.0; 3], 0.0, [0.0; 2]),
    (0, Shape::Box { half: Vec3::new(0.18, 0.22, 0.11) }, [0.0, 0.34, 0.0], [0.0, 0.11, 0.0], 0.5, [-0.3, 0.5]),
    (1, Shape::Sphere { radius: 0.12 }, [0.0, 0.71, 0.0], [0.0, 0.57, 0.0], 0.6, [-0.7, 0.4]),
    // The left arm and leg, then the right ones.
    (1, Shape::Capsule { half: 0.10, radius: 0.06 }, [-0.26, 0.36, 0.0], [-0.26, 0.52, 0.0], 1.2, [-0.5, 0.9]),
    (3, Shape::Capsule { half: 0.10, radius: 0.05 }, [-0.26, 0.03, 0.0], [-0.26, 0.19, 0.0], 0.9, [-0.2, 0.6]),
    (0, Shape::Capsule { half: 0.13, radius: 0.07 }, [-0.12, -0.32, 0.0], [-0.12, -0.11, 0.0], 0.9, [-0.2, 0.4]),
    (5, Shape::Capsule { half: 0.13, radius: 0.06 }, [-0.12, -0.73, 0.0], [-0.12, -0.53, 0.0], 0.8, [-0.1, 0.3]),
    (1, Shape::Capsule { half: 0.10, radius: 0.06 }, [0.26, 0.36, 0.0], [0.26, 0.52, 0.0], 1.2, [-0.5, 0.9]),
    (7, Shape::Capsule { half: 0.10, radius: 0.05 }, [0.26, 0.03, 0.0], [0.26, 0.19, 0.0], 0.9, [-0.2, 0.6]),
    (0, Shape::Capsule { half: 0.13, radius: 0.07 }, [0.12, -0.32, 0.0], [0.12, -0.11, 0.0], 0.9, [-0.2, 0.4]),
    (9, Shape::Capsule { half: 0.13, radius: 0.06 }, [0.12, -0.73, 0.0], [0.12, -0.53, 0.0], 0.8, [-0.1, 0.3]),
];

fn limbs() -> Vec<Limb> {
    let vector = |[x, y, z]: [f32; 3]| Vec3::new(x, y, z);
    PARTS
        .into_iter()
        .map(|(parent, shape, center, joint, cone, twist)| Limb {
            parent,
            shape,
            center: vector(center),
            joint: vector(joint),
            cone,
            twist,
        })
        .collect()
}

/// From the feet to the pelvis. The lowest foot is then a little above them.
const PELVIS: f32 = 0.94;

/// How fast a body that goes down turns backwards, in radians per second. Without it, a ragdoll
/// that stood still could stay on its feet.
const TOPPLE: Vec3 = Vec3::new(-2.0, 0.0, 0.0);

/// Puts down everybody whose Health reached 0: it gets the effect of the rules, and its body falls.
/// After the effects, so a hit counts in the tick it lands.
pub(crate) fn deaths(world: &mut World) {
    let rules = Rules::of(world);
    let Some(effect) = rules.death else {
        return;
    };
    let health = AttributeId::of("Health");
    let anchors = world.read::<Anchor>();
    let fallen: Vec<Entity> = anchors
        .iter()
        .map(|(entity, _)| entity)
        .filter(|entity| {
            let view = kepler_ugas::view(world, *entity);
            view.and_then(|view| view.current(health))
                .is_some_and(|health| health <= 0.0)
        })
        .collect();
    drop(anchors);
    for entity in fallen {
        // A document can refuse it, such as with a tag that blocks it. It goes down all the same.
        let _ = kepler_ugas::apply(world, entity, EffectSpec::new(effect));
        fall(world, entity);
    }
}

/// Swaps the character for a ragdoll that has its place and speed. The player loses a life.
pub(crate) fn fall(world: &mut World, entity: Entity) {
    let rules = Rules::of(world);
    let mut stands_at = None;
    if entity == rules.player {
        let mut round = world.resource_mut::<Round>();
        round.lives = round.lives.saturating_sub(1);
        if let Some(respawn) = rules.respawn.as_ref().filter(|_| round.lives > 0) {
            stands_at = Some(world.tick() + respawn.ticks);
        }
    }
    world.remove::<Anchor>(entity);
    regions::leave(world, entity);
    let tick = world.tick();
    // Awareness is older than a fall, as an observer looks only when it is due. Who went down at an
    // earlier tick saw nothing since. Who goes down at this tick, before or after, saw it.
    let aware = world.resource::<Aware>().observers_of(entity);
    let downs = world.read::<Down>();
    let aware: Vec<Entity> = aware
        .into_iter()
        .filter(|o| downs.get(*o).is_none_or(|d| d.since == tick))
        .collect();
    drop(downs);
    for (&character, mind) in &mut world.resource_mut::<Minds>().0 {
        // An order to chase it ends here. Else a goblin would chase a new life that it never saw.
        if mind.holds.is_some_and(|h| h.order == Order::Chase(entity)) {
            mind.holds = None;
        }
        mind.forget(tick);
        if character == entity || aware.contains(&character) {
            mind.falls.push(Fall { who: entity, tick });
        }
    }
    let limbs = limbs();
    let parts: Vec<Entity> = limbs.iter().map(|_| world.spawn()).collect();
    let mut physics = world.part_mut::<Physics>(Physics::NAME);
    let character = physics
        .transform(entity)
        .expect("who stands has a character");
    let speed = physics.velocity(entity).unwrap_or(Vec3::ZERO);
    physics.remove_character(entity);
    let pelvis = character.position + Vec3::Y * (PELVIS - MIDDLE);
    let walk = Vec3::new(speed.x, 0.0, speed.z);
    for (limb, &part) in limbs.iter().zip(&parts) {
        let body = Body::new(limb.shape.clone(), Motion::Dynamic, pelvis + limb.center);
        let body = Body {
            linear: walk + TOPPLE.cross(limb.center),
            angular: TOPPLE,
            ..body
        };
        physics.add_body(part, body);
    }
    for (limb, &part) in limbs.iter().zip(&parts).skip(1) {
        let parent = &limbs[limb.parent];
        physics.add_joint(Joint {
            a: parts[limb.parent],
            b: part,
            anchor_a: limb.joint - parent.center,
            anchor_b: limb.joint - limb.center,
            cone: limb.cone,
            twist: limb.twist,
        });
    }
    drop(physics);
    let since = world.tick();
    world.insert(
        entity,
        Down {
            since,
            parts,
            stands_at,
        },
    );
}

/// Stands up who is due, at the start of the tick: a new controller, as at the start of the game,
/// and a character at the spawn point. Its ragdoll goes. Nobody stands up once the round is over:
/// the new controller wouldn't have the effect of the outcome.
pub(crate) fn respawns(world: &mut World) {
    let rules = Rules::of(world);
    let Some(respawn) = &rules.respawn else {
        return;
    };
    if world.resource::<Round>().outcome.is_some() {
        return;
    }
    let tick = world.tick();
    let due = world.read::<Down>().get(rules.player).cloned();
    let Some(down) = due.filter(|d| d.stands_at.is_some_and(|at| at <= tick)) else {
        return;
    };
    let player = rules.player;
    world.remove::<Down>(player);
    let mut physics = world.part_mut::<Physics>(Physics::NAME);
    for &part in &down.parts {
        physics.remove_body(part);
    }
    physics.add_character(player, middle(respawn.feet));
    drop(physics);
    for part in down.parts {
        world.despawn(part);
    }
    let seed = world.resource_mut::<Round>().seeds.derive().state();
    kepler_ugas::add_controller(world, player, respawn.config, seed).expect("`load` checked it");
    world.insert(
        player,
        Anchor {
            position: respawn.feet,
        },
    );
}

/// The shape and place of each part of somebody's ragdoll, the pelvis first. Empty if it stands.
pub(crate) fn ragdoll(world: &World, entity: Entity) -> Vec<(Shape, Transform)> {
    let downs = world.read::<Down>();
    let Some(down) = downs.get(entity) else {
        return vec![];
    };
    let physics = world.part::<Physics>(Physics::NAME);
    limbs()
        .into_iter()
        .zip(&down.parts)
        .map(|(limb, &part)| {
            let at = physics.transform(part).expect("a part has a body");
            (limb.shape, at)
        })
        .collect()
}

/// Ends the round once the player is down for good, or everybody on another team is. A round that
/// can end both ways in one tick is lost. The player gets the effect of the outcome.
pub(crate) fn outcome(world: &mut World) {
    if world.resource::<Round>().outcome.is_some() {
        return;
    }
    let rules = Rules::of(world);
    let downs = world.read::<Down>();
    let is_lost = downs
        .get(rules.player)
        .is_some_and(|down| down.stands_at.is_none());
    let is_won = !rules.foes.is_empty() && rules.foes.iter().all(|foe| downs.contains(*foe));
    drop(downs);
    let (outcome, effect) = match (is_lost, is_won) {
        (true, _) => (Outcome::Lost, rules.lost),
        (false, true) => (Outcome::Won, rules.won),
        (false, false) => return,
    };
    world.resource_mut::<Round>().outcome = Some(outcome);
    if let Some(effect) = effect {
        // A document can refuse it, such as with a tag that blocks it. The round is over all the same.
        let _ = kepler_ugas::apply(world, rules.player, EffectSpec::new(effect));
    }
}
