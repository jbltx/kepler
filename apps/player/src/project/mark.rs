//! What a project shows with an entity besides its figure, such as a screen over it or a model under
//! it: the marks of the figure map.

use super::{ProjectShow, facts::Facts};
use crate::figure::Posed;
use crate::show::Seen;
use kepler_content::{Files, Placement};
use kepler_ecs::Entity;
use kepler_math::{Quat, Transform, Vec3};
use kepler_project::{Drawn, Mark, Shows};
use kepler_render::{Material, Thing};
use kepler_replay::Game as _;
use kepler_runtime::Runtime;
use kepler_ugas::{TagId, View};
use kepler_ui::{Edges, Occlusion, Screen, Tag};
use std::collections::BTreeMap;
use std::path::Path;

/// The screen of a mark, with what it reads of its entity.
pub(super) struct Over {
    screen: Screen,
    facts: Facts,
}

/// Wider than this, in pixels of the document, a text of such a screen wraps.
const WRAP: f32 = 320.0;
/// How opaque the screen is while something stands in front of it.
const BEHIND: f32 = 0.35;

impl ProjectShow {
    /// Reads the screens of the project's marks, in `folder` of `files`.
    ///
    /// # Errors
    /// All that is wrong with them.
    pub fn with_marks(mut self, files: &dyn Files, folder: &Path) -> Result<Self, String> {
        let mut overs = vec![];
        for mark in &self.project.marks {
            let Shows::Screen(path) = &mark.shows else {
                overs.push(None);
                continue;
            };
            let text = super::screen_text(files, folder, path)?;
            let screen = self.screens(&[(&path.to_string_lossy(), &text)])?.remove(0);
            let facts = self.facts.only(&screen.names());
            overs.push(Some(Over { screen, facts }));
        }
        self.overs = overs;
        Ok(self)
    }

    /// Adds its marks to each entity of `seen`. What nothing draws has none.
    pub(super) fn mark(&self, runtime: &Runtime, seen: &mut Vec<Seen>) {
        if self.project.marks.is_empty() {
            return;
        }
        let drawn: BTreeMap<Entity, usize> = (seen.iter().enumerate())
            .filter(|(_, one)| one.key.1 == 0)
            .map(|(i, one)| (one.key.0, i))
            .collect();
        let world = runtime.world();
        let common = self.common_values(runtime);
        let placements = (self.project.game.scenes.iter()).flat_map(|scene| &scene.placements);
        for (placement, &entity) in placements.zip(runtime.placements()) {
            let Some(&one) = drawn.get(&entity) else {
                continue;
            };
            let view = kepler_ugas::view(world, entity);
            for (i, mark) in self.project.marks.iter().enumerate() {
                if !goes_with(mark, placement, view.as_ref()) {
                    continue;
                }
                let [x, y, z] = mark.offset;
                let offset = Vec3::new(x, y, z);
                if let Some(Some(over)) = self.overs.get(i) {
                    let mut values = common.clone();
                    over.facts.show(world, entity, placement, &mut values);
                    seen[one]
                        .tags
                        .extend(over.screen.show(&values).map(|shown| Tag {
                            at: offset,
                            lift: 0.0,
                            wrap: WRAP,
                            shown,
                            edges: Edges::Hide,
                            occlusion: Occlusion::Fade(BEHIND),
                        }));
                }
                let models = self.models.as_ref().and_then(|models| models.marks.get(i));
                if let (Some(Some(character)), Shows::Model { scale, .. }) = (models, &mark.shows) {
                    let at = Transform {
                        position: seen[one].thing.at.position,
                        rotation: Quat::IDENTITY,
                    };
                    // Part 0 is the entity itself.
                    let part = u16::try_from(i + 1).unwrap_or(u16::MAX);
                    let mut model = Seen::thing(entity, part, unseen(at));
                    let tick = world.tick();
                    model.figure = Some(Posed::resting(character.clone(), *scale, offset, tick));
                    seen.push(model);
                }
            }
        }
    }
}

fn goes_with(mark: &Mark, placement: &Placement, view: Option<&View<'_>>) -> bool {
    match &mark.with {
        Drawn::Instance(name) => placement.instance.as_ref() == Some(name),
        Drawn::Controller(name) => placement.controller == *name,
        Drawn::Tag(tag) => view.is_some_and(|view| view.all_tag_count(TagId::of(tag)) > 0),
        Drawn::Region(_) => false,
    }
}

/// The place of a model, whose shape isn't drawn.
fn unseen(at: Transform) -> Thing {
    Thing {
        shape: kepler_render::Shape::Sphere { radius: 0.0 },
        at,
        color: [255; 3],
        squares: false,
        material: Material::PLAIN,
        glow: 0.0,
    }
}
