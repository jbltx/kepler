//! What a game starts from: the documents, checked and ready to run.

use crate::game::{BODY, middle};
use crate::input::{self, Actions, problem};
use kepler_content::{Format, Kind, Load, Problem, Scene, check, load};
use kepler_math::{Transform, Vec3};
use kepler_spatial::Region;
use kepler_ugas::ControllerId;
use kepler_ugas::content::{Bound, Content, ControllerDef};
use std::fmt;
use std::sync::Arc;

macro_rules! documents {
    ($($name:literal),+ $(,)?) => {
        [$(($name, include_str!(concat!("../entities/", $name)))),+]
    };
}

/// The files in `entities/`, name and text, for where there is no folder to read, such as a browser.
pub const DOCUMENTS: [(&str, &str); 17] = documents![
    "arena_controllers.yaml",
    "arena_scene.yaml",
    "combat_stats_attribute_set.yaml",
    "damage_by_level_curve.yaml",
    "damage_effect.yaml",
    "fire_action.yaml",
    "fireball_ability.yaml",
    "fireball_cooldown_effect.yaml",
    "lava_burn_effect.yaml",
    "mana_cost_effect.yaml",
    "mouse_sensitivity_modifier.yaml",
    "onfoot_action_set.yaml",
    "onfoot_actions.yaml",
    "onfoot_pc_mapping.yaml",
    "spellcasting_attribute_set.yaml",
    "tag_registry.yaml",
    "vital_stats_attribute_set.yaml",
];

/// Everything that is wrong with the documents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused(pub Vec<Problem>);

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the documents can't be used:")?;
        self.0.iter().try_for_each(|p| write!(f, "\n{p}"))
    }
}

impl std::error::Error for Refused {}

/// Documents that arena can run. It never changes while a game runs, and each game can share it.
#[derive(Debug)]
pub struct Setup {
    pub(crate) content: Arc<Content>,
    pub(crate) scene: Scene,
    pub(crate) actions: Actions,
    /// Of `scene`, in the same order.
    pub(crate) regions: Vec<Region>,
    /// Which placement the player controls.
    pub(crate) player: usize,
    /// For each placement the largest Mana that it can have, if its documents have a number for it.
    pub(crate) most_mana: Vec<Option<f64>>,
    notes: Vec<Problem>,
}

impl Setup {
    /// Reads documents from memory, each with a name for messages. Texts in YAML, or in JSON if the
    /// name ends in `.json`.
    ///
    /// # Errors
    /// As [`new`](Self::new).
    pub fn from_texts(texts: &[(&str, &str)]) -> Result<Self, Refused> {
        let reports = texts
            .iter()
            .map(|(name, text)| check(name, text, Format::of(name).unwrap_or(Format::Yaml)));
        Self::new(load(reports.collect()))
    }

    /// Takes what [`kepler_content::load_folder`] read.
    ///
    /// # Errors
    /// If a document is wrong, or asks for something that arena can't do.
    pub fn new(loaded: Load) -> Result<Self, Refused> {
        let mut problems = loaded.problems;
        let mut notes = loaded.notes;
        let Some(game) = loaded.game else {
            return Err(Refused(problems));
        };
        let actions = input::read(&game, &mut problems, &mut notes);
        let Some(document) = input::only(&game, Kind::Scene, &mut problems) else {
            return Err(Refused(problems));
        };
        let scene = game.scenes[0].clone();

        for (i, placement) in scene.placements.iter().enumerate() {
            let place = placement
                .position
                .map(|feet| BODY.check_query(at(middle(feet))));
            if let Some(Err(why)) = place {
                let path = format!("/placements/{i}/position");
                problems.push(problem(document, &path, why.to_string()));
            }
        }
        let controlled = scene.placements.iter().enumerate();
        let controlled: Vec<_> = controlled
            .filter_map(|(i, p)| p.player.map(|player| (i, player)))
            .collect();
        let player = match controlled[..] {
            [(player, 0)] => player,
            _ => {
                let message = "arena has one player: give one placement `playerIndex: 0`".into();
                problems.push(problem(document, "/placements", message));
                0
            }
        };
        let regions: Vec<Region> = scene.regions.iter().map(region).collect();
        for (i, region) in regions.iter().enumerate() {
            if let Err(why) = region.shape.check_query(region.at) {
                let path = format!("/regions/{i}");
                problems.push(problem(document, &path, why.to_string()));
            }
        }
        if !problems.is_empty() {
            return Err(Refused(problems));
        }
        let placements = scene.placements.iter();
        let most_mana = placements
            .map(|p| most_mana(&game.definitions.controllers, p.config))
            .collect();
        let content = Content::new(game.definitions).expect("`load` checked it");
        Ok(Self {
            content: Arc::new(content),
            scene,
            actions,
            regions,
            player,
            most_mana,
            notes,
        })
    }

    /// What the documents say and the game doesn't do yet.
    #[must_use]
    pub fn notes(&self) -> &[Problem] {
        &self.notes
    }

    /// The scene, for example to draw its regions.
    #[must_use]
    pub fn scene(&self) -> &Scene {
        &self.scene
    }
}

fn most_mana(controllers: &[ControllerDef], config: ControllerId) -> Option<f64> {
    let mut controllers = controllers.iter();
    let controller = controllers.find(|c| ControllerId::of(&c.name) == config)?;
    let mut attributes = controller.attribute_sets.iter().flat_map(|s| &s.attributes);
    match attributes.find(|a| a.name == "Mana")?.max? {
        Bound::Value(most) => Some(most),
        Bound::Attribute(_) => None,
    }
}

fn at(position: Vec3) -> Transform {
    Transform {
        position,
        ..Transform::default()
    }
}

fn region(region: &kepler_content::Region) -> Region {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "physics has f32, and checks the range"
    )]
    let small = |number: f64| number as f32;
    let vector = |[x, y, z]: [f64; 3]| Vec3::new(small(x), small(y), small(z));
    Region {
        shape: match region.shape {
            kepler_content::Shape::Sphere { radius } => kepler_physics::Shape::Sphere {
                radius: small(radius),
            },
            kepler_content::Shape::Box { half_extents } => kepler_physics::Shape::Box {
                half: vector(half_extents),
            },
        },
        at: at(vector(region.origin)),
    }
}
