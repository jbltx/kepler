//! What is in a scene when it starts, as plain data. The game spawns it.

use crate::Document;
use crate::convert::{Converter, controller_cost};
use crate::fields::{Fields, Found};
use crate::value::clip;
use kepler_ugas::content::{AttributeSet, ControllerDef, Duration, EffectDef, Tag};
use kepler_ugas::{ControllerId, EffectId, TagId};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub name: String,
    /// Spawn them in this order: it decides between two targets that are equally near.
    pub placements: Vec<Placement>,
    /// In the order in which UGAS §17.4 wants them processed.
    pub regions: Vec<Region>,
    pub spawn_points: Vec<SpawnPoint>,
}

/// An entity with a controller.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    /// Names this entity in saves and playtests.
    pub instance: Option<String>,
    /// The name of its controller document, such as `Dummy`.
    pub controller: String,
    /// What to give to [`add_controller`](kepler_ugas::add_controller): that document's
    /// configuration, or a copy with the tags, the team and the Base Values of this placement.
    pub config: ControllerId,
    /// Its side, from the placement or else from the controller. `config` has it too.
    pub team: Option<String>,
    /// The local player who controls it.
    pub player: Option<u32>,
    /// Without one, it is nowhere, and nothing can find it.
    pub position: Option<[f64; 3]>,
    /// A quaternion x, y, z, w. Without one, it faces +Z.
    pub rotation: Option<[f64; 4]>,
}

/// An area that has effects on whoever is inside.
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    pub name: String,
    pub shape: Shape,
    pub origin: [f64; 3],
    /// Applied in this order to who enters, and removed from who leaves.
    pub effects: Vec<EffectId>,
    /// An effect that only grants the region's tags. It comes after the others. UGAS doesn't write it
    /// into saves (§14.2).
    pub tags: Option<EffectId>,
    /// Who is inside counts as an occupant only with each of these tags, or a tag below it (§17.4).
    pub require_tags: Vec<TagId>,
    /// Who is inside counts as an occupant only with none of these tags, nor a tag below one.
    pub exclude_tags: Vec<TagId>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Sphere {
        radius: f64,
    },
    /// Along the axes of the world.
    Box {
        half_extents: [f64; 3],
    },
}

/// A place where the game can spawn something later.
#[derive(Clone, Debug, PartialEq)]
pub struct SpawnPoint {
    pub name: String,
    pub position: [f64; 3],
    pub tags: Vec<String>,
}

pub(crate) fn convert(document: &Document, converter: &mut Converter) -> Scene {
    let mut fields = Fields::new(document);
    let name = fields.text("name").unwrap_or_default().to_owned();
    let mut instances = BTreeSet::new();
    let mut players = BTreeSet::new();
    let mut placements = Vec::new();
    for mut entry in fields.maps("placements") {
        let placement = placement(&name, &mut entry, converter);
        let found = &mut converter.found;
        if let Some(instance) = &placement.instance {
            unique(
                &mut instances,
                instance.clone(),
                &entry,
                "instanceId",
                found,
            );
        }
        if let Some(player) = placement.player {
            unique(&mut players, player, &entry, "playerIndex", found);
        }
        entry.finish(found);
        placements.push(placement);
    }
    let mut names = BTreeSet::new();
    let mut regions = Vec::new();
    for mut entry in fields.maps("regions") {
        let region = region(&name, &mut entry, converter);
        let found = &mut converter.found;
        unique(&mut names, region.name.clone(), &entry, "name", found);
        entry.finish(found);
        regions.push(region);
    }
    let mut spawn_points = Vec::new();
    for mut entry in fields.maps("spawnPoints") {
        spawn_points.push(SpawnPoint {
            name: entry.text("name").unwrap_or_default().to_owned(),
            position: entry.point("position").unwrap_or_default(),
            tags: entry.texts("tags").map(str::to_owned).collect(),
        });
        entry.finish(&mut converter.found);
    }
    fields.finish(&mut converter.found);
    Scene {
        name,
        placements,
        regions,
        spawn_points,
    }
}

/// Two entries of a scene can't have the same value here (UGAS §18.2 and §18.5).
fn unique<T: Ord + std::fmt::Display>(
    seen: &mut BTreeSet<T>,
    value: T,
    entry: &Fields,
    key: &str,
    found: &mut Found,
) {
    if seen.contains(&value) {
        let message = format!("`{value}` is in this scene twice: change one");
        entry.problem(found, key, "duplicate", message);
    }
    seen.insert(value);
}

/// The name of something that a scene stands for but doesn't name: the place where it is written.
fn generated(scene: &str, path: &str) -> String {
    format!("{scene}#{path}")
}

fn placement(scene: &str, entry: &mut Fields, converter: &mut Converter) -> Placement {
    let found = &mut converter.found;
    let controller = entry.text("controller").unwrap_or_default().to_owned();
    if entry.get("enabled").is_some() && !entry.is_true("enabled") {
        let message = "Kepler can't leave a placement for later yet: remove it".into();
        entry.problem(found, "enabled", "unsupported", message);
    }
    let own_team = entry.text("team").map(str::to_owned);
    let own_tags: Vec<Tag> = entry.texts("startupTags").map(Tag::new).collect();
    let overrides = entry.map("attributeOverrides");
    let mut placement = Placement {
        instance: entry.text("instanceId").map(str::to_owned),
        config: ControllerId::of(&controller),
        team: own_team.clone(),
        player: entry.whole("playerIndex", found),
        position: entry.point("position"),
        rotation: entry.numbers("rotation"),
        controller,
    };
    // Without it, there is a problem already.
    let Some(&(at, complete)) = converter.controllers.get(&placement.controller) else {
        return placement;
    };
    let base = &converter.definitions.controllers[at];
    let same = own_team.is_none() && own_tags.is_empty() && overrides.is_none();
    let cost = || {
        let team = base.team.as_ref().map_or(0, String::len);
        let config = || controller_cost(base) + scene.len() + entry.path().len();
        team + if same { 0 } else { config() }
    };
    if !found.pay(entry.document, entry.path(), cost) {
        return placement;
    }
    placement.team = own_team.or_else(|| base.team.clone());
    if same {
        return placement;
    }
    // UGAS §18.2: overrides are there before any effect, and the tags as long as the entity. Neither
    // is in a save. That is just what a configuration does, so this is one of its own.
    let mut config = ControllerDef {
        name: generated(scene, entry.path()),
        team: placement.team.clone(),
        ..base.clone()
    };
    config.owned_tags.extend(own_tags);
    if let Some(overrides) = overrides {
        override_bases(
            &mut config.attribute_sets,
            &overrides,
            &placement,
            complete,
            found,
        );
    }
    placement.config = ControllerId::of(&config.name);
    converter.definitions.controllers.push(config);
    placement
}

fn override_bases(
    sets: &mut [AttributeSet],
    overrides: &Fields,
    placement: &Placement,
    complete: bool,
    found: &mut Found,
) {
    for (name, value) in overrides.entries() {
        let mut attributes = sets.iter_mut().flat_map(|set| &mut set.attributes);
        match attributes.find(|attribute| attribute.name == name) {
            Some(attribute) => attribute.base = value.as_number().unwrap_or(attribute.base),
            // If nothing has it, or the set that may have it is gone, there is a problem already.
            None if !complete || found.has(overrides.document, &overrides.at(name)) => {}
            None => {
                let controller = clip(&placement.controller);
                let message = format!("the controller `{controller}` has no attribute `{name}`");
                overrides.problem(found, name, "reference", message);
            }
        }
    }
}

fn region(scene: &str, entry: &mut Fields, converter: &mut Converter) -> Region {
    let kind = entry.text("shape").unwrap_or_default();
    let shape = match kind {
        "Box" => Shape::Box {
            half_extents: entry.point("halfExtents").unwrap_or_default(),
        },
        _ => Shape::Sphere {
            radius: entry.number("radius").unwrap_or_default(),
        },
    };
    if kind == "Capsule" {
        let message = "Kepler can't use `Capsule` yet, only `Sphere` and `Box`".into();
        entry.problem(&mut converter.found, "shape", "unsupported", message);
    }
    let granted_tags: Vec<Tag> = entry.texts("grantedTags").map(Tag::new).collect();
    let at = entry.at("grantedTags");
    // The name of the scene is in the name of each of these effects.
    let cost = || scene.len() + at.len();
    let grants = !granted_tags.is_empty() && converter.found.pay(entry.document, &at, cost);
    let tags = grants.then(|| {
        let effect = EffectDef {
            name: generated(scene, &at),
            duration: Duration::Infinite,
            granted_tags,
            ..EffectDef::default()
        };
        let id = EffectId::of(&effect.name);
        converter.definitions.effects.push(effect);
        id
    });
    let (mut require_tags, mut exclude_tags) = (Vec::new(), Vec::new());
    if let Some(mut filter) = entry.map("filter") {
        require_tags = filter.texts("requireTags").map(TagId::of).collect();
        exclude_tags = filter.texts("excludeTags").map(TagId::of).collect();
        filter.finish(&mut converter.found);
    }
    Region {
        name: entry.text("name").unwrap_or_default().to_owned(),
        shape,
        origin: entry.point("origin").unwrap_or_default(),
        effects: entry.texts("appliedEffects").map(EffectId::of).collect(),
        tags,
        require_tags,
        exclude_tags,
    }
}
