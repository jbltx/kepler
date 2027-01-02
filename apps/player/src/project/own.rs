//! What the screens of a project may show of the person's own entity, the one that the role of
//! their seat controls: its attributes, its tags and its abilities, as `own/<name>`. The names come
//! from the project's documents, so a screen that names another one is refused when it is read.

use kepler_content::{Game, Kind};
use kepler_ecs::{Entity, World};
use kepler_ugas::content::{AbilityDef, Bound};
use kepler_ugas::{AbilityId, AttributeId, ControllerId, EffectSpec, Grant, TagId, Time, View};
use kepler_ui::Values;
use std::collections::{BTreeMap, BTreeSet};

/// The flag of a person who has an entity, and what each name of it begins with.
const OWN: &str = "own";

/// What an ability does now. Exactly one holds for each ability that the entity has, over all its
/// grants of it.
const STATES: [&str; 5] = ["active", "cooling", "blocked", "short", "ready"];

/// The names of a project's documents that its screens may show of the person's own entity.
#[derive(Debug, Default)]
pub struct Own {
    attributes: BTreeSet<String>,
    tags: BTreeSet<String>,
    abilities: BTreeSet<String>,
    /// The upper bound of each attribute that has one, by controller.
    most: BTreeMap<ControllerId, BTreeMap<String, Bound>>,
}

impl Own {
    pub fn new(game: &Game) -> Self {
        let mut own = Self::default();
        for controller in &game.definitions.controllers {
            let most = own.most.entry(ControllerId::of(&controller.name));
            let most = most.or_default();
            for attribute in controller.attribute_sets.iter().flat_map(|s| &s.attributes) {
                own.attributes.insert(attribute.name.clone());
                if let Some(bound) = attribute.max {
                    most.insert(attribute.name.clone(), bound);
                }
            }
        }
        own.tags = (game.documents.iter())
            .filter(|d| d.kind == Kind::GameplayTag)
            .filter_map(|d| d.value.as_map()?.get("tags")?.as_list())
            .flatten()
            .filter_map(|t| Some(t.as_map()?.get("tag")?.as_text()?.to_owned()))
            .collect();
        let abilities = game.definitions.abilities.iter();
        own.abilities = abilities.map(|a| a.name.clone()).collect();
        own
    }

    /// The numbers that a screen may name.
    pub fn numbers(&self) -> Vec<String> {
        let bounded: BTreeSet<_> = self.most.values().flat_map(BTreeMap::keys).collect();
        let most = bounded.into_iter().map(|a| format!("{OWN}/{a}/max"));
        let now = self.attributes.iter().map(|a| format!("{OWN}/{a}"));
        let abilities = self.abilities.iter();
        let abilities =
            abilities.flat_map(|a| ["cooldown", "cooled"].map(|n| format!("{OWN}/{a}/{n}")));
        now.chain(most).chain(abilities).collect()
    }

    /// The flags that a screen may name.
    pub fn flags(&self) -> Vec<String> {
        let tags = self.tags.iter().map(|tag| format!("{OWN}/{tag}"));
        let abilities = self.abilities.iter();
        let abilities = abilities.flat_map(|a| STATES.map(|s| format!("{OWN}/{a}/{s}")));
        std::iter::once(OWN.to_owned())
            .chain(tags)
            .chain(abilities)
            .collect()
    }

    /// Fills in what `entity` has now. `controller` is its configuration. What it lacks has no
    /// value, and its flags are off.
    pub fn show(
        &self,
        world: &World,
        entity: Entity,
        controller: ControllerId,
        values: &mut Values,
    ) {
        let Some(view) = kepler_ugas::view(world, entity) else {
            return;
        };
        values.set_flag(OWN, true);
        let most = self.most.get(&controller);
        for name in &self.attributes {
            let Some(now) = view.current(AttributeId::of(name)) else {
                continue;
            };
            values.set_number(&format!("{OWN}/{name}"), now);
            let most = match most.and_then(|most| most.get(name)) {
                Some(Bound::Value(most)) => Some(*most),
                Some(Bound::Attribute(other)) => view.current(*other),
                None => None,
            };
            if let Some(most) = most {
                values.set_number(&format!("{OWN}/{name}/max"), most);
            }
        }
        for tag in &self.tags {
            let has = view.all_tag_count(TagId::of(tag)) > 0;
            values.set_flag(&format!("{OWN}/{tag}"), has);
        }
        let now = Time::from_ticks(world.tick());
        for name in &self.abilities {
            let id = AbilityId::of(name);
            let grants = view.grants().iter().filter(|g| g.ability == id);
            let grants: Vec<&Grant> = grants.collect();
            if grants.is_empty() {
                continue;
            }
            let content = kepler_ugas::content_of(world);
            let Some(ability) = content.ability(id) else {
                continue;
            };
            let cooldown = Cooldown::of(world, &view, ability, now);
            let state = state(world, &view, &grants, ability, cooldown.is_on);
            values.set_flag(&format!("{OWN}/{name}/{state}"), true);
            if let Some((left, over)) = cooldown.time {
                values.set_number(&format!("{OWN}/{name}/cooldown"), left);
                values.set_number(&format!("{OWN}/{name}/cooled"), over);
            }
        }
    }
}

/// The cooldown of an ability, as the effects that the entity has tell it.
struct Cooldown {
    is_on: bool,
    /// How many seconds are left, and how much of it is over, from 0 to 1. `None` while nothing
    /// says when it ends.
    time: Option<(f64, f64)>,
}

impl Cooldown {
    fn of(world: &World, view: &View<'_>, ability: &AbilityDef, now: Time) -> Self {
        let content = kepler_ugas::content_of(world);
        let own = ability.cooldown.and_then(|id| content.effect(id));
        let tags: Vec<TagId> = (own.iter())
            .flat_map(|effect| {
                effect
                    .granted_tags
                    .iter()
                    .map(kepler_ugas::content::Tag::id)
            })
            .collect();
        if !tags.iter().any(|tag| view.all_tag_count(*tag) > 0) {
            return Self {
                is_on: false,
                time: Some((0.0, 1.0)),
            };
        }
        // Any effect that gives one of its tags keeps it on, and the last to end counts.
        let holds = view.effects().filter(|active| {
            content.effect(active.effect).is_some_and(|effect| {
                let mut given = effect.granted_tags.iter();
                given.any(|given| tags.iter().any(|tag| given.matches(*tag)))
            })
        });
        let mut time = None;
        for active in holds {
            let Some(end) = active.end else {
                return Self {
                    is_on: true,
                    time: None,
                };
            };
            let left = (end.seconds() - now.seconds()).max(0.0);
            let past = now.seconds() - active.start.seconds() + active.age.seconds();
            let all = past + left;
            let over = if all > 0.0 { past / all } else { 1.0 };
            if time.is_none_or(|(most, _)| left > most) {
                time = Some((left, over.clamp(0.0, 1.0)));
            }
        }
        Self { is_on: true, time }
    }
}

/// Which of [`STATES`] holds for all `grants` of the ability, by the checks of UGAS §8.3. The first
/// of these counts:
///
/// 1. `active`: one of them runs.
/// 2. `cooling`, then `blocked`: the cooldown and the tags are the same for each grant.
/// 3. `ready`: the entity can pay for one of them, at the level of that grant.
/// 4. `short`: it can pay for none.
fn state(
    world: &World,
    view: &View<'_>,
    grants: &[&Grant],
    ability: &AbilityDef,
    is_cooling: bool,
) -> &'static str {
    let content = kepler_ugas::content_of(world);
    let has = |tag: &TagId| view.all_tag_count(*tag) > 0;
    let running = |grant| view.grants().iter().find(move |g| g.handle == grant);
    let blocks = |other: &Grant| {
        content.ability(other.ability).is_some_and(|other| {
            let mut blocked = other.block_abilities_with.iter();
            blocked.any(|tag| ability.ability_tags.iter().any(|own| own.matches(*tag)))
        })
    };
    let can_pay = ability.cost.is_none_or(|effect| {
        let mut levels = grants.iter().map(|grant| grant.level);
        levels.any(|level| view.affordable(EffectSpec { effect, level }))
    });
    if grants.iter().any(|grant| view.is_active(grant.handle)) {
        "active"
    } else if is_cooling {
        "cooling"
    } else if !ability.required_tags.iter().all(has)
        || ability.blocked_tags.iter().any(has)
        || view.active().filter_map(running).any(blocks)
    {
        "blocked"
    } else if can_pay {
        "ready"
    } else {
        "short"
    }
}
