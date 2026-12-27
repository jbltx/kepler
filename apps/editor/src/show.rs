//! What the editor needs from a game to show it. It only reads.

use kepler_ecs::{Component, Entity, World};
use kepler_math::Vec3;
use kepler_render::Thing;
use kepler_replay::Game;
use serde::Serialize;
use serde_json::Value;

pub trait Show: Game {
    /// Everything that can be seen now, always in the same order.
    fn things(&self) -> Vec<(Entity, Thing)>;

    /// What can be seen and is no entity, such as a floor. Nobody can select it.
    fn scenery(&self) -> Vec<Thing> {
        vec![]
    }

    /// What people call an entity, if it has a name.
    fn name(&self, _entity: Entity) -> Option<String> {
        None
    }

    /// The components of an entity. Empty if it isn't alive.
    fn inspect(&self, entity: Entity) -> Vec<Section>;

    /// The first thing on the way from a point.
    fn pick(&self, from: Vec3, way: Vec3) -> Option<Entity>;
}

/// A component and its values.
#[derive(Debug, PartialEq)]
pub struct Section {
    pub name: &'static str,
    /// The path to each value, such as `at.position.x`, and the value.
    pub rows: Vec<(String, String)>,
}

impl Section {
    pub fn new(name: &'static str, value: &impl Serialize) -> Self {
        let mut rows = vec![];
        match serde_json::to_value(value) {
            Ok(value) => flatten(String::new(), &value, &mut rows),
            Err(e) => rows.push((String::new(), format!("can't be shown: {e}"))),
        }
        Self { name, rows }
    }

    /// Nothing if the entity doesn't have this component.
    pub fn component<T: Component>(world: &World, entity: Entity) -> Option<Self> {
        world
            .read::<T>()
            .get(entity)
            .map(|value| Self::new(T::NAME, value))
    }
}

fn flatten(path: String, value: &Value, rows: &mut Vec<(String, String)>) {
    let inside = |name: &str| {
        if path.is_empty() {
            name.to_owned()
        } else {
            format!("{path}.{name}")
        }
    };
    match value {
        Value::Object(parts) if !parts.is_empty() => {
            for (name, part) in parts {
                flatten(inside(name), part, rows);
            }
        }
        Value::Array(parts) if !parts.is_empty() => {
            for (i, part) in parts.iter().enumerate() {
                flatten(inside(&i.to_string()), part, rows);
            }
        }
        Value::Number(n) => rows.push((path, number(n))),
        Value::String(s) => rows.push((path, s.clone())),
        other => rows.push((path, other.to_string())),
    }
}

/// JSON makes an `f64` of an `f32`, and 0.1 would show as 0.10000000149011612.
#[allow(clippy::cast_possible_truncation)] // It compares what that changed.
fn number(n: &serde_json::Number) -> String {
    match n.as_f64() {
        Some(wide) if n.is_f64() && f64::from(wide as f32).to_bits() == wide.to_bits() => {
            (wide as f32).to_string()
        }
        _ => n.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize)]
    enum Kind {
        Plain,
        Round { radius: f32 },
    }

    #[derive(Serialize)]
    struct Everything {
        at: Vec3,
        exact: f64,
        count: u64,
        list: Vec<Kind>,
        none: Option<u8>,
        empty: Vec<u8>,
    }

    #[test]
    fn each_value_has_a_path_and_its_shortest_exact_form() {
        let value = Everything {
            at: Vec3::new(0.1, -2.0, 1.0e-7),
            exact: 0.1,
            count: u64::MAX,
            list: vec![Kind::Plain, Kind::Round { radius: 0.3 }],
            none: None,
            empty: vec![],
        };
        let section = Section::new("test", &value);
        let mut rows: Vec<_> = section
            .rows
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        rows.sort_unstable();
        let want = [
            ("at.x", "0.1"),
            ("at.y", "-2"),
            ("at.z", "0.0000001"),
            ("count", "18446744073709551615"),
            ("empty", "[]"),
            ("exact", "0.1"),
            ("list.0", "Plain"),
            ("list.1.Round.radius", "0.3"),
            ("none", "null"),
        ];
        assert_eq!(rows, want);
    }
}
