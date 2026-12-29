//! An effect as a TOML document. See `docs/render/effects.md` for the format.

use crate::expr::{Context, Expr};
use crate::{Error, Target};
use kepler_math::{Vec3, f32 as m};
use kepler_render::View;
use std::collections::BTreeSet;

/// The most particles an effect may have: a million, the native budget of #513.
pub const MOST: u32 = 1 << 20;

/// An effect, read and checked. Make one with [`Effect::parse`].
#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub name: String,
    /// What it should look like, in words, to compare with [`Report::summary`](crate::Report::summary).
    pub about: String,
    /// The same seed gives the same particles.
    pub seed: u32,
    /// How many particles can live at once. Those spawned beyond it are dropped and counted.
    pub capacity: u32,
    pub spawn: Spawn,
    pub init: Init,
    /// Applied in order, each step.
    pub update: Vec<Modifier>,
    pub render: Render,
    /// The camera of the measured run, for its screen coverage.
    pub view: View,
    pub targets: Vec<Target>,
    /// How many calls of `random` the expressions have, besides those of the shapes.
    pub(crate) slots: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spawn {
    /// Particles a second, for `duration` seconds.
    pub rate: f32,
    pub duration: f32,
    /// At a time in seconds, this many at once.
    pub bursts: Vec<(f32, u32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Init {
    pub position: Position,
    pub velocity: Velocity,
    /// Seconds.
    pub life: Expr,
    /// Metres across.
    pub size: Expr,
    /// Linear light and alpha, which the gradient of [`Render::color`] multiplies.
    pub color: [f32; 4],
}

/// Where a particle starts.
#[derive(Clone, Debug, PartialEq)]
pub enum Position {
    Point {
        at: Vec3,
    },
    /// Inside a ball, or on it with `surface`.
    Sphere {
        at: Vec3,
        radius: f32,
        surface: bool,
    },
    Box {
        at: Vec3,
        half: Vec3,
    },
}

impl Position {
    /// Its middle, from which the run measures height and spread.
    #[must_use]
    pub fn origin(&self) -> Vec3 {
        match self {
            Self::Point { at } | Self::Sphere { at, .. } | Self::Box { at, .. } => *at,
        }
    }
}

/// How fast and where a particle starts to move.
#[derive(Clone, Debug, PartialEq)]
pub enum Velocity {
    /// Within `angle` radians of `axis`, which has length one.
    Cone { axis: Vec3, angle: f32, speed: Expr },
    /// Any way.
    Sphere { speed: Expr },
    /// Each axis on its own.
    Vector([Expr; 3]),
}

/// A change to each particle, each step.
#[derive(Clone, Debug, PartialEq)]
pub enum Modifier {
    /// Metres per second squared.
    Gravity(Vec3),
    /// Slows a particle by this part of its speed each second.
    Drag(Expr),
    /// Pulls towards `at` with this acceleration.
    Attractor { at: Vec3, strength: Expr },
    /// Any acceleration, such as wind that changes with `time`.
    Accelerate([Expr; 3]),
    /// A flat floor at this height. A particle that goes through comes back up with this part of
    /// its speed.
    Floor { height: f32, bounce: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    /// Light adds up, for fire, sparks and magic. Needs no sorting.
    Additive,
    /// Each covers what is behind it, for smoke and dust. Sorted back to front.
    Alpha,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Render {
    /// Metres across, each frame.
    pub size: Expr,
    /// Keys of linear light and alpha over the particle's life, from 0 to 1, in order.
    pub color: Vec<(f32, [f32; 4])>,
    pub blend: Blend,
    /// Back to front from the eye.
    pub sort: bool,
}

impl Render {
    /// The colour of the gradient at `ratio`, from 0 to 1.
    #[must_use]
    pub fn gradient(&self, ratio: f32) -> [f32; 4] {
        let keys = &self.color;
        let mut color = keys[0].1;
        for pair in keys.windows(2) {
            let [(a, ca), (b, cb)] = [pair[0], pair[1]];
            if ratio > a {
                let t = if b > a {
                    m::clamp((ratio - a) / (b - a), 0.0, 1.0)
                } else {
                    1.0
                };
                color = std::array::from_fn(|i| ca[i] + (cb[i] - ca[i]) * t);
            }
        }
        color
    }
}

/// The camera that measures, unless the document has one: 6 m in front, at the height of a person.
#[must_use]
pub fn default_view() -> View {
    View {
        eye: Vec3::new(0.0, 1.5, 6.0),
        target: Vec3::new(0.0, 1.0, 0.0),
        angle: 0.9,
        to_sun: Vec3::Y,
        shadows: 10.0,
        sight: 100.0,
    }
}

impl Effect {
    /// Reads a document.
    ///
    /// # Errors
    /// The first field that is wrong, with a fix.
    pub fn parse(text: &str) -> Result<Self, Error> {
        let table: toml::Table = toml::from_str(text).map_err(|e| {
            Error::new(
                "document",
                format!("this is not TOML: {}", e.message()),
                "write `key = value` lines and `[section]` headers, see docs/render/effects.md",
            )
        })?;
        let mut top = Fields::new("", &table);
        let name = top.string("name", None)?;
        let about = top.string("about", Some(""))?;
        let seed = top.integer("seed", Some(1), u32::MAX)?;
        let capacity = top.integer("capacity", Some(1024), MOST)?;
        if capacity == 0 {
            return Err(Error::new(
                "capacity",
                "an effect needs room for at least one particle",
                "make it the most particles that live at once, such as 1024",
            ));
        }
        let mut slots = 0;
        let spawn = spawn(&mut top.table("spawn")?)?;
        let init = init(&mut top.table("init")?, &mut slots)?;
        let update = top.array("update")?;
        let update = update
            .iter()
            .enumerate()
            .map(|(i, t)| modifier(&mut Fields::new(&format!("update[{i}]"), t), &mut slots))
            .collect::<Result<_, _>>()?;
        let render = render(&mut top.table("render")?, &mut slots)?;
        let view = view(&mut top.table("view")?)?;
        let targets = crate::target::parse(&mut top.table("targets")?)?;
        top.finish()?;
        Ok(Self {
            name,
            about,
            seed,
            capacity,
            spawn,
            init,
            update,
            render,
            view,
            targets,
            slots,
        })
    }

    /// The first slot of `random` that the shapes of `init` use. Each takes three after it.
    pub(crate) fn shape_slots(&self) -> u32 {
        self.slots
    }
}

fn spawn(t: &mut Fields) -> Result<Spawn, Error> {
    let rate = t.number("rate", Some(0.0))?;
    let duration = t.number("duration", Some(1.0))?;
    let mut bursts = vec![];
    for (i, b) in t.array("bursts")?.iter().enumerate() {
        let mut b = Fields::new(&format!("spawn.bursts[{i}]"), b);
        let at = b.number("at", Some(0.0))?;
        let count = b.integer("count", None, MOST)?;
        b.finish()?;
        if at < 0.0 {
            return Err(Error::new(
                &b.path("at"),
                "a burst can't come before the effect starts",
                "give a time of 0 seconds or more",
            ));
        }
        bursts.push((at, count));
    }
    if rate < 0.0 || duration < 0.0 {
        return Err(Error::new(
            &t.path(if rate < 0.0 { "rate" } else { "duration" }),
            "it can't be below 0",
            "give 0 or more",
        ));
    }
    if rate == 0.0 && bursts.is_empty() {
        return Err(Error::new(
            &t.path("rate"),
            "nothing spawns: there is no rate and no burst",
            "give a `rate` per second, or `bursts = [{ at = 0.0, count = 100 }]`",
        ));
    }
    t.finish()?;
    Ok(Spawn {
        rate,
        duration,
        bursts,
    })
}

fn init(t: &mut Fields, slots: &mut u32) -> Result<Init, Error> {
    let position = {
        let mut p = t.table("position")?;
        let at = p.vec3("at", Some(Vec3::ZERO))?;
        let shape = p.string("shape", Some("point"))?;
        let position = match shape.as_str() {
            "point" => Position::Point { at },
            "sphere" => Position::Sphere {
                at,
                radius: p.number("radius", None)?,
                surface: p.boolean("surface", false)?,
            },
            "box" => Position::Box {
                at,
                half: p.vec3("half", None)?,
            },
            _ => {
                return Err(unknown(
                    &p.path("shape"),
                    &shape,
                    &["point", "sphere", "box"],
                ));
            }
        };
        p.finish()?;
        position
    };
    let velocity = {
        let mut v = t.table("velocity")?;
        let shape = v.string("shape", Some("cone"))?;
        let velocity = match shape.as_str() {
            "cone" => {
                let axis = v.vec3("axis", Some(Vec3::Y))?;
                let Some(axis) = axis.normalized() else {
                    return Err(Error::new(
                        &v.path("axis"),
                        "the axis has no length",
                        "give the way the cone opens, such as [0, 1, 0]",
                    ));
                };
                let degrees = v.number("angle", Some(30.0))?;
                if !(0.0..=180.0).contains(&degrees) {
                    return Err(Error::new(
                        &v.path("angle"),
                        format!("{degrees} is not an angle from 0 to 180 degrees"),
                        "give the angle between the axis and the edge of the cone, in degrees",
                    ));
                }
                Velocity::Cone {
                    axis,
                    angle: degrees.to_radians(),
                    speed: v.expr("speed", Some(1.0), Context::Init, slots)?,
                }
            }
            "sphere" => Velocity::Sphere {
                speed: v.expr("speed", Some(1.0), Context::Init, slots)?,
            },
            "vector" => Velocity::Vector(v.exprs("value", Context::Init, slots)?),
            _ => {
                return Err(unknown(
                    &v.path("shape"),
                    &shape,
                    &["cone", "sphere", "vector"],
                ));
            }
        };
        v.finish()?;
        velocity
    };
    let life = t.expr("life", Some(1.0), Context::Init, slots)?;
    let size = t.expr("size", Some(0.1), Context::Init, slots)?;
    let color = t.color("color", [1.0; 4])?;
    t.finish()?;
    Ok(Init {
        position,
        velocity,
        life,
        size,
        color,
    })
}

const MODIFIERS: [&str; 5] = ["gravity", "drag", "attractor", "accelerate", "floor"];

fn modifier(t: &mut Fields, slots: &mut u32) -> Result<Modifier, Error> {
    let name = t.string("modifier", None)?;
    let modifier = match name.as_str() {
        "gravity" => Modifier::Gravity(t.vec3("value", Some(Vec3::new(0.0, -9.81, 0.0)))?),
        "drag" => Modifier::Drag(t.expr("amount", None, Context::Each, slots)?),
        "attractor" => Modifier::Attractor {
            at: t.vec3("at", None)?,
            strength: t.expr("strength", None, Context::Each, slots)?,
        },
        "accelerate" => Modifier::Accelerate(t.exprs("value", Context::Each, slots)?),
        "floor" => Modifier::Floor {
            height: t.number("height", Some(0.0))?,
            bounce: t.number("bounce", Some(0.0))?,
        },
        "noise" | "collide_depth" => {
            return Err(Error::new(
                &t.path("modifier"),
                format!("`{name}` comes later, see #513"),
                format!(
                    "leave it out for now, or use one of: {}",
                    MODIFIERS.join(", ")
                ),
            ));
        }
        _ => return Err(unknown(&t.path("modifier"), &name, &MODIFIERS)),
    };
    t.finish()?;
    Ok(modifier)
}

fn render(t: &mut Fields, slots: &mut u32) -> Result<Render, Error> {
    let kind = t.string("kind", Some("billboard"))?;
    match kind.as_str() {
        "billboard" => {}
        "ribbon" | "mesh" | "lit" => {
            return Err(Error::new(
                &t.path("kind"),
                format!("`{kind}` particles come later, see #513"),
                "use `billboard` for now",
            ));
        }
        _ => return Err(unknown(&t.path("kind"), &kind, &["billboard"])),
    }
    // Without a size of its own, a particle keeps the one it started with.
    let size = if t.has("size") {
        t.expr("size", None, Context::Each, slots)?
    } else {
        Expr::parse("size", &t.path("size"), Context::Each, slots)?
    };
    let color = t.gradient("color")?;
    let blend = match t.string("blend", Some("additive"))?.as_str() {
        "additive" => Blend::Additive,
        "alpha" => Blend::Alpha,
        other => return Err(unknown(&t.path("blend"), other, &["additive", "alpha"])),
    };
    let sort = t.boolean("sort", blend == Blend::Alpha)?;
    t.finish()?;
    Ok(Render {
        size,
        color,
        blend,
        sort,
    })
}

fn view(t: &mut Fields) -> Result<View, Error> {
    let fallback = default_view();
    let view = View {
        eye: t.vec3("eye", Some(fallback.eye))?,
        target: t.vec3("target", Some(fallback.target))?,
        angle: t
            .number("angle", Some(fallback.angle.to_degrees()))?
            .to_radians(),
        ..fallback
    };
    if (view.eye - view.target).length() < 1e-3 {
        return Err(Error::new(
            &t.path("target"),
            "the camera looks at itself",
            "put the target away from the eye",
        ));
    }
    t.finish()?;
    Ok(view)
}

fn unknown(field: &str, value: &str, known: &[&str]) -> Error {
    Error::new(
        field,
        format!("there is no `{value}`"),
        format!("use one of: {}", known.join(", ")),
    )
}

/// The fields of a table, which says which of them were read, and names each by its path.
pub(crate) struct Fields<'a> {
    prefix: String,
    table: Option<&'a toml::Table>,
    read: BTreeSet<&'a str>,
}

impl<'a> Fields<'a> {
    pub(crate) fn new(prefix: &str, table: &'a toml::Table) -> Self {
        Self {
            prefix: prefix.to_owned(),
            table: Some(table),
            read: BTreeSet::new(),
        }
    }

    pub(crate) fn path(&self, key: &str) -> String {
        if self.prefix.is_empty() {
            key.to_owned()
        } else {
            format!("{}.{key}", self.prefix)
        }
    }

    /// Whether the table is in the document.
    pub(crate) fn has_any(&self) -> bool {
        self.table.is_some()
    }

    /// Two numbers, such as a range `[low, high]`.
    pub(crate) fn pair(&mut self, key: &'a str) -> Result<Option<[f32; 2]>, Error> {
        let Some(v) = self.get(key) else {
            return Ok(None);
        };
        let numbers: Option<Vec<f32>> = v.as_array().and_then(|a| a.iter().map(number).collect());
        match numbers.as_deref() {
            Some(&[low, high]) => Ok(Some([low, high])),
            _ => Err(self.wrong(
                key,
                v,
                "two numbers, the lowest and the highest, such as [1, 2]",
            )),
        }
    }

    fn has(&self, key: &str) -> bool {
        self.table.is_some_and(|t| t.contains_key(key))
    }

    fn get(&mut self, key: &'a str) -> Option<&'a toml::Value> {
        self.read.insert(key);
        self.table?.get(key)
    }

    fn missing(&self, key: &str, what: &str) -> Error {
        Error::new(&self.path(key), "it is missing", format!("give {what}"))
    }

    fn wrong(&self, key: &str, value: &toml::Value, what: &str) -> Error {
        Error::new(
            &self.path(key),
            format!("expected {what}, found {}", value.type_str()),
            format!("give {what}"),
        )
    }

    /// A table, or an empty one if it is missing.
    pub(crate) fn table(&mut self, key: &'a str) -> Result<Fields<'a>, Error> {
        let path = self.path(key);
        match self.get(key) {
            None => Ok(Fields {
                prefix: path,
                table: None,
                read: BTreeSet::new(),
            }),
            Some(toml::Value::Table(t)) => Ok(Fields::new(&path, t)),
            Some(v) => Err(self.wrong(key, v, &format!("a table `[{path}]`"))),
        }
    }

    /// An array of tables, or none if it is missing.
    pub(crate) fn array(&mut self, key: &'a str) -> Result<Vec<&'a toml::Table>, Error> {
        let what = format!("a list of tables, such as `[[{}]]`", self.path(key));
        match self.get(key) {
            None => Ok(vec![]),
            Some(toml::Value::Array(items)) => items
                .iter()
                .map(|v| v.as_table().ok_or_else(|| self.wrong(key, v, &what)))
                .collect(),
            Some(v) => Err(self.wrong(key, v, &what)),
        }
    }

    pub(crate) fn number(&mut self, key: &'a str, default: Option<f32>) -> Result<f32, Error> {
        match self.get(key) {
            None => default.ok_or_else(|| self.missing(key, "a number")),
            Some(v) => number(v).ok_or_else(|| self.wrong(key, v, "a number")),
        }
    }

    pub(crate) fn integer(
        &mut self,
        key: &'a str,
        default: Option<u32>,
        most: u32,
    ) -> Result<u32, Error> {
        let what = format!("a whole number from 0 to {most}");
        match self.get(key) {
            None => default.ok_or_else(|| self.missing(key, &what)),
            Some(v) => v
                .as_integer()
                .and_then(|i| u32::try_from(i).ok())
                .filter(|i| *i <= most)
                .ok_or_else(|| self.wrong(key, v, &what)),
        }
    }

    fn boolean(&mut self, key: &'a str, default: bool) -> Result<bool, Error> {
        match self.get(key) {
            None => Ok(default),
            Some(v) => v
                .as_bool()
                .ok_or_else(|| self.wrong(key, v, "`true` or `false`")),
        }
    }

    pub(crate) fn string(&mut self, key: &'a str, default: Option<&str>) -> Result<String, Error> {
        match self.get(key) {
            None => default
                .map(str::to_owned)
                .ok_or_else(|| self.missing(key, "a string")),
            Some(v) => v
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| self.wrong(key, v, "a string")),
        }
    }

    pub(crate) fn vec3(&mut self, key: &'a str, default: Option<Vec3>) -> Result<Vec3, Error> {
        let what = "three numbers, such as [0, 1, 0]";
        match self.get(key) {
            None => default.ok_or_else(|| self.missing(key, what)),
            Some(v) => {
                let numbers: Option<Vec<f32>> =
                    v.as_array().and_then(|a| a.iter().map(number).collect());
                match numbers.as_deref() {
                    Some(&[x, y, z]) => Ok(Vec3::new(x, y, z)),
                    _ => Err(self.wrong(key, v, what)),
                }
            }
        }
    }

    fn expr(
        &mut self,
        key: &'a str,
        default: Option<f32>,
        context: Context,
        slots: &mut u32,
    ) -> Result<Expr, Error> {
        let path = self.path(key);
        match self.get(key) {
            None => default
                .map(Expr::number)
                .ok_or_else(|| self.missing(key, "a number or an expression")),
            Some(toml::Value::String(s)) => Expr::parse(s, &path, context, slots),
            Some(v) => number(v)
                .map(Expr::number)
                .ok_or_else(|| self.wrong(key, v, "a number or an expression in quotes")),
        }
    }

    fn exprs(
        &mut self,
        key: &'a str,
        context: Context,
        slots: &mut u32,
    ) -> Result<[Expr; 3], Error> {
        let what = "three numbers or expressions, such as [0, \"random(1, 2)\", 0]";
        let path = self.path(key);
        let Some(v) = self.get(key) else {
            return Err(self.missing(key, what));
        };
        let items = v.as_array().filter(|a| a.len() == 3);
        let Some(items) = items else {
            return Err(self.wrong(key, v, what));
        };
        let mut out = vec![];
        for (i, item) in items.iter().enumerate() {
            let field = format!("{path}[{i}]");
            out.push(match item {
                toml::Value::String(s) => Expr::parse(s, &field, context, slots)?,
                _ => Expr::number(number(item).ok_or_else(|| self.wrong(key, v, what))?),
            });
        }
        let [x, y, z]: [Expr; 3] = out.try_into().map_err(|_| self.wrong(key, v, what))?;
        Ok([x, y, z])
    }

    pub(crate) fn color(&mut self, key: &'a str, default: [f32; 4]) -> Result<[f32; 4], Error> {
        match self.get(key) {
            None => Ok(default),
            Some(v) => {
                let text = v.as_str().ok_or_else(|| self.wrong(key, v, HEX))?;
                parse_hex(text).ok_or_else(|| self.bad_hex(key, text))
            }
        }
    }

    fn bad_hex(&self, key: &str, text: &str) -> Error {
        Error::new(
            &self.path(key),
            format!("`{text}` is not a colour"),
            format!("give {HEX}"),
        )
    }

    /// One colour, or keys `[[ratio, "#hex"], ...]`.
    fn gradient(&mut self, key: &'a str) -> Result<Vec<(f32, [f32; 4])>, Error> {
        let what = "a colour, or keys such as [[0.0, \"#ffffff\"], [1.0, \"#ff000000\"]]";
        let Some(v) = self.get(key) else {
            return Ok(vec![(0.0, [1.0; 4])]);
        };
        if let Some(text) = v.as_str() {
            return Ok(vec![(
                0.0,
                parse_hex(text).ok_or_else(|| self.bad_hex(key, text))?,
            )]);
        }
        let items = v.as_array().filter(|a| !a.is_empty());
        let items = items.ok_or_else(|| self.wrong(key, v, what))?;
        let mut keys: Vec<(f32, [f32; 4])> = vec![];
        for item in items {
            let pair = item.as_array().map(Vec::as_slice);
            let Some([at, color]) = pair else {
                return Err(self.wrong(key, v, what));
            };
            let at = number(at).ok_or_else(|| self.wrong(key, v, what))?;
            let text = color.as_str().ok_or_else(|| self.wrong(key, v, what))?;
            let color = parse_hex(text).ok_or_else(|| self.bad_hex(key, text))?;
            let before = keys.last().map_or(0.0, |k| k.0);
            if !(before..=1.0).contains(&at) {
                return Err(Error::new(
                    &self.path(key),
                    format!("the key at {at} is out of order"),
                    "give the keys in order of their ratio, from 0 to 1",
                ));
            }
            keys.push((at, color));
        }
        Ok(keys)
    }

    /// Fails on a field that nothing read, which is most often a typing error.
    pub(crate) fn finish(&self) -> Result<(), Error> {
        let Some(table) = self.table else {
            return Ok(());
        };
        if let Some(key) = table.keys().find(|k| !self.read.contains(k.as_str())) {
            let known: Vec<&str> = self.read.iter().copied().collect();
            return Err(Error::new(
                &self.path(key),
                "there is no such field here",
                format!("use one of: {}", known.join(", ")),
            ));
        }
        Ok(())
    }
}

const HEX: &str = "a colour such as \"#ff8030\", or \"#ff803080\" with alpha";

#[allow(clippy::cast_possible_truncation)] // Numbers of a document.
fn number(v: &toml::Value) -> Option<f32> {
    let x = match v {
        toml::Value::Float(f) => *f as f32,
        #[allow(clippy::cast_precision_loss)]
        toml::Value::Integer(i) => *i as f32,
        _ => return None,
    };
    x.is_finite().then_some(x)
}

/// `#rrggbb` or `#rrggbbaa` in sRGB, as a picture editor gives it, to linear light.
#[must_use]
pub fn parse_hex(text: &str) -> Option<[f32; 4]> {
    let hex = text.strip_prefix('#')?;
    if !matches!(hex.len(), 6 | 8) || !hex.is_ascii() {
        return None;
    }
    let mut c = [1.0; 4];
    for (i, channel) in c.iter_mut().enumerate().take(hex.len() / 2) {
        let byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
        let x = f32::from(byte) / 255.0;
        *channel = if i == 3 { x } else { to_linear(x) };
    }
    Some(c)
}

#[must_use]
pub fn to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        m::pow((c + 0.055) / 1.055, 2.4)
    }
}

#[must_use]
pub fn to_srgb(c: f32) -> f32 {
    let c = m::clamp(c, 0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * m::pow(c, 1.0 / 2.4) - 0.055
    }
}

/// A colour of sRGB from 0 to 1 as `#rrggbb`.
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // From 0 to 255.
pub fn hex(srgb: [f32; 3]) -> String {
    let [r, g, b] = srgb.map(|c| m::round(m::clamp(c, 0.0, 1.0) * 255.0) as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}
