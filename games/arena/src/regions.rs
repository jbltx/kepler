//! Who is in a region has its effects (UGAS §17.4).

use crate::game::{Rules, to_physics};
use kepler_ecs::{Entity, Resource, World};
use kepler_spatial::{RegionId, Regions};
use kepler_ugas::{Anchor, EffectSpec, Handle, apply_from_world, remove};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What each region applied to each entity that is inside, in the order it applied it. Leaving takes
/// back exactly these.
///
/// With `RunInMerge` or `RefreshDuration`, an application can answer with an effect that was there
/// already, from another region or an ability. Then leaving takes that one from all of them, also from
/// a region that the entity is still in. UGAS wants this (§9.6, §17.4 rule 1). So an effect that
/// regions or abilities share should keep `RunInParallel`, where each has its own.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Applied(BTreeMap<(RegionId, Entity), Vec<Handle>>);

impl Resource for Applied {
    const NAME: &str = "arena.applied";
}

impl Applied {
    pub fn to(&self, entity: Entity) -> Vec<Handle> {
        let own = self.0.iter().filter(|((_, e), _)| *e == entity);
        own.flat_map(|(_, handles)| handles).copied().collect()
    }

    /// The region that applied an effect of an entity, if one did.
    pub fn by(&self, entity: Entity, effect: Handle) -> Option<RegionId> {
        let mut own = self.0.iter().filter(|((_, e), _)| *e == entity);
        let ((region, _), _) = own.find(|(_, handles)| handles.contains(&effect))?;
        Some(*region)
    }
}

/// Finds who is inside each region. The position of an entity counts, not its size.
///
/// All entries come before all exits, so a tag that two regions grant isn't gone on the way from one
/// to the other. Both go region by region as in the scene, and in a region by the lowest entity. That
/// is the order of creation that UGAS wants, because nothing here takes the place of a dead entity.
pub(crate) fn update(world: &mut World) {
    let rules = Rules::of(world);
    let ids: Vec<RegionId> = world.part::<Regions>(Regions::NAME).ids().collect();
    for (id, effects) in ids.into_iter().zip(&rules.regions) {
        let crossings = {
            let mut regions = world.part_mut::<Regions>(Regions::NAME);
            let region = regions.get(id).expect("no region ever goes");
            let anchors = world.read::<Anchor>();
            let inside = anchors
                .iter()
                .filter(|(_, anchor)| region.contains(to_physics(anchor.position)))
                .map(|(entity, _)| entity)
                .collect();
            regions.visit(id, inside)
        };
        for (_, entity) in crossings.entered {
            // UGAS doesn't try again what fails here, not before the next entry.
            let applied = effects
                .iter()
                .filter_map(|effect| apply_from_world(world, entity, EffectSpec::new(*effect)).ok())
                .map(|application| application.handle)
                .collect::<Vec<_>>();
            let mut all = world.resource_mut::<Applied>();
            all.0.entry((id, entity)).or_default().extend(applied);
        }
    }

    let mut all = std::mem::take(&mut world.resource_mut::<Applied>().0);
    all.retain(|(id, entity), handles| {
        let is_inside = {
            let regions = world.part::<Regions>(Regions::NAME);
            regions.inside(*id).contains(entity)
        };
        if !is_inside {
            // A removal fails if the effect that waited for this one can't start. Then it changed
            // nothing, and the next tick tries again.
            handles.retain(|handle| remove(world, *entity, *handle).is_err());
        }
        is_inside || !handles.is_empty()
    });
    world.resource_mut::<Applied>().0 = all;
}
