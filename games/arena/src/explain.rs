//! The state in words, for people and agents who look into a replay.

use crate::Arena;
use crate::regions::Applied;
use kepler_ecs::Entity;
use kepler_replay::why::{Explain, Source};
use kepler_replay::{Game, Place, Reading, Value, ugas};
use kepler_spatial::Regions;
use kepler_ugas::{Anchor, Handle};
use std::collections::BTreeMap;

impl Arena {
    /// Of everybody the attributes, the active effects, where the feet are, and the regions around it.
    pub(crate) fn readings(&self) -> BTreeMap<Place, Value> {
        let mut values = BTreeMap::new();
        for (name, entity) in self.names() {
            let mut readings = ugas::readings(self.world(), entity);
            if let Some(anchor) = self.world().read::<Anchor>().get(entity) {
                #[expect(clippy::cast_possible_truncation, reason = "it came from an f32")]
                let [x, y, z] = anchor.position.map(|x| x as f32);
                let position = Value::Text(format!("{x}, {y}, {z}"));
                readings.push((Reading::Other("position"), position));
            }
            let regions = Value::Text(self.regions_of(&name).join(", "));
            readings.push((Reading::Other("regions"), regions));
            for (what, value) in readings {
                let entity = name.clone();
                values.insert(Place::Of { entity, what }, value);
            }
        }
        values
    }
}

impl Explain for Arena {
    fn entity(&self, name: &str) -> Option<Entity> {
        self.entity(name)
    }

    fn name(&self, entity: Entity) -> Option<String> {
        let mut names = self.names();
        names.find(|(_, e)| *e == entity).map(|(name, _)| name)
    }

    fn source(&self, target: Entity, effect: Handle) -> Option<Source> {
        let region = self.world().resource::<Applied>().by(target, effect)?;
        let regions = self.world().part::<Regions>(Regions::NAME);
        let at = regions.ids().position(|id| id == region)?;
        Some(Source {
            kind: "region",
            name: self.setup().scene().regions[at].name.clone(),
        })
    }
}
