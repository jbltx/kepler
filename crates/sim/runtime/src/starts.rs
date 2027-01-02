//! The components that placements start with, from the project's `starts`.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use kepler_ecs::{Entity, World};
use kepler_project::{PROJECT_FILE, Project, Start};
use kepler_script::{Table, Values};
use xxhash_rust::xxh3::xxh3_64;

use crate::{Error, write_text};

fn refused(start: &Start, why: &str) -> Error {
    Error::Start(format!(
        "{PROJECT_FILE}: starts: scene {}, placement {}: {why}",
        start.scene, start.placement
    ))
}

/// What each entity starts with. `entities` holds the entity of each placement, in the order of the
/// scenes and their placements.
///
/// The loader checks the placements and the numbers too, but a caller may make a project itself.
pub(crate) fn resolve<'a>(
    project: &'a Project,
    entities: &[Entity],
) -> Result<BTreeMap<Entity, &'a Start>, Error> {
    let placed: BTreeMap<(&str, &str), Entity> = project
        .game
        .scenes
        .iter()
        .flat_map(|scene| scene.placements.iter().map(move |p| (scene, p)))
        .zip(entities)
        .filter_map(|((scene, p), entity)| {
            Some(((scene.name.as_str(), p.instance.as_deref()?), *entity))
        })
        .collect();
    let mut starts = BTreeMap::new();
    for start in &project.starts {
        let Some(entity) = placed.get(&(start.scene.as_str(), start.placement.as_str())) else {
            return Err(refused(start, "there is no such placement"));
        };
        let Entry::Vacant(free) = starts.entry(*entity) else {
            return Err(refused(start, "has its components already"));
        };
        if let Some(name) = start
            .components
            .iter()
            .find(|(_, numbers)| !numbers.iter().all(|n| n.is_finite()))
            .map(|(name, _)| name)
        {
            let why = format!("{name} holds a number that isn't finite");
            return Err(refused(start, &why));
        }
        free.insert(start);
    }
    Ok(starts)
}

/// Writes the components. The world has the parts of the blocks' systems by now.
pub(crate) fn write(starts: &BTreeMap<Entity, &Start>, world: &mut World) -> Result<(), Error> {
    for (entity, start) in starts {
        for (name, numbers) in &start.components {
            if world.has_part::<Values>(name) {
                let why = format!("{name} is a resource of a block, not a component");
                return Err(refused(start, &why));
            }
            if !world.has_part::<Table>(name) {
                let why = format!("no system of a block declares a component {name}");
                return Err(refused(start, &why));
            }
            let numbers = numbers.iter().copied().map(plain).collect();
            world.part_mut::<Table>(name).insert(*entity, numbers);
        }
    }
    Ok(())
}

/// Turns -0 into 0, which is equal to it: [`hash`] holds the bits that the world gets.
fn plain(number: f64) -> f64 {
    number + 0.0
}

/// `content` with what each entity starts with: it changes the world as much as a document does.
/// Without any, `content` as it is.
pub(crate) fn hash(content: u64, starts: &BTreeMap<Entity, &Start>) -> u64 {
    if starts.values().all(|start| start.components.is_empty()) {
        return content;
    }
    let mut bytes = content.to_le_bytes().to_vec();
    write_text("starts", &mut bytes);
    for (entity, start) in starts {
        for (name, numbers) in &start.components {
            bytes.extend(entity.to_bits().to_le_bytes());
            write_text(name, &mut bytes);
            bytes.extend((numbers.len() as u64).to_le_bytes());
            for number in numbers {
                bytes.extend(plain(*number).to_bits().to_le_bytes());
            }
        }
    }
    xxh3_64(&bytes)
}
