//! The look of a project's regions: a model of the figure map, stretched over the region.

use crate::figure::Posed;
use crate::presented::Models;
use crate::show::Seen;
use kepler_anim::{Animator, Ik};
use kepler_content::Shape;
use kepler_ecs::Entity;
use kepler_math::{Quat, Transform, Vec3};
use kepler_project::{Drawn, Project};
use kepler_render::{Material, Thing};

/// Each region that a figure draws, in the clip of the rest state.
pub fn seen(project: &Project, models: &Models, tick: u64) -> Vec<Seen> {
    let regions = project.game.scenes.iter().flat_map(|scene| &scene.regions);
    let mut seen = vec![];
    for (i, region) in (0..).zip(regions) {
        let draws = |draws: &Drawn| matches!(draws, Drawn::Region(name) if *name == region.name);
        let figures = project.figures.iter().zip(&models.characters);
        let Some((figure, character)) = figures.into_iter().find(|(f, _)| draws(&f.draws)) else {
            continue;
        };
        let half = match region.shape {
            Shape::Sphere { radius } => [radius; 3],
            Shape::Box { half_extents } => half_extents,
        };
        let rest = character.clips.states().rest();
        let mut animator = Animator::new(rest, 0);
        animator.update(rest, tick);
        let thing = Thing {
            shape: kepler_render::Shape::Box { half: vector(half) },
            at: Transform {
                position: vector(region.origin),
                rotation: Quat::IDENTITY,
            },
            color: [255; 3],
            squares: false,
            material: Material::PLAIN,
            glow: 0.0,
        };
        // A region is no entity, but what is seen has a key of one. No living entity has the
        // generation 0, which is in the upper half of these bits.
        let mut one = Seen::thing(Entity::from_bits(i), 0, thing);
        one.figure = Some(Posed {
            character: character.clone(),
            animator,
            tick,
            scale: figure.scale,
            stretch: vector(half),
            offset: vector(figure.offset.map(f64::from)),
            ik: Ik::default(),
        });
        seen.push(one);
    }
    seen
}

fn vector([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(super::small(x), super::small(y), super::small(z))
}
