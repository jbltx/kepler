use crate::{Device, DeviceInput};
use kepler_content::Value;

/// An `InputMapping` document, with what remapping needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Mapping {
    pub action_set: String,
    /// `None` applies on every platform.
    pub platform: Option<String>,
    pub bindings: Vec<Binding>,
}

/// One binding of a mapping.
#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub action: String,
    pub inputs: Inputs,
    /// `false` keeps the binding as authored: a remap never matches it.
    pub is_rebindable: bool,
    /// The bindings of an action with the highest priority give its value, and an on binding hides
    /// its inputs from those of other actions with a lower one (§11.2, §11.10).
    pub priority: i64,
    /// The names of `InputModifier` documents, in the order they apply.
    pub modifiers: Vec<String>,
}

/// The slots of a binding.
#[derive(Clone, Debug, PartialEq)]
pub enum Inputs {
    /// `inputs`: a chord, or the components of an axis.
    List(Vec<DeviceInput>),
    /// `compositeInputs`, such as `up` for `Key.W`, in the order of the schema.
    Composite(Vec<(Side, DeviceInput)>),
}

/// A side of a composite (§11.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Side {
    Up,
    Down,
    Left,
    Right,
    Forward,
    Backward,
}

impl Side {
    pub const ALL: [Self; 6] = [
        Self::Up,
        Self::Down,
        Self::Left,
        Self::Right,
        Self::Forward,
        Self::Backward,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
            Self::Forward => "forward",
            Self::Backward => "backward",
        }
    }
}

impl Inputs {
    /// The inputs of the slots, in order.
    pub fn iter(&self) -> impl Iterator<Item = &DeviceInput> {
        let (list, composite) = match self {
            Self::List(list) => (Some(list), None),
            Self::Composite(sides) => (None, Some(sides)),
        };
        let list = list.into_iter().flatten();
        list.chain(composite.into_iter().flatten().map(|(_, input)| input))
    }

    /// The side of each slot, in the order of [`iter`](Self::iter). `None` in a list.
    pub fn sides(&self) -> impl Iterator<Item = Option<Side>> + '_ {
        let (list, composite) = match self {
            Self::List(list) => (list.len(), None),
            Self::Composite(sides) => (0, Some(sides)),
        };
        let list = std::iter::repeat_n(None, list);
        list.chain(composite.into_iter().flatten().map(|(side, _)| Some(*side)))
    }
}

impl Mapping {
    /// Reads a checked `InputMapping` document. `None` if it isn't one.
    #[must_use]
    pub fn from_value(value: &Value) -> Option<Self> {
        let map = value.as_map()?;
        let bindings = map.get("bindings")?.as_list()?;
        Some(Self {
            action_set: map.get("actionSet")?.as_text()?.to_owned(),
            platform: map
                .get("platform")
                .and_then(Value::as_text)
                .map(str::to_owned),
            bindings: bindings.iter().map(binding).collect::<Option<_>>()?,
        })
    }
}

fn binding(value: &Value) -> Option<Binding> {
    let map = value.as_map()?;
    let inputs = if let Some(list) = map.get("inputs") {
        Inputs::List(list.as_list()?.iter().map(input).collect::<Option<_>>()?)
    } else {
        let sides = map.get("compositeInputs")?.as_map()?;
        let sides = Side::ALL
            .into_iter()
            .filter_map(|side| Some((side, sides.get(side.name())?)))
            .map(|(side, value)| Some((side, input(value)?)));
        Inputs::Composite(sides.collect::<Option<_>>()?)
    };
    let rebindable = map.get("isRebindable").map(|v| *v != Value::Bool(false));
    let modifiers = match map.get("modifiers") {
        Some(list) => list
            .as_list()?
            .iter()
            .map(|m| m.as_text().map(str::to_owned))
            .collect::<Option<_>>()?,
        None => vec![],
    };
    let priority = map.get("priority").map_or(Some(0), integer)?;
    Some(Binding {
        action: map.get("action")?.as_text()?.to_owned(),
        inputs,
        is_rebindable: rebindable.unwrap_or(true),
        priority,
        modifiers,
    })
}

fn input(value: &Value) -> Option<DeviceInput> {
    let map = value.as_map()?;
    let text = |key| map.get(key).and_then(Value::as_text);
    Some(DeviceInput {
        device: Device::of(text("device")?)?,
        input: text("input")?.to_owned(),
        custom_device_name: text("customDeviceName").map(str::to_owned),
    })
}

/// A whole number, also one that a document wrote as `2.0`.
pub(crate) fn integer(value: &Value) -> Option<i64> {
    let number = value.as_number()?;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "checked to be whole and in range"
    )]
    (number.fract() == 0.0 && number.abs() < 9.0e15).then_some(number as i64)
}
