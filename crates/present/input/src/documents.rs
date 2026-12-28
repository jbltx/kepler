//! The input documents other than mappings: action sets, actions and modifiers (§11.1 to §11.6).

use crate::mapping::integer;
use kepler_content::{Document, Kind, Value};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// An `InputActionSet` document.
#[derive(Clone, Debug, PartialEq)]
pub struct ActionSet {
    pub name: String,
    pub actions: Vec<String>,
    /// When two active sets have the same input, the higher one wins.
    pub priority: i64,
    /// While it is active, the sets that aren't exclusive and have the same or a lower priority are
    /// off, as gameplay is under a menu.
    pub exclusive: bool,
    /// `metadata.displayName`, or the name.
    pub display_name: String,
}

/// The kind of value that an action gives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ValueType {
    #[default]
    Digital,
    Axis1D,
    Axis2D,
    Axis3D,
}

impl ValueType {
    /// How many numbers the value has.
    #[must_use]
    pub fn components(self) -> usize {
        match self {
            Self::Digital | Self::Axis1D => 1,
            Self::Axis2D => 2,
            Self::Axis3D => 3,
        }
    }
}

/// An `InputAction` document.
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub name: String,
    pub value_type: ValueType,
    /// An on binding hides its inputs from the bindings of other actions with a lower priority.
    pub consume_input: bool,
    /// `metadata.displayName`, or the name.
    pub display_name: String,
    /// `metadata.category`, such as `Movement`, for the groups of a menu.
    pub category: Option<String>,
}

impl Action {
    /// An action with the defaults of the schema, for a name that no document describes.
    #[must_use]
    pub fn named(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            value_type: ValueType::Digital,
            consume_input: true,
            display_name: name.to_owned(),
            category: None,
        }
    }
}

/// What a modifier does to a value (§11.6). The parameters that a player may change are the same
/// ones, see [`Controls::tune`](crate::Controls::tune).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all_fields = "camelCase")]
pub enum Modify {
    /// At or below `inner` the length is 0, at or above `outer` it is 1, and linear between.
    DeadZone {
        inner: f32,
        outer: f32,
        radial: bool,
    },
    /// Each component times its multiplier.
    Sensitivity {
        multiplier: [f32; 3],
    },
    /// `true` turns a component the other way.
    Invert {
        invert: [bool; 2],
    },
    Scale {
        scale: [f32; 3],
    },
    /// Component `i` of the output is component `order[i]` of the input.
    Swizzle {
        order: [usize; 3],
    },
    /// A vector longer than this gets this length.
    RadialScaling {
        max_radius: f32,
    },
    /// A vector that isn't zero gets length 1.
    Normalize,
    /// Each component is 1 at or above this, else 0, with its sign.
    TriggerThreshold {
        press: f32,
    },
    Clamp {
        min: f32,
        max: f32,
    },
    /// Each component is `sign · |x|^exponent`.
    Exponential {
        exponent: f32,
    },
    /// Each component is `sign · (3x² − 2x³)` of its size: slow at both ends.
    SCurve,
    /// A modifier that this crate doesn't run, such as `Custom`. The value goes through.
    Unsupported,
}

/// An `InputModifier` document.
#[derive(Clone, Debug, PartialEq)]
pub struct Modifier {
    pub name: String,
    pub modify: Modify,
    /// Whether the player may tune it in the settings.
    pub user_configurable: bool,
    /// `metadata.displayName`, or the name.
    pub display_name: String,
}

/// The input documents of a game, read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Documents {
    pub sets: Vec<ActionSet>,
    pub actions: BTreeMap<String, Action>,
    pub mappings: Vec<crate::Mapping>,
    pub modifiers: BTreeMap<String, Modifier>,
}

impl Documents {
    /// The input documents among these, in their order. One that can't be read is left out:
    /// `kepler-content` checked them already.
    #[must_use]
    pub fn read(documents: &[Document]) -> Self {
        let mut read = Self::default();
        for document in documents {
            let value = &document.value;
            match document.kind {
                Kind::InputActionSet => read.sets.extend(ActionSet::from_value(value)),
                Kind::InputAction => {
                    if let Some(action) = Action::from_value(value) {
                        read.actions.insert(action.name.clone(), action);
                    }
                }
                Kind::InputMapping => read.mappings.extend(crate::Mapping::from_value(value)),
                Kind::InputModifier => {
                    if let Some(modifier) = Modifier::from_value(value) {
                        read.modifiers.insert(modifier.name.clone(), modifier);
                    }
                }
                _ => {}
            }
        }
        read
    }
}

fn display_name(map: &kepler_content::Map, name: &str) -> String {
    let metadata = map.get("metadata").and_then(Value::as_map);
    let shown = metadata.and_then(|m| m.get("displayName")?.as_text());
    shown.unwrap_or(name).to_owned()
}

impl ActionSet {
    /// Reads an `InputActionSet` document. `None` if it isn't one.
    #[must_use]
    pub fn from_value(value: &Value) -> Option<Self> {
        let map = value.as_map()?;
        let name = map.get("name")?.as_text()?.to_owned();
        let actions = map.get("actions")?.as_list()?.iter();
        let actions = actions.map(|a| a.as_text().map(str::to_owned));
        Some(Self {
            actions: actions.collect::<Option<_>>()?,
            priority: map.get("priority").map_or(Some(0), integer)?,
            exclusive: map.get("exclusive") == Some(&Value::Bool(true)),
            display_name: display_name(map, &name),
            name,
        })
    }
}

impl Action {
    /// Reads an `InputAction` document. `None` if it isn't one.
    #[must_use]
    pub fn from_value(value: &Value) -> Option<Self> {
        let map = value.as_map()?;
        let name = map.get("name")?.as_text()?.to_owned();
        let value_type = match map.get("valueType")?.as_text()? {
            "Digital" => ValueType::Digital,
            "Axis1D" => ValueType::Axis1D,
            "Axis2D" => ValueType::Axis2D,
            "Axis3D" => ValueType::Axis3D,
            _ => return None,
        };
        let metadata = map.get("metadata").and_then(Value::as_map);
        let category = metadata.and_then(|m| m.get("category")?.as_text());
        Some(Self {
            value_type,
            consume_input: map.get("consumeInput") != Some(&Value::Bool(false)),
            display_name: display_name(map, &name),
            category: category.map(str::to_owned),
            name,
        })
    }
}

impl Modifier {
    /// Reads an `InputModifier` document. `None` if it isn't one.
    #[must_use]
    pub fn from_value(value: &Value) -> Option<Self> {
        let map = value.as_map()?;
        let name = map.get("name")?.as_text()?.to_owned();
        let params = map.get("params").and_then(Value::as_map);
        #[expect(clippy::cast_possible_truncation, reason = "inputs are f32")]
        let number = |key: &str, default: f32| {
            let value = params.and_then(|p| p.get(key)?.as_number());
            value.map_or(default, |v| v as f32)
        };
        let flag = |key: &str| params.and_then(|p| p.get(key)) == Some(&Value::Bool(true));
        let text = |key: &str| params.and_then(|p| p.get(key)?.as_text());
        let modify = match map.get("type")?.as_text()? {
            "DeadZone" => Modify::DeadZone {
                inner: number("innerThreshold", 0.0),
                outer: number("outerThreshold", 1.0),
                radial: text("deadZoneShape") == Some("Radial"),
            },
            "Sensitivity" => {
                let all = number("multiplier", 1.0);
                let multiplier =
                    ["multiplierX", "multiplierY", "multiplierZ"].map(|k| number(k, all));
                Modify::Sensitivity { multiplier }
            }
            "AxisInvert" => Modify::Invert {
                invert: [flag("invertX"), flag("invertY")],
            },
            "AxisScale" => Modify::Scale {
                scale: ["scaleX", "scaleY", "scaleZ"].map(|k| number(k, 1.0)),
            },
            "AxisSwizzle" => {
                let letters = text("swizzleOrder").unwrap_or("XYZ");
                let mut order = [0, 1, 2];
                for (i, letter) in letters.bytes().take(3).enumerate() {
                    order[i] = usize::from(letter.saturating_sub(b'X')).min(2);
                }
                Modify::Swizzle { order }
            }
            "RadialScaling" => Modify::RadialScaling {
                max_radius: number("maxRadius", 1.0),
            },
            "Normalize" => Modify::Normalize,
            "TriggerThreshold" => Modify::TriggerThreshold {
                press: number("pressThreshold", 0.5),
            },
            "Clamp" => Modify::Clamp {
                min: number("min", -1.0),
                max: number("max", 1.0),
            },
            "ResponseCurve" => match text("curveType") {
                Some("Exponential") => Modify::Exponential {
                    exponent: number("exponent", 1.0),
                },
                Some("SCurve") => Modify::SCurve,
                Some("Linear") | None => Modify::Scale { scale: [1.0; 3] },
                Some(_) => Modify::Unsupported,
            },
            _ => Modify::Unsupported,
        };
        Some(Self {
            modify,
            user_configurable: map.get("userConfigurable") == Some(&Value::Bool(true)),
            display_name: display_name(map, &name),
            name,
        })
    }
}

impl Modify {
    /// The value after this modifier. `n` components of `value` are used.
    #[must_use]
    pub fn apply(&self, mut value: [f32; 3], n: usize) -> [f32; 3] {
        let n = n.clamp(1, 3);
        let length = |v: &[f32; 3]| v[..n].iter().map(|x| x * x).sum::<f32>().sqrt();
        let each = |value: &mut [f32; 3], f: &dyn Fn(usize, f32) -> f32| {
            for (i, x) in value[..n].iter_mut().enumerate() {
                *x = f(i, *x);
            }
        };
        match *self {
            Self::DeadZone {
                inner,
                outer,
                radial,
            } => {
                let rescale = |size: f32| {
                    if size <= inner {
                        0.0
                    } else if size >= outer {
                        1.0
                    } else {
                        (size - inner) / (outer - inner)
                    }
                };
                if radial {
                    let size = length(&value);
                    let scale = if size > 0.0 {
                        rescale(size) / size
                    } else {
                        0.0
                    };
                    each(&mut value, &|_, x| x * scale);
                } else {
                    each(&mut value, &|_, x| x.signum() * rescale(x.abs()));
                }
            }
            Self::Sensitivity { multiplier: m } => each(&mut value, &|i, x| x * m[i]),
            Self::Invert { invert } => {
                each(&mut value, &|i, x| {
                    if invert.get(i) == Some(&true) { -x } else { x }
                });
            }
            Self::Scale { scale } => each(&mut value, &|i, x| x * scale[i]),
            Self::Swizzle { order } => {
                let from = value;
                each(&mut value, &|i, _| from[order[i].min(n - 1)]);
            }
            Self::RadialScaling { max_radius } => {
                let size = length(&value);
                if size > max_radius && size > 0.0 {
                    each(&mut value, &|_, x| x * max_radius / size);
                }
            }
            Self::Normalize => {
                let size = length(&value);
                if size > 0.0 {
                    each(&mut value, &|_, x| x / size);
                }
            }
            Self::TriggerThreshold { press } => {
                each(&mut value, &|_, x| {
                    if x.abs() >= press { x.signum() } else { 0.0 }
                });
            }
            Self::Clamp { min, max } => each(&mut value, &|_, x| x.max(min).min(max)),
            Self::Exponential { exponent } => {
                each(&mut value, &|_, x| x.signum() * x.abs().powf(exponent));
            }
            Self::SCurve => {
                each(&mut value, &|_, x| {
                    let a = x.abs().min(1.0);
                    x.signum() * a * a * (3.0 - 2.0 * a)
                });
            }
            Self::Unsupported => {}
        }
        // Zero has no sign: -0.0 would compare equal but print and hash otherwise.
        each(&mut value, &|_, x| if x == 0.0 { 0.0 } else { x });
        value
    }

    /// Whether a player may set these values: the same kind, and numbers in the ranges of the
    /// schema.
    #[must_use]
    pub fn fits(&self, kind: &Self) -> bool {
        let fine = |x: f32| x.is_finite();
        let unit = |x: f32| (0.0..=1.0).contains(&x);
        match (self, kind) {
            (Self::DeadZone { inner, outer, .. }, Self::DeadZone { .. }) => {
                unit(*inner) && unit(*outer) && inner < outer
            }
            (Self::Sensitivity { multiplier }, Self::Sensitivity { .. }) => {
                multiplier.iter().all(|m| fine(*m))
            }
            (Self::Invert { .. }, Self::Invert { .. }) => true,
            (Self::Scale { scale }, Self::Scale { .. }) => scale.iter().all(|s| fine(*s)),
            (Self::RadialScaling { max_radius }, Self::RadialScaling { .. }) => {
                fine(*max_radius) && *max_radius > 0.0
            }
            (Self::TriggerThreshold { press }, Self::TriggerThreshold { .. }) => unit(*press),
            (Self::Clamp { min, max }, Self::Clamp { .. }) => {
                fine(*min) && fine(*max) && min <= max
            }
            (Self::Exponential { exponent }, Self::Exponential { .. }) => {
                fine(*exponent) && *exponent > 0.0
            }
            (Self::Swizzle { order }, Self::Swizzle { .. }) => order.iter().all(|i| *i < 3),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6)
    }

    #[test]
    fn each_modifier_gives_its_numbers() {
        let axial = Modify::DeadZone {
            inner: 0.2,
            outer: 0.8,
            radial: false,
        };
        let radial = Modify::DeadZone {
            inner: 0.2,
            outer: 0.8,
            radial: true,
        };
        for (modify, n, from, to) in [
            (axial, 2, [0.1, -0.5, 0.0], [0.0, -0.5, 0.0]),
            (axial, 2, [0.9, 0.8, 0.0], [1.0, 1.0, 0.0]),
            // Length 0.5 becomes 0.5 along the same way.
            (radial, 2, [0.3, 0.4, 0.0], [0.3, 0.4, 0.0]),
            (radial, 2, [0.6, 0.8, 0.0], [0.6, 0.8, 0.0]),
            (radial, 2, [0.12, 0.16, 0.0], [0.0, 0.0, 0.0]),
            (radial, 2, [0.42, 0.56, 0.0], [0.5, 2.0 / 3.0, 0.0]),
            (radial, 2, [0.48, 0.64, 0.0], [0.6, 0.8, 0.0]),
            (
                Modify::Sensitivity {
                    multiplier: [2.0, 0.5, 3.0],
                },
                3,
                [1.0, 1.0, 1.0],
                [2.0, 0.5, 3.0],
            ),
            // Only the components of the value change.
            (
                Modify::Sensitivity {
                    multiplier: [2.0, 2.0, 2.0],
                },
                1,
                [1.0, 1.0, 1.0],
                [2.0, 1.0, 1.0],
            ),
            (
                Modify::Invert {
                    invert: [false, true],
                },
                2,
                [0.5, 0.5, 0.0],
                [0.5, -0.5, 0.0],
            ),
            (
                Modify::Scale {
                    scale: [3.0, 1.0, 1.0],
                },
                2,
                [0.5, 0.5, 0.0],
                [1.5, 0.5, 0.0],
            ),
            (
                Modify::Swizzle { order: [1, 0, 2] },
                2,
                [0.25, 0.75, 0.0],
                [0.75, 0.25, 0.0],
            ),
            (
                Modify::RadialScaling { max_radius: 1.0 },
                2,
                [3.0, 4.0, 0.0],
                [0.6, 0.8, 0.0],
            ),
            (
                Modify::RadialScaling { max_radius: 1.0 },
                2,
                [0.3, 0.4, 0.0],
                [0.3, 0.4, 0.0],
            ),
            (Modify::Normalize, 2, [0.3, 0.4, 0.0], [0.6, 0.8, 0.0]),
            (Modify::Normalize, 2, [0.0; 3], [0.0; 3]),
            (
                Modify::TriggerThreshold { press: 0.5 },
                1,
                [-0.6, 0.0, 0.0],
                [-1.0, 0.0, 0.0],
            ),
            (
                Modify::TriggerThreshold { press: 0.5 },
                1,
                [0.49, 0.0, 0.0],
                [0.0; 3],
            ),
            (
                Modify::Clamp {
                    min: -0.5,
                    max: 0.25,
                },
                2,
                [1.0, -1.0, 0.0],
                [0.25, -0.5, 0.0],
            ),
            (
                Modify::Exponential { exponent: 2.0 },
                2,
                [0.5, -0.5, 0.0],
                [0.25, -0.25, 0.0],
            ),
            (Modify::SCurve, 1, [0.5, 0.0, 0.0], [0.5, 0.0, 0.0]),
            (Modify::SCurve, 1, [-0.25, 0.0, 0.0], [-0.15625, 0.0, 0.0]),
            (Modify::Unsupported, 2, [0.1, 0.2, 0.0], [0.1, 0.2, 0.0]),
        ] {
            let got = modify.apply(from, n);
            assert!(
                close(got, to),
                "{modify:?} of {from:?} is {got:?}, not {to:?}"
            );
        }
    }

    #[test]
    fn a_player_may_only_set_values_in_range() {
        let zone = |inner, outer| Modify::DeadZone {
            inner,
            outer,
            radial: true,
        };
        let kind = zone(0.1, 0.9);
        assert!(zone(0.0, 1.0).fits(&kind));
        assert!(!zone(0.5, 0.5).fits(&kind));
        assert!(!zone(-0.1, 0.5).fits(&kind));
        assert!(!zone(0.1, 1.1).fits(&kind));
        let fast = Modify::Sensitivity {
            multiplier: [f32::INFINITY, 1.0, 1.0],
        };
        assert!(!fast.fits(&Modify::Sensitivity {
            multiplier: [1.0; 3]
        }));
        assert!(
            !Modify::Normalize.fits(&Modify::Normalize),
            "nothing to set"
        );
        let press = Modify::TriggerThreshold { press: 1.5 };
        assert!(!press.fits(&Modify::TriggerThreshold { press: 0.5 }));
    }

    #[test]
    fn a_modifier_document_gives_its_parameters() {
        let text = "
name: Look
type: Sensitivity
params: { multiplier: 2.0, multiplierY: 0.5 }
userConfigurable: true
metadata: { displayName: Look speed }
";
        let report = kepler_content::check_as(
            Kind::InputModifier,
            "m.yaml",
            text,
            kepler_content::Format::Yaml,
        );
        let modifier = Modifier::from_value(&report.documents[0].value).unwrap();
        assert_eq!(
            modifier.modify,
            Modify::Sensitivity {
                multiplier: [2.0, 0.5, 2.0]
            }
        );
        assert!(modifier.user_configurable);
        assert_eq!(modifier.display_name, "Look speed");
        let swizzle = "name: S\ntype: AxisSwizzle\nparams: { swizzleOrder: YX }\n";
        let report = kepler_content::check_as(
            Kind::InputModifier,
            "m.yaml",
            swizzle,
            kepler_content::Format::Yaml,
        );
        let modifier = Modifier::from_value(&report.documents[0].value).unwrap();
        assert_eq!(modifier.modify, Modify::Swizzle { order: [1, 0, 2] });
        assert!(!modifier.user_configurable);
    }
}
