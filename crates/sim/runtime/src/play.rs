//! What a block system reads and does through UGAS (decision 0013): attributes, tags, effects and
//! abilities by name. Everything goes through the UGAS runtime, as a region's effects do, so
//! prediction, cues and replays see it as any other effect or activation.

use std::collections::BTreeSet;

use kepler_ecs::{Entity, World};
use kepler_script::{Error, Gameplay};
use kepler_ugas::content::{Definitions, Duration, EffectDef, Tag};
use kepler_ugas::{
    AbilityId, AttributeId, EffectId, EffectSpec, Handle, NotActivated, Rejected, TagId,
    activate_by_name, apply_from_world, content_of, remove, view,
};

/// The name of the effect that grants one tag for a system. The space keeps it apart from the
/// names of documents.
fn tag_effect(tag: &str) -> EffectId {
    EffectId::of(&format!("kepler.tag {tag}"))
}

/// Adds an infinite effect for each tag that an effect of the game grants, which only grants that
/// tag. [`Gameplay::Grant`] applies it. Content isn't state, so hashes don't change.
pub(crate) fn add_tag_effects(definitions: &mut Definitions) {
    let tags: BTreeSet<String> = definitions
        .effects
        .iter()
        .flat_map(|e| &e.granted_tags)
        .map(|tag| tag.name().to_owned())
        .collect();
    for tag in tags {
        definitions.effects.push(EffectDef {
            name: format!("kepler.tag {tag}"),
            duration: Duration::Infinite,
            granted_tags: vec![Tag::new(&tag)],
            ..EffectDef::default()
        });
    }
}

fn one(yes: bool) -> Vec<u8> {
    vec![u8::from(yes)]
}

fn no_controller(entity: Entity) -> Error {
    Error::NoController(entity.to_string())
}

/// Applies an effect that the content has. The handle of its instance if UGAS took it, `None` if a
/// rule of the effect refused it.
fn apply(world: &mut World, entity: Entity, effect: EffectId) -> Result<Option<Handle>, Error> {
    match apply_from_world(world, entity, EffectSpec::new(effect)) {
        Ok(application) => Ok(Some(application.handle)),
        Err(Rejected::NoController) => Err(no_controller(entity)),
        Err(Rejected::Overflow(overflow)) => Err(Error::Gameplay(overflow.to_string())),
        Err(_) => Ok(None),
    }
}

/// Removes the one instance, active or in a queue, whose handle is written in `digits`. A handle
/// that the entity doesn't have is an error, so that a system sees a stale one.
fn remove_one(world: &mut World, entity: Entity, digits: &str) -> Result<Vec<u8>, Error> {
    let stale = || Error::NoHandle(digits.to_owned(), entity.to_string());
    let bits: u64 = digits.parse().map_err(|_| stale())?;
    let seen = view(world, entity).ok_or_else(|| no_controller(entity))?;
    let handle = seen
        .handles()
        .find(|h| h.to_bits() == bits)
        .ok_or_else(stale)?;
    drop(seen);
    // `false` only if the instance is ending already, which is as good.
    remove(world, entity, handle).map_err(|e| Error::Gameplay(e.to_string()))?;
    Ok(vec![])
}

/// Removes the instances of an effect. With `all`, every one, those that wait in a queue first so
/// that none of them starts. Else only the earliest active one. Returns how many went.
fn take_back(world: &mut World, entity: Entity, effect: EffectId, all: bool) -> Result<u64, Error> {
    let seen = view(world, entity).ok_or_else(|| no_controller(entity))?;
    let active = seen
        .effects()
        .filter(|e| e.effect == effect)
        .map(|e| e.handle);
    let handles: Vec<_> = if all {
        let waiting = seen.waiting().filter(|(_, e)| *e == effect).map(|(h, _)| h);
        waiting.chain(active).collect()
    } else {
        active.take(1).collect()
    };
    drop(seen);
    let mut gone = 0;
    for handle in handles {
        if remove(world, entity, handle).map_err(|e| Error::Gameplay(e.to_string()))? {
            gone += 1;
        }
    }
    Ok(gone)
}

/// Tries an ability of `entity` on a target, both written in `name` as [`Gameplay::Activate`] says.
/// Whether it started. A check of UGAS that fails is only a `false`, as for a player's input.
fn try_ability(world: &mut World, entity: Entity, name: &str) -> Result<bool, Error> {
    let bad = || Error::Gameplay(format!("`{name}` isn't a target and an ability"));
    let (digits, ability) = name.split_once(' ').ok_or_else(bad)?;
    let target = Entity::from_bits(digits.parse().map_err(|_| bad())?);
    let id = AbilityId::of(ability);
    if content_of(world).ability(id).is_none() {
        return Err(Error::NoAbility(ability.to_owned()));
    }
    if view(world, entity).is_none() {
        return Err(no_controller(entity));
    }
    match activate_by_name(world, entity, id, Some(target)) {
        Ok(_) => Ok(true),
        Err(NotActivated::Rejected(Rejected::Overflow(overflow))) => {
            Err(Error::Gameplay(overflow.to_string()))
        }
        Err(_) => Ok(false),
    }
}

/// The [`kepler_script::Play`] of the runtime.
pub(crate) fn answer(
    world: &mut World,
    what: Gameplay,
    entity: Entity,
    name: &str,
) -> Result<Vec<u8>, Error> {
    let content = content_of(world);
    let effect = |id: EffectId, missing: fn(String) -> Error| {
        content
            .effect(id)
            .map(|_| id)
            .ok_or_else(|| missing(name.to_owned()))
    };
    match what {
        Gameplay::Attribute | Gameplay::BaseAttribute | Gameplay::Tag => {
            let seen = view(world, entity).ok_or_else(|| no_controller(entity))?;
            let attribute = AttributeId::of(name);
            let value = match what {
                Gameplay::Attribute => seen.current(attribute),
                Gameplay::BaseAttribute => seen.base(attribute),
                _ => {
                    let tag = TagId::of(name);
                    if !content.knows_tag(tag) {
                        return Err(Error::NoSuchTag(name.to_owned()));
                    }
                    let count = seen.all_tag_count(tag) as u64;
                    return Ok(count.to_le_bytes().to_vec());
                }
            };
            let value =
                value.ok_or_else(|| Error::NoAttribute(name.to_owned(), entity.to_string()))?;
            Ok(value.to_le_bytes().to_vec())
        }
        Gameplay::Apply => {
            let handle = apply(world, entity, effect(EffectId::of(name), Error::NoEffect)?)?;
            Ok(handle.map_or(0, Handle::to_bits).to_le_bytes().to_vec())
        }
        Gameplay::Remove => {
            let id = effect(EffectId::of(name), Error::NoEffect)?;
            Ok(take_back(world, entity, id, true)?.to_le_bytes().to_vec())
        }
        Gameplay::Grant => Ok(one(apply(
            world,
            entity,
            effect(tag_effect(name), Error::NoTag)?,
        )?
        .is_some())),
        Gameplay::Revoke => {
            let id = effect(tag_effect(name), Error::NoTag)?;
            Ok(one(take_back(world, entity, id, false)? == 1))
        }
        Gameplay::RemoveHandle => remove_one(world, entity, name),
        Gameplay::Activate => Ok(one(try_ability(world, entity, name)?)),
        Gameplay::HasAttribute => {
            let seen = view(world, entity).ok_or_else(|| no_controller(entity))?;
            Ok(one(seen.current(AttributeId::of(name)).is_some()))
        }
        // The runtime answers these from its scenes, before it asks here.
        Gameplay::LeaveRegions | Gameplay::KeepOut | Gameplay::LetIn => {
            Err(Error::Gameplay("the game has no regions".into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use kepler_ecs::World;
    use kepler_script::{Error, Gameplay};
    use kepler_ugas::content::{AbilityDef, AbilityGrant, Content, ControllerDef, Definitions};
    use kepler_ugas::{AbilityId, ControllerId, add_controller, install};

    use super::answer;

    /// An owner with `Strike`, and a target. `Strike` does nothing, and nothing holds it back.
    fn world() -> (World, u64, u64) {
        let definitions = Definitions {
            abilities: vec![AbilityDef {
                name: "Strike".into(),
                ..AbilityDef::default()
            }],
            controllers: vec![ControllerDef {
                name: "Thing".into(),
                abilities: vec![AbilityGrant::new(AbilityId::of("Strike"))],
                ..ControllerDef::default()
            }],
            ..Definitions::default()
        };
        let mut world = World::new();
        install(&mut world, Arc::new(Content::new(definitions).unwrap()));
        let [owner, target] = [1, 2].map(|seed| {
            let entity = world.spawn();
            add_controller(&mut world, entity, ControllerId::of("Thing"), seed).unwrap();
            entity
        });
        (world, owner.to_bits(), target.to_bits())
    }

    fn try_ability(world: &mut World, owner: u64, name: &str) -> Result<Vec<u8>, Error> {
        let owner = kepler_ecs::Entity::from_bits(owner);
        answer(world, Gameplay::Activate, owner, name)
    }

    #[test]
    fn an_ability_starts_on_its_target() {
        let (mut world, owner, target) = world();
        let started = try_ability(&mut world, owner, &format!("{target} Strike"));
        assert_eq!(started.unwrap(), [1]);
    }

    #[test]
    fn an_ability_that_the_game_lacks_is_an_error() {
        let (mut world, owner, target) = world();
        let failed = try_ability(&mut world, owner, &format!("{target} Nothing"));
        assert!(matches!(failed, Err(Error::NoAbility(name)) if name == "Nothing"));
    }

    #[test]
    fn an_owner_without_a_controller_is_an_error() {
        let (mut world, _, target) = world();
        let nobody = world.spawn().to_bits();
        let failed = try_ability(&mut world, nobody, &format!("{target} Strike"));
        assert!(matches!(failed, Err(Error::NoController(_))), "{failed:?}");
    }

    #[test]
    fn an_attribute_that_an_entity_lacks_is_no_error_to_ask_for() {
        let (mut world, owner, _) = world();
        let owner = kepler_ecs::Entity::from_bits(owner);
        let has = answer(&mut world, Gameplay::HasAttribute, owner, "Speed");
        assert_eq!(has.unwrap(), [0]);
        let nobody = world.spawn();
        let failed = answer(&mut world, Gameplay::HasAttribute, nobody, "Speed");
        assert!(matches!(failed, Err(Error::NoController(_))), "{failed:?}");
    }

    #[test]
    fn a_name_without_a_target_is_an_error() {
        let (mut world, owner, _) = world();
        for name in ["Strike", "x Strike"] {
            let failed = try_ability(&mut world, owner, name);
            assert!(
                matches!(failed, Err(Error::Gameplay(_))),
                "{name}: {failed:?}"
            );
        }
    }

    #[test]
    fn an_owner_without_the_ability_does_not_start_it() {
        let definitions = Definitions {
            abilities: vec![AbilityDef {
                name: "Strike".into(),
                ..AbilityDef::default()
            }],
            controllers: vec![ControllerDef {
                name: "Bare".into(),
                ..ControllerDef::default()
            }],
            ..Definitions::default()
        };
        let mut world = World::new();
        install(&mut world, Arc::new(Content::new(definitions).unwrap()));
        let owner = world.spawn();
        add_controller(&mut world, owner, ControllerId::of("Bare"), 1).unwrap();
        let started = try_ability(
            &mut world,
            owner.to_bits(),
            &format!("{} Strike", owner.to_bits()),
        );
        assert_eq!(started.unwrap(), [0]);
    }
}
